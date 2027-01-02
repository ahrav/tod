use tod_core::machines;
use tod_core::message::{self, is_owner_bound};
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::record_store::{Expect, IndexEntry, Record, TRANSACTION_BOUND, Transaction};
use tod_core::records::{
    ContentHash, Key, Operation, OperationId, OperationState, Receipt, Scope, ScopeId, Task,
    TaskId, TaskState,
};
use tod_core::verbs::{EffectRequest, Lease};

use crate::entries::{self, Place, Reply};
use crate::gate::{Admission, admission, expect_of};
use crate::leases::guarded;
use crate::{DenialKind, Kernel, KernelError, Plan, commit_error, unavailable};

/// The store versions of its operation a send needs: the mark, the outcome, and the receipt or lookup that
/// settles an `Unknown` outcome.
const SEND_VERSIONS: u64 = 3;

/// Callers must pass the record store's `max_version()` as `max`.
pub(crate) fn has_version_room(version: u64, needed: u64, max: u64) -> bool {
    version.checked_add(needed).is_some_and(|last| last <= max)
}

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

#[deny(
    clippy::wildcard_enum_match_arm,
    clippy::match_wildcard_for_single_variants
)]
fn settle(
    asked: OperationState,
    stored: OperationState,
    own: bool,
) -> Option<(OperationState, Reply)> {
    use OperationState::{Confirmed, Dispatched, Failed, Intended, Unknown};
    let left_open = stored == Dispatched && !own;
    let (state, reply) = match asked {
        Confirmed => (Confirmed, Reply::Receipt { left_open }),
        Failed if own && stored == Dispatched => (Failed, Reply::Refused),
        Failed => (Unknown, Reply::RefusedNotFinal),
        Unknown => (Unknown, Reply::NoValidAnswer { left_open }),
        Intended | Dispatched => return None,
    };
    machines::operation(stored, state)
        .ok()
        .map(|state| (state, reply))
}

impl Kernel {
    /// Creates the operation `Intended` in a fenced commit, or returns the id the same action already has.
    /// A new
    /// or replaced intent needs a `Running` task. The commit puts the task unchanged under its version, so a
    /// finish that read the task before this intent conflicts and reads the task's operations again. A request
    /// to `owner` stores the envelope, and `payload_hash` names it. Where this call plans a new or replacement
    /// intent to `owner` and the leased task's own scope row is absent, it returns `NotFound` with that scope's
    /// key and puts no envelope for it. `request_effect` returns `Unavailable` while exactly one of the stored
    /// `Intended` destination and the requested destination is `owner`.
    /// For a new or replacement intent to `owner`, `request_effect` requires matching task and scope-row
    /// compartments for envelope storage and returns `Unavailable` on a mismatch.
    /// `request_effect` returns `IllegalTransition` for a task that is not `Running` only if the task version
    /// that `leased` read still matches at the version check. A changed version starts a fresh plan if an
    /// attempt remains; otherwise the call returns `Contended`.
    ///
    /// If the stored operation's compartment differs from the task's, `request_effect` returns `WrongTask`.
    ///
    /// If an `Intended` row has fewer than `1 + SEND_VERSIONS` versions left and `repeats` matches the request
    /// to the row, `request_effect` returns the row's id without a commit when both task reads yield the same
    /// version. For a stored operation row, `request_effect` returns `OutOfRange` from `plan_effect` only when
    /// the task row and the operation row match the versions the plan read; if either version changed,
    /// `request_effect` plans again from new reads.
    pub fn request_effect(
        &self,
        lease: &Lease,
        request: EffectRequest,
    ) -> Result<OperationId, KernelError> {
        self.ask_effect(lease, request, false).map(|(id, _)| id)
    }

    /// `request_effect`, for a run where `run` is set. A row of another task that answers it once settled, or that
    /// refuses a takeover for its version, is then served through `inherit` at the version that the plan judged. The
    /// state beside the id is that of such an answer.
    pub(crate) fn ask_effect(
        &self,
        lease: &Lease,
        request: EffectRequest,
        run: bool,
    ) -> Result<(OperationId, Option<OperationState>), KernelError> {
        self.attempt(|| {
            let (mut task, mut version) = self.leased(lease)?;
            let id = operation_id(&task, &request);
            let current = self.stored_operation(&task, id)?;
            let open =
                |(operation, _): &(Operation, Expect)| operation.state == OperationState::Intended;
            let other = match &current {
                Some((row, at)) if run && row.task != task.id => Some((row.state, (id, *at))),
                _ => None,
            };
            if let Some((state, row)) = other
                && !matches!(state, OperationState::Intended | OperationState::Dispatched)
            {
                return self.inherit((&mut task, &mut version), row, Ok((id, Some(state))));
            }
            if current.as_ref().is_some_and(|stored| !open(stored)) {
                if !self.unchanged(&[(Key::Task(task.id), Some(version))])? {
                    return Ok(Plan::Retry);
                }
                return Ok(Plan::Done((id, None)));
            }
            if task.state != TaskState::Running {
                return self.answer_under(task.id, version, Err(KernelError::IllegalTransition));
            }
            let held = current.as_ref().map(|(_, expect)| *expect);
            let planned = self.plan_effect(&task, &request, current);
            if let (Err(KernelError::OutOfRange), Some((_, row))) = (&planned, other) {
                let refused = Err(KernelError::OutOfRange);
                return self.inherit((&mut task, &mut version), row, refused);
            }
            if let (Err(KernelError::OutOfRange), Some(Expect::Version(held))) = (&planned, held)
                && !self.unchanged(&[
                    (Key::Task(task.id), Some(version)),
                    (Key::Operation(id), Some(held)),
                ])?
            {
                return Ok(Plan::Retry);
            }
            let Some((operation, expect)) = planned? else {
                return self.answer_under(task.id, version, Ok((id, None)));
            };
            let transaction = Transaction::new()
                .put(Record::Task(task), Expect::Version(version))
                .fence(lease.task, lease.token)
                .put(Record::Operation(operation), expect);
            Ok(Plan::Commit(transaction, (id, None)))
        })
    }

    /// The state of the operation `id`, which the mark of a run's send refused as another task's, once the run's task
    /// holds the facts that the row owes: settled, or `WrongTask`. A row that left the other task is `Contended`.
    pub(crate) fn taken_over(
        &self,
        lease: &Lease,
        id: OperationId,
    ) -> Result<OperationState, KernelError> {
        self.attempt(|| {
            let (mut task, mut version) = self.lease_held(lease)?;
            let other = self.stored_operation(&task, id)?;
            let other = other.filter(|(row, _)| row.task != task.id);
            let (row, at) = other.ok_or(KernelError::Contended)?;
            let state = row.state;
            let flying = matches!(state, OperationState::Intended | OperationState::Dispatched);
            let answer = (!flying).then_some(state).ok_or(KernelError::WrongTask);
            self.inherit((&mut task, &mut version), (id, at), answer)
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
    /// versions than a send needs returns `OutOfRange` before the payload is stored. A stored row on the other
    /// side of `owner` from the request, or a stored owner row of another compartment than the task's, returns
    /// `Unavailable` before this call puts its payload. After these checks, a request to `owner` reads the scope row of the task's own scope and
    /// stores the envelope of the task's id, that scope's id, the row's name and the request's bytes; an absent
    /// row returns `NotFound` with the scope's key before this call puts its payload. A request to any other
    /// destination stores its own bytes.
    /// For `owner`, `plan_effect` requires the scope row's compartment to match the task's before it puts the
    /// payload and returns `Unavailable` on a mismatch.
    /// `plan_effect` requires `1 + SEND_VERSIONS` version increments within `max_version`: one for the payload
    /// put and `SEND_VERSIONS` for the send. It counts them from version 0 for an absent row and from the
    /// stored version for a replacement. With fewer left on a stored row, `plan_effect` returns `None` for a
    /// request that `repeats` matches and `OutOfRange` for any other request.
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
        let max = self.ports.record_store.max_version();
        let version = match &current {
            Some((_, Expect::Version(version))) => *version,
            _ => 0,
        };
        if !has_version_room(version, 1 + SEND_VERSIONS, max) {
            return match &current {
                Some((held, _)) if self.repeats(task, request, held)? => Ok(None),
                _ => Err(KernelError::OutOfRange),
            };
        }
        // The id derives from the destination and the compartment. A stored row under it that names another
        // side of `owner`, or an owner row of another compartment, is one no verb writes, and the wrap or the
        // put would follow one side while the send follows the other.
        let to_owner = is_owner_bound(&request.destination);
        if let Some((operation, _)) = &current
            && (is_owner_bound(&operation.destination) != to_owner
                || (to_owner && operation.compartment != task.compartment))
        {
            return Err(KernelError::Unavailable);
        }
        let envelope;
        let bytes = if to_owner {
            let (scope, _) = self.fetch::<Scope>(Key::Scope(task.scope))?;
            if scope.compartment != task.compartment {
                return Err(KernelError::Unavailable);
            }
            envelope = message::envelope(task.id, task.scope, &scope.name, &request.payload);
            &envelope
        } else {
            &request.payload
        };
        let payload = self
            .ports
            .blob_store
            .put(task.compartment, bytes)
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

    /// When fewer than `1 + SEND_VERSIONS` versions remain, a matching `held` operation lets `plan_effect`
    /// return `Ok(None)`. For an `owner` request, `repeats` hashes the envelope it builds. `repeats` returns
    /// `false` for a `held` operation of another task, scope or destination before it reads the scope row.
    fn repeats(
        &self,
        task: &Task,
        request: &EffectRequest,
        held: &Operation,
    ) -> Result<bool, KernelError> {
        let same = (held.task, held.scope, &held.destination)
            == (task.id, task.scope, &request.destination);
        if !same {
            return Ok(false);
        }
        let names = |bytes: &[u8]| held.payload_hash == ContentHash::of(bytes);
        if !is_owner_bound(&request.destination) {
            return Ok(names(&request.payload));
        }
        let Some((scope, _)) = self.load::<Scope>(&Key::Scope(task.scope))? else {
            return Ok(false);
        };
        let envelope = message::envelope(task.id, task.scope, &scope.name, &request.payload);
        Ok(scope.compartment == task.compartment && names(&envelope))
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
    ///
    /// An admitted send to `owner` requires an envelope whose header names the leased task's id and the
    /// `scope` of that task's row. On a mismatch the pass runs again where a row it read changed, and returns
    /// `Denied(Publish)` where every row held its version; both exits come before any lookup, mark or send.
    /// For `owner` alone, `dispatch` reports `PayloadMissing` for an absent blob and `Unavailable` for a
    /// blob-store error before the lookup of a held write and before `OutOfRange`; every other destination
    /// keeps the order above. The acceptance case `unlabelled_owner_message_passes_no_mark` observes the
    /// header check.
    ///
    /// The commit that stores the outcome also puts the outcome's trace entries. A failed reading of the store's
    /// clock in that commit's pass answers `Unavailable` with the operation as stored.
    ///
    /// [`CommitError::Unavailable`](tod_core::ports::record_store::CommitError::Unavailable) leaves open whether
    /// the outcome commit applied.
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
        let (task, task_version) = self.lease_held(lease)?;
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
        let Some(chain) = allowed else {
            return self.denied(&rows);
        };
        let loaded = if is_owner_bound(&operation.destination) {
            let bytes = self.payload(&operation)?;
            let header = message::read(&bytes).map(|read| (read.task, read.scope));
            if header != Some((task.id, task.scope)) {
                return self.denied(&rows);
            }
            Some(bytes)
        } else {
            None
        };
        let max = self.ports.record_store.max_version();
        if !first {
            // If a row this pass read has changed, `dispatch` plans again before the destination's lookup.
            if !self.unchanged(&rows)? {
                return Ok(Plan::Retry);
            }
            let found = self.ports.destination.lookup(&operation);
            if let Some(receipt) = found.map_err(unavailable)? {
                // The confirmation takes one store version of the operation.
                if !has_version_room(version, 1, max) {
                    return Err(KernelError::OutOfRange);
                }
                return Ok(Plan::Done(Mark::Held(receipt)));
            }
        }
        if !has_version_room(version, SEND_VERSIONS, max) {
            return Err(KernelError::OutOfRange);
        }
        let store_version = store.map(|(_, version)| version);
        let mut transaction = guarded(lease, task_version)
            .check(Key::Scope(ScopeId::STORE), expect_of(store_version));
        for (scope, scope_version) in chain {
            transaction = transaction.check(Key::Scope(scope.id), Expect::Version(scope_version));
        }
        let bytes = match loaded {
            Some(bytes) => bytes,
            None => self.payload(&operation)?,
        };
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

    /// A publish denial stands where every row the pass read held its version, and else the pass runs again.
    fn denied<T>(&self, rows: &[(Key, Option<u64>)]) -> Result<Plan<T>, KernelError> {
        if !self.unchanged(rows)? {
            return Ok(Plan::Retry);
        }
        Err(KernelError::Denied(DenialKind::Publish))
    }

    fn payload(&self, operation: &Operation) -> Result<Vec<u8>, KernelError> {
        self.ports
            .blob_store
            .get(operation.compartment, &operation.payload_hash)
            .map_err(unavailable)?
            .ok_or(KernelError::PayloadMissing)
    }

    /// Stores the outcome a destination call established, under the operation's version and with no fence, as
    /// a receipt is stored. `asked` is `Confirmed`, `Failed` or `Unknown`. A `Confirmed` outcome lands over a
    /// `Dispatched` or an `Unknown` row, and a `Failed` or an `Unknown` outcome over a `Dispatched` row; for every
    /// other pair the stored state stands, with no commit and no reading of the store's clock. A refusal stores
    /// `Failed` only for a first send whose mark still holds the operation's version, since every other admitted
    /// send of the id can still land; it stores `Unknown` otherwise.
    ///
    /// A pass that stores reads the store's clock once and commits the operation under its version, then the
    /// entry of an attempt left open where the row read `Dispatched` and the call's own first mark no longer
    /// holds the version or the call made none, then the receipt's entry or the error's entry. Each entry
    /// cites the first entry of the operation's task. A failed clock reading answers `Unavailable`.
    fn store_outcome(
        &self,
        id: OperationId,
        asked: OperationState,
        receipt: Option<Receipt>,
        admitted: Option<u64>,
    ) -> Result<OperationState, KernelError> {
        self.attempt(|| {
            let (mut operation, version) = self.fetch::<Operation>(Key::Operation(id))?;
            let own = admitted == Some(version);
            let Some((state, reply)) = settle(asked, operation.state, own) else {
                return Ok(Plan::Done(operation.state));
            };
            let at = self.now()?;
            operation.state = state;
            if receipt.is_some() {
                operation.receipt.clone_from(&receipt);
            }
            let place = Place {
                task: operation.task,
                scope: operation.scope,
                compartment: operation.compartment,
            };
            let put =
                Transaction::new().put(Record::Operation(operation), Expect::Version(version));
            let put = entries::put_outcome(put, id, place, reply, at);
            Ok(Plan::Commit(put, state))
        })
    }

    /// Writes the receipt under the operation's version with no fence, so a receipt lands after a cancel or a
    /// takeover. The caller must supply a receipt the destination issued for `operation`. The commit puts the
    /// receipt's trace entry, and a failed reading of the store's clock answers `Unavailable` with the operation
    /// as stored.
    ///
    /// The commit writes the open attempt's entry before the receipt's entry if the row read `Dispatched` and
    /// the call's first mark was absent or no longer matched the operation's version.
    ///
    /// [`CommitError::Unavailable`](tod_core::ports::record_store::CommitError::Unavailable) leaves open whether
    /// the outcome commit applied.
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
    /// receipt; a lookup that finds none leaves the state as stored. A confirmation's commit puts the receipt's
    /// trace entry, and a failed reading of the store's clock answers `Unavailable` with the operation as stored.
    ///
    /// The commit writes the open attempt's entry before the receipt's entry if the row read `Dispatched` and
    /// the call's first mark was absent or no longer matched the operation's version.
    ///
    /// [`CommitError::Unavailable`](tod_core::ports::record_store::CommitError::Unavailable) leaves open whether
    /// the outcome commit applied.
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
    /// `Unavailable` for a failed index read, row read, lookup or reading of the store's clock, and `Contended`
    /// for an outcome commit that conflicts through every attempt. The first error ends the call with earlier
    /// confirmations stored and the later rows as they stand.
    ///
    /// [`CommitError::Unavailable`](tod_core::ports::record_store::CommitError::Unavailable) leaves open whether
    /// the outcome commit applied.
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

#[cfg(test)]
mod tests {
    use tod_core::records::OperationState::{Confirmed, Dispatched, Failed, Intended, Unknown};

    use super::settle;
    use crate::entries::Reply;

    #[test]
    fn an_outcome_stores_only_the_rows_of_its_table() {
        let states = [Intended, Dispatched, Confirmed, Failed, Unknown];
        let rows = [
            (
                (Confirmed, Dispatched, true),
                (Confirmed, Reply::Receipt { left_open: false }),
            ),
            (
                (Confirmed, Dispatched, false),
                (Confirmed, Reply::Receipt { left_open: true }),
            ),
            (
                (Confirmed, Unknown, true),
                (Confirmed, Reply::Receipt { left_open: false }),
            ),
            (
                (Confirmed, Unknown, false),
                (Confirmed, Reply::Receipt { left_open: false }),
            ),
            ((Failed, Dispatched, true), (Failed, Reply::Refused)),
            (
                (Failed, Dispatched, false),
                (Unknown, Reply::RefusedNotFinal),
            ),
            (
                (Unknown, Dispatched, true),
                (Unknown, Reply::NoValidAnswer { left_open: false }),
            ),
            (
                (Unknown, Dispatched, false),
                (Unknown, Reply::NoValidAnswer { left_open: true }),
            ),
        ];
        for asked in states {
            for stored in states {
                for own in [false, true] {
                    let row = rows.iter().find(|row| row.0 == (asked, stored, own));
                    let case = format!("{asked:?} asked over {stored:?}, own mark: {own}");
                    assert_eq!(settle(asked, stored, own), row.map(|row| row.1), "{case}");
                }
            }
        }
    }
}
