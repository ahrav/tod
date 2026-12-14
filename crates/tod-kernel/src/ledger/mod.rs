use tod_core::machines;
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::record_store::{Expect, IndexEntry, Record, TRANSACTION_BOUND, Transaction};
use tod_core::records::{
    CorrelationId, Key, Operation, OperationId, OperationState, Receipt, ScopeId, Task, TaskId,
    TaskState,
};
use tod_core::verbs::{EffectRequest, Lease, Question};

use crate::gate::{Admission, admission, expect_of};
use crate::leases::guarded;
use crate::{DenialKind, Kernel, KernelError, Plan, commit_error, unavailable};

/// The store versions of its operation a send needs: the mark, the outcome, and the receipt or lookup that
/// settles an `Unknown` outcome.
const SEND_VERSIONS: u64 = 3;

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

/// The operation id of `request` for `task`, from the compartment, the id and the `serves` value of the
/// task's stored record, so the id holds across attempts, workers and wordings.
pub(crate) fn operation_id(task: &Task, request: &EffectRequest) -> OperationId {
    OperationId::derive(
        task.compartment,
        task.id,
        task.serves,
        &request.kind,
        &request.destination,
    )
}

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
    /// While the operation is `Intended` a later request replaces its task, its scope and its payload; a new
    /// or replaced intent needs a `Running` task. The commit puts the task unchanged under its version, so a
    /// finish that read the task before this intent conflicts and reads the task's operations again.
    ///
    /// If the stored operation's compartment differs from the task's, `request_effect` returns `WrongTask`.
    pub fn request_effect(
        &self,
        lease: &Lease,
        request: EffectRequest,
    ) -> Result<OperationId, KernelError> {
        self.attempt(|| {
            let (task, version) = self.leased(lease)?;
            let id = operation_id(&task, &request);
            let current = self.stored_operation(&task, id)?;
            let open =
                |(operation, _): &(Operation, Expect)| operation.state == OperationState::Intended;
            if current.as_ref().is_some_and(|stored| !open(stored)) {
                if !self.unchanged(&[(Key::Task(task.id), Some(version))])? {
                    return Ok(Plan::Retry);
                }
                return Ok(Plan::Done(id));
            }
            if task.state != TaskState::Running {
                return Err(KernelError::IllegalTransition);
            }
            let Some((operation, expect)) = self.plan_effect(&task, &request, current)? else {
                return Ok(Plan::Done(id));
            };
            let transaction = Transaction::new()
                .put(Record::Task(task), Expect::Version(version))
                .fence(lease.task, lease.token)
                .put(Record::Operation(operation), expect);
            Ok(Plan::Commit(transaction, id))
        })
    }

    /// The stored operation `id` with the expectation a put on it carries.
    pub(crate) fn stored_operation(
        &self,
        task: &Task,
        id: OperationId,
    ) -> Result<Option<(Operation, Expect)>, KernelError> {
        let stored = self.load::<Operation>(&Key::Operation(id))?;
        if stored
            .as_ref()
            .is_some_and(|(operation, _)| operation.compartment != task.compartment)
        {
            return Err(KernelError::WrongTask);
        }
        Ok(stored.map(|(operation, version)| (operation, Expect::Version(version))))
    }

    /// The put that `request` makes over `current`, the operation its id names as stored or as planned: a new
    /// `Intended` operation, or the replaced task, scope and payload of one still `Intended`. An operation past
    /// its dispatch mark stays as stored, and the plan is `None`. A replacement whose put would leave fewer
    /// versions than a send needs returns `OutOfRange` before the payload is stored.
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
        if let Some((_, Expect::Version(version))) = &current
            && version.checked_add(1 + SEND_VERSIONS).is_none()
        {
            return Err(KernelError::OutOfRange);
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

    /// Refuses a cancelled task before the fence is consulted. Then it checks the fence and the operation's
    /// task. An `Unknown`, `Confirmed` or `Failed` operation answers from its state once the task's version
    /// stands across both task reads, and writes nothing at any store version. For an `Intended` or
    /// `Dispatched` one the gate's admission judges the send from the store's scope, read first, and the scope
    /// chain: a paused chain, or one that cannot be resolved or lacks the destination, blocks it, and a task row
    /// that holds both `exposed` and `read_private` defers it; either
    /// answers `Denied(Publish)` once the rows the mark read hold their versions, with nothing written, looked up
    /// or sent. The mark's commit checks the task row's version, so a fact committed after the admission fails
    /// the mark. On `Dispatched` an admitted send then looks the write up, and a held write's confirmation takes
    /// one store version of the operation. A send
    /// needs three versions left (the mark, the outcome, and the receipt or lookup that settles an `Unknown`
    /// outcome) and returns `OutOfRange` with fewer, before any mark or send. It commits the fenced mark with a
    /// guard on each scope version it read before the destination call. The call that meets an outcome it
    /// cannot establish stores `Unknown` and returns it. The mark's commit also checks the store's scope at the
    /// version read, or as absent.
    ///
    /// A conflict of the mark's commit after the lookup answers `Contended`, and a conflict before any lookup
    /// plans the mark again. `dispatch` returns `Denied(Publish)` before any lookup, send, or commit.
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
        if operation.task != task.id || operation.compartment != task.compartment {
            return Err(KernelError::WrongTask);
        }
        let first = match operation.state {
            OperationState::Intended => true,
            OperationState::Dispatched => false,
            OperationState::Unknown | OperationState::Confirmed | OperationState::Failed => {
                // A state-only answer stands only where the task held its version across both reads.
                if !self.unchanged(&[(Key::Task(lease.task), Some(task_version))])? {
                    return Ok(Plan::Retry);
                }
                if operation.state == OperationState::Unknown {
                    return Err(KernelError::OutcomeUnknown);
                }
                return Ok(Plan::Done(Mark::Settled(operation.state)));
            }
        };
        let mut rows = vec![
            (Key::Task(lease.task), Some(task_version)),
            (Key::Operation(id), Some(version)),
        ];
        let store = self.load_store_scope()?;
        let judged = self.judged_chain(store.as_ref(), task.scope, &mut rows)?;
        let unpaused = judged.chain.filter(|_| !judged.paused);
        let allowed = match admission(unpaused, &task, &operation.destination) {
            Admission::Allow(chain) => Some(chain),
            Admission::Block | Admission::Defer => None,
        };
        // A denial, and a lookup before any commit, rest on rows that held their versions together.
        if (allowed.is_none() || !first) && !self.unchanged(&rows)? {
            return Ok(Plan::Retry);
        }
        let chain = allowed.ok_or(KernelError::Denied(DenialKind::Publish))?;
        if !first {
            let found = self.ports.destination.lookup(&operation);
            if let Some(receipt) = found.map_err(unavailable)? {
                // The confirmation takes one store version of the operation.
                if version == u64::MAX {
                    return Err(KernelError::OutOfRange);
                }
                return Ok(Plan::Done(Mark::Held(receipt)));
            }
        }
        if version.checked_add(SEND_VERSIONS).is_none() {
            return Err(KernelError::OutOfRange);
        }
        let store_version = store.map(|(_, version)| version);
        let mut transaction = guarded(lease, task_version)
            .check(Key::Scope(ScopeId::STORE), expect_of(store_version));
        for (scope, scope_version) in chain {
            transaction = transaction.check(Key::Scope(scope.id), Expect::Version(scope_version));
        }
        let bytes = self
            .ports
            .blob_store
            .get(operation.compartment, &operation.payload_hash)
            .map_err(unavailable)?
            .ok_or(KernelError::PayloadMissing)?;
        if first {
            operation.state = machines::operation(operation.state, OperationState::Dispatched)?;
        }
        let send = Mark::Send {
            operation: operation.clone(),
            bytes,
            admitted: first.then(|| version.saturating_add(1)),
        };
        // A mark too large to commit is refused only from rows that held their versions together.
        if transaction.len() + 1 > TRANSACTION_BOUND && !self.unchanged(&rows)? {
            return if first {
                Ok(Plan::Retry)
            } else {
                Err(KernelError::Contended)
            };
        }
        let put = Record::Operation(operation);
        let transaction = transaction.put(put, Expect::Version(version));
        if first {
            return Ok(Plan::Commit(transaction, send));
        }
        // A send again commits its mark here, after its lookup: a conflict ends the call as `Contended`.
        self.ports
            .record_store
            .commit(transaction)
            .map_err(commit_error)?;
        Ok(Plan::Done(send))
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
    /// takeover. The caller must supply a receipt the destination issued for `operation`.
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

    /// Reconciles each `Dispatched` or `Unknown` operation of the task, in ascending id order, after paging the
    /// `OperationTask` index to its end. `reconcile_task` uses destination lookups and can run on an unleased
    /// task. Each confirmation is a commit of its own, and `reconcile` reads each row again, so a row another
    /// handle settled first keeps its stored state. A row whose write is absent stays as stored. If the index
    /// holds no operation of the task, `reconcile_task` returns `Ok(())` regardless of whether the task row
    /// exists.
    ///
    /// # Errors
    ///
    /// `Unavailable` for a failed index read, row read or lookup, and `Contended` for an outcome commit that
    /// conflicts through every attempt. The first error ends the call with earlier confirmations stored and the
    /// later rows as they stand.
    pub fn reconcile_task(&self, task: TaskId) -> Result<(), KernelError> {
        let open = self.select_indexed(&IndexEntry::OperationTask(task), |row| {
            let Record::Operation(operation) = row.record() else {
                return Err(KernelError::Unavailable);
            };
            Ok(match operation.state {
                OperationState::Dispatched | OperationState::Unknown => Some(operation.id),
                OperationState::Intended | OperationState::Confirmed | OperationState::Failed => {
                    None
                }
            })
        })?;
        for id in open {
            self.reconcile(id)?;
        }
        Ok(())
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
