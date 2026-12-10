use std::collections::{BTreeMap, BTreeSet};

use tod_core::machines;
use tod_core::ports::record_store::{Expect, Record, TRANSACTION_BOUND, Transaction};
use tod_core::records::{
    CorrelationId, Event, EventStatus, Key, Operation, OperationId, OperationState, Task, TaskId,
    TaskState, Wait, WaitState,
};
use tod_core::verbs::{Lease, SettleOutcome, Settlement, Step, StepEnd, ToolRequest, WaitRequest};

use crate::leases::guarded;
use crate::ledger::operation_id;
use crate::{Kernel, KernelError, Plan};

/// A wait request judged against the store: a registered correlation id keeps its wait, and a new wait comes
/// with the pending event it completes, if one is stored.
#[expect(
    clippy::large_enum_variant,
    reason = "a plan lives for one call on the stack and is matched at once"
)]
enum WaitPlan {
    Registered(WaitState),
    New(Wait, Option<(Event, u64)>),
}

impl Kernel {
    /// One fenced commit of the handled events, the step's waits and effect intents, and the task's next
    /// state, so an event is marked handled together with what continues it. The task's move is judged before
    /// any payload is stored, and a finish is refused while the task would keep an operation that is
    /// `Intended` or `Dispatched`, since no claim grants a `Done` task a lease to send it.
    pub fn commit_step(&self, lease: &Lease, step: Step) -> Result<(), KernelError> {
        self.attempt(|| {
            let (mut task, version) = self.leased(lease)?;
            if task.state != TaskState::Running {
                return Err(KernelError::IllegalTransition);
            }
            let mut events = BTreeMap::new();
            let mut transaction = Transaction::new().fence(lease.task, lease.token);
            let (mut registered, mut planned, mut opened) =
                (BTreeSet::new(), BTreeSet::new(), false);
            for request in &step.waits {
                if !registered.insert(request.correlation_id) {
                    continue;
                }
                let WaitPlan::New(wait, completion) = self.plan_wait(&task, request)? else {
                    continue;
                };
                if let Some((completed, event_version)) = completion {
                    events.insert(completed.id, (completed, event_version));
                }
                opened |= wait.state == WaitState::Open;
                planned.insert(wait.correlation_id);
                transaction = transaction.put(Record::Wait(wait), Expect::Absent);
            }
            for &id in &step.handled {
                let (mut event, event_version) = match events.remove(&id) {
                    Some(planned) => planned,
                    None => self.fetch::<Event>(Key::Event(id))?,
                };
                if event.task != Some(task.id) {
                    return Err(KernelError::WrongTask);
                }
                // A completion stays pending until its wait registers, so registration finds it (invariant 3).
                if let Some(correlation) = event.correlation_id
                    && event.status == EventStatus::Pending
                    && !registered.contains(&correlation)
                    && self.load::<Wait>(&Key::Wait(correlation))?.is_none()
                {
                    return Err(KernelError::IllegalTransition);
                }
                event.status = EventStatus::Handled;
                events.insert(id, (event, event_version));
            }
            let mut requests = BTreeMap::new();
            for request in &step.effects {
                requests.insert(operation_id(&task, request), request);
            }
            let to = match step.then {
                StepEnd::Continue => TaskState::Running,
                StepEnd::Park => TaskState::Waiting,
                StepEnd::Finish => TaskState::Done,
            };
            // A continuing step marks an event handled in the commit of what continues it (invariant 1).
            let continues = !step.waits.is_empty() || !step.effects.is_empty();
            if to == TaskState::Running && !step.handled.is_empty() && !continues {
                return Err(KernelError::IllegalTransition);
            }
            let mut open_wait = opened;
            if to == TaskState::Waiting
                && !opened
                && let Some((correlation, wait_version)) = self.open_wait_of(task.id)?
            {
                // A witness this step also puts conflicts on its `Absent` put, so the plan runs again.
                if !planned.contains(&correlation) {
                    let expect = Expect::Version(wait_version);
                    transaction = transaction.check(Key::Wait(correlation), expect);
                }
                open_wait = true;
            }
            let next = machines::task(task.state, to, open_wait)?;
            if to == TaskState::Done && self.leaves_unsent(task.id, requests.keys())? {
                return Err(KernelError::IllegalTransition);
            }
            for (id, request) in requests {
                let current = self.stored_operation(id)?;
                if let Some((operation, expect)) = self.plan_effect(&task, request, current)? {
                    transaction = transaction.put(Record::Operation(operation), expect);
                }
            }
            for (_, (event, event_version)) in events {
                let expect = Expect::Version(event_version);
                transaction = transaction.put(Record::Event(event), expect);
            }
            task.state = next;
            let transaction = transaction.put(Record::Task(task), Expect::Version(version));
            Ok(Plan::Commit(transaction, ()))
        })
    }

    /// A pending event that already carries the correlation id completes the wait in the registering commit
    /// and is marked handled there, so an early completion stays observable until then. A registered
    /// correlation id changes nothing and returns the stored state; a new wait needs a `Running` task.
    pub fn register_wait(
        &self,
        lease: &Lease,
        wait: WaitRequest,
    ) -> Result<WaitState, KernelError> {
        self.attempt(|| {
            let (task, version) = self.leased(lease)?;
            let (new, completion) = match self.plan_wait(&task, &wait)? {
                WaitPlan::Registered(state)
                    if self.unchanged(&[(Key::Task(task.id), Some(version))])? =>
                {
                    return Ok(Plan::Done(state));
                }
                WaitPlan::Registered(_) => return Ok(Plan::Retry),
                WaitPlan::New(new, completion) if task.state == TaskState::Running => {
                    (new, completion)
                }
                WaitPlan::New(..) => return Err(KernelError::IllegalTransition),
            };
            let state = new.state;
            let mut transaction = guarded(lease, version).put(Record::Wait(new), Expect::Absent);
            if let Some((event, event_version)) = completion {
                let expect = Expect::Version(event_version);
                transaction = transaction.put(Record::Event(event), expect);
            }
            Ok(Plan::Commit(transaction, state))
        })
    }

    fn plan_wait(&self, task: &Task, request: &WaitRequest) -> Result<WaitPlan, KernelError> {
        let correlation = request.correlation_id;
        if let Some((stored, _)) = self.load::<Wait>(&Key::Wait(correlation))? {
            return Ok(WaitPlan::Registered(stored.state));
        }
        let completion = self.early_completion(correlation, task.id)?;
        let now = self.now()?;
        let mut wait = Wait::new(
            correlation,
            task.id,
            request.trigger,
            request.deadline,
            request.cancel_rule,
            task.scope,
            task.compartment,
            now,
        );
        let completion = match completion {
            Some((mut event, event_version)) => {
                wait.state = machines::wait(wait.state, WaitState::Completed)?;
                event.status = EventStatus::Handled;
                event.task = Some(task.id);
                Some((event, event_version))
            }
            None => None,
        };
        Ok(WaitPlan::New(wait, completion))
    }

    /// The first pending event, in key order, that carries `correlation` and is unbound or bound to `task`.
    fn early_completion(
        &self,
        correlation: CorrelationId,
        task: TaskId,
    ) -> Result<Option<(Event, u64)>, KernelError> {
        let events = self.scan::<Event>()?;
        Ok(events.into_iter().find(|(event, _)| {
            event.correlation_id == Some(correlation)
                && event.status == EventStatus::Pending
                && event.task.is_none_or(|bound| bound == task)
        }))
    }

    fn open_wait_of(&self, task: TaskId) -> Result<Option<(CorrelationId, u64)>, KernelError> {
        let waits = self.scan::<Wait>()?;
        let open = waits
            .into_iter()
            .find(|(wait, _)| wait.task == task && wait.state == WaitState::Open);
        Ok(open.map(|(wait, version)| (wait.correlation_id, version)))
    }

    /// `true` when `task` holds an `Intended` or `Dispatched` operation, or one of `requested` names an
    /// operation that is absent or still waits for its send.
    fn leaves_unsent<'a>(
        &self,
        task: TaskId,
        mut requested: impl Iterator<Item = &'a OperationId>,
    ) -> Result<bool, KernelError> {
        let operations = self.scan::<Operation>()?;
        let unsent = |operation: &Operation| {
            matches!(
                operation.state,
                OperationState::Intended | OperationState::Dispatched
            )
        };
        let held = operations
            .iter()
            .any(|(operation, _)| operation.task == task && unsent(operation));
        let settled = |id: &OperationId| {
            operations
                .iter()
                .any(|(operation, _)| operation.id == *id && !unsent(operation))
        };
        Ok(held || requested.any(|id| !settled(id)))
    }

    /// One unfenced commit settles the wait under its version, marks a completion event handled and returns a
    /// `Waiting` task to `Pending`. A settled wait keeps its record and its store version.
    pub fn settle_wait(
        &self,
        correlation_id: CorrelationId,
        settlement: Settlement,
    ) -> Result<SettleOutcome, KernelError> {
        self.attempt(|| {
            let Some((mut wait, version)) = self.load::<Wait>(&Key::Wait(correlation_id))? else {
                return Ok(Plan::Done(SettleOutcome::NotRegistered));
            };
            if wait.state != WaitState::Open {
                return Ok(Plan::Done(SettleOutcome::AlreadySettled(wait.state)));
            }
            let mut transaction = Transaction::new();
            let to = match settlement {
                Settlement::Completion(id) => {
                    let (mut event, event_version) = self.fetch::<Event>(Key::Event(id))?;
                    if event.correlation_id != Some(correlation_id) {
                        return Err(KernelError::NotCorrelated);
                    }
                    if event.task.is_some_and(|bound| bound != wait.task) {
                        return Err(KernelError::WrongTask);
                    }
                    if event.status != EventStatus::Handled || event.task.is_none() {
                        event.status = EventStatus::Handled;
                        event.task = Some(wait.task);
                        let expect = Expect::Version(event_version);
                        transaction = transaction.put(Record::Event(event), expect);
                    }
                    WaitState::Completed
                }
                Settlement::Timeout => {
                    if self.now()? < wait.deadline {
                        return Err(KernelError::NotDue);
                    }
                    WaitState::TimedOut
                }
            };
            wait.state = machines::wait(wait.state, to)?;
            let task = wait.task;
            transaction = transaction.put(Record::Wait(wait), Expect::Version(version));
            let key = Key::Task(task);
            transaction = match self.load::<Task>(&key)? {
                Some((mut held, task_version)) if held.state == TaskState::Waiting => {
                    held.state = machines::task(held.state, TaskState::Pending, false)?;
                    transaction.put(Record::Task(held), Expect::Version(task_version))
                }
                Some((_, task_version)) => transaction.check(key, Expect::Version(task_version)),
                None => transaction.check(key, Expect::Absent),
            };
            Ok(Plan::Commit(transaction, SettleOutcome::Settled))
        })
    }

    /// The first commit stores the task `Cancelled` with its token raised, so every lease on it is stale; the
    /// commits after it cancel the task's open waits, at most `TRANSACTION_BOUND` in each. A repeated cancel
    /// finishes the waits a crash left open.
    pub fn cancel_task(&self, task: TaskId) -> Result<(), KernelError> {
        self.attempt(|| {
            let (mut held, version) = self.fetch::<Task>(Key::Task(task))?;
            if held.state == TaskState::Cancelled {
                return Ok(Plan::Done(()));
            }
            held.state = machines::task(held.state, TaskState::Cancelled, false)?;
            held.fencing_token = held
                .fencing_token
                .successor()
                .ok_or(KernelError::OutOfRange)?;
            let put = Transaction::new().put(Record::Task(held), Expect::Version(version));
            Ok(Plan::Commit(put, ()))
        })?;
        while self.attempt(|| self.cancel_open_waits(task))? {}
        Ok(())
    }

    /// Plans the cancel of up to `TRANSACTION_BOUND` open waits of `task`, with `true` while one is planned.
    fn cancel_open_waits(&self, task: TaskId) -> Result<Plan<bool>, KernelError> {
        let waits = self.scan::<Wait>()?;
        let open = waits
            .into_iter()
            .filter(|(wait, _)| wait.task == task && wait.state == WaitState::Open)
            .take(TRANSACTION_BOUND);
        let mut transaction = Transaction::new();
        for (mut wait, version) in open {
            wait.state = machines::wait(wait.state, WaitState::Cancelled)?;
            transaction = transaction.put(Record::Wait(wait), Expect::Version(version));
        }
        if transaction.is_empty() {
            return Ok(Plan::Done(false));
        }
        Ok(Plan::Commit(transaction, true))
    }
}

#[expect(
    unused_variables,
    reason = "run_tool stays NotBuilt through the reference kernel and reads no parameter"
)]
impl Kernel {
    pub fn run_tool(
        &self,
        lease: &Lease,
        request: ToolRequest,
    ) -> Result<CorrelationId, KernelError> {
        Err(KernelError::NotBuilt)
    }
}
