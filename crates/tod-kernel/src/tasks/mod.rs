use std::collections::{BTreeMap, BTreeSet};

use tod_core::machines;
use tod_core::ports::record_store::{Expect, Record, RecordKind, TRANSACTION_BOUND, Transaction};
use tod_core::records::{
    CorrelationId, Event, EventStatus, Key, Task, TaskId, TaskState, Timestamp, Wait, WaitState,
};
use tod_core::verbs::{Lease, SettleOutcome, Settlement, Step, StepEnd, ToolRequest, WaitRequest};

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
    /// state, so an event is marked handled together with what continues it.
    pub fn commit_step(&self, lease: &Lease, step: Step) -> Result<(), KernelError> {
        self.attempt(|| {
            let (mut task, version) = self.leased(lease)?;
            let now = self.now()?;
            let mut events = BTreeMap::new();
            let mut transaction = Transaction::new().fence(lease.task, lease.token);
            let (mut registered, mut opened) = (BTreeSet::new(), false);
            for request in &step.waits {
                if !registered.insert(request.correlation_id) {
                    continue;
                }
                let WaitPlan::New(wait, completion) = self.plan_wait(&task, request, now)? else {
                    continue;
                };
                if let Some((completed, at)) = completion {
                    events.insert(completed.id, (completed, at));
                }
                opened |= wait.state == WaitState::Open;
                transaction = transaction.put(Record::Wait(wait), Expect::Absent);
            }
            for &id in &step.handled {
                let (mut event, at) = match events.remove(&id) {
                    Some(planned) => planned,
                    None => self.fetch::<Event>(Key::Event(id))?,
                };
                if event.task != Some(task.id) {
                    return Err(KernelError::WrongTask);
                }
                event.status = EventStatus::Handled;
                events.insert(id, (event, at));
            }
            let mut operations = BTreeMap::new();
            for request in &step.effects {
                let id = operation_id(&task, request);
                let current = match operations.remove(&id) {
                    Some(planned) => Some(planned),
                    None => self.stored_operation(id)?,
                };
                if let Some(put) = self.plan_effect(&task, request, now, current)? {
                    operations.insert(id, put);
                }
            }
            for (_, (operation, expect)) in operations {
                transaction = transaction.put(Record::Operation(operation), expect);
            }
            for (_, (event, at)) in events {
                transaction = transaction.put(Record::Event(event), Expect::Version(at));
            }
            let to = match step.then {
                StepEnd::Continue => TaskState::Running,
                StepEnd::Park => TaskState::Waiting,
                StepEnd::Finish => TaskState::Done,
            };
            let open_wait =
                to == TaskState::Waiting && (opened || self.holds_open_wait(task.id)?);
            // A step starts from `Running`: a parked or woken task runs again by a claim.
            if task.state != TaskState::Running {
                return Err(KernelError::IllegalTransition);
            }
            task.state = machines::task(task.state, to, open_wait)?;
            let transaction = transaction.put(Record::Task(task), Expect::Version(version));
            Ok(Plan::Commit(transaction, ()))
        })
    }

    /// A pending event that already carries the correlation id completes the wait in the registering commit
    /// and is marked handled there, so an early completion stays observable until then. A registered
    /// correlation id changes nothing and returns the stored state.
    pub fn register_wait(
        &self,
        lease: &Lease,
        wait: WaitRequest,
    ) -> Result<WaitState, KernelError> {
        self.attempt(|| {
            let (task, _) = self.leased(lease)?;
            let (new, completion) = match self.plan_wait(&task, &wait, self.now()?)? {
                WaitPlan::Registered(state) => return Ok(Plan::Done(state)),
                WaitPlan::New(new, completion) => (new, completion),
            };
            let state = new.state;
            let mut transaction = Transaction::new()
                .fence(lease.task, lease.token)
                .put(Record::Wait(new), Expect::Absent);
            if let Some((event, at)) = completion {
                transaction = transaction.put(Record::Event(event), Expect::Version(at));
            }
            Ok(Plan::Commit(transaction, state))
        })
    }

    fn plan_wait(
        &self,
        task: &Task,
        request: &WaitRequest,
        now: Timestamp,
    ) -> Result<WaitPlan, KernelError> {
        let correlation = request.correlation_id;
        if let Some((stored, _)) = self.load::<Wait>(&Key::Wait(correlation))? {
            return Ok(WaitPlan::Registered(stored.state));
        }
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
        let completion = self.early_completion(correlation, task.id)?;
        let completion = match completion {
            Some((mut event, at)) => {
                wait.state = machines::wait(wait.state, WaitState::Completed)?;
                event.status = EventStatus::Handled;
                event.task = Some(task.id);
                Some((event, at))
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
        let events = self.scan::<Event>(RecordKind::Event)?;
        Ok(events.into_iter().find(|(event, _)| {
            event.correlation_id == Some(correlation)
                && event.status == EventStatus::Pending
                && event.task.is_none_or(|bound| bound == task)
        }))
    }

    fn holds_open_wait(&self, task: TaskId) -> Result<bool, KernelError> {
        let waits = self.scan::<Wait>(RecordKind::Wait)?;
        Ok(waits
            .iter()
            .any(|(wait, _)| wait.task == task && wait.state == WaitState::Open))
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
                    let (mut event, at) = self.fetch::<Event>(Key::Event(id))?;
                    if event.correlation_id != Some(correlation_id) {
                        return Err(KernelError::NotCorrelated);
                    }
                    if event.task.is_some_and(|bound| bound != wait.task) {
                        return Err(KernelError::WrongTask);
                    }
                    if event.status != EventStatus::Handled || event.task.is_none() {
                        event.status = EventStatus::Handled;
                        event.task = Some(wait.task);
                        transaction = transaction.put(Record::Event(event), Expect::Version(at));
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
            if let Some((mut held, at)) = self.load::<Task>(&Key::Task(task))?
                && held.state == TaskState::Waiting
            {
                held.state = machines::task(held.state, TaskState::Pending, false)?;
                transaction = transaction.put(Record::Task(held), Expect::Version(at));
            }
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
        let waits = self.scan::<Wait>(RecordKind::Wait)?;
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
