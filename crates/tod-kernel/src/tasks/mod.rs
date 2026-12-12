use std::collections::{BTreeMap, BTreeSet};

use tod_core::machines;
use tod_core::ports::record_store::{Expect, IndexEntry, PageLimit, Record, Transaction};
use tod_core::records::{
    CorrelationId, Event, EventStatus, Key, Operation, OperationId, OperationState, Task, TaskId,
    TaskState, Wait, WaitState,
};
use tod_core::verbs::{Lease, SettleOutcome, Settlement, Step, StepEnd, ToolRequest, WaitRequest};

use crate::leases::guarded;
use crate::ledger::operation_id;
use crate::{Kernel, KernelError, Plan, advances, unavailable, unpack};

/// How far `completion_of` reads a correlation id's pending events: one page of `PageLimit::MAX`, or every
/// page to the end.
pub(crate) enum Reach {
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the work queue's due list reads one page")
    )]
    OnePage,
    ToEnd,
}

/// One row of a read that asks for the first match alone.
const ONE: PageLimit = PageLimit::new(1).expect("1 lies inside the page bound");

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
                let id = operation_id(&task, request);
                requests.insert(id, (request, self.stored_operation(lease, &task, id)?));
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
                && let Some((correlation, wait_version)) = self.open_wait_of(&task)?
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
            for (request, current) in requests.into_values() {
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
                WaitPlan::New(new, completion) => (new, completion),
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
            if stored.compartment != task.compartment {
                return Err(KernelError::WrongTask);
            }
            return Ok(WaitPlan::Registered(stored.state));
        }
        if task.state != TaskState::Running {
            return Err(KernelError::IllegalTransition);
        }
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
        let completion = match self.completion_of(&wait, Reach::ToEnd)? {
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

    /// The first pending event, in key order, that carries the wait's correlation id, stands in the wait's
    /// compartment and is unbound or bound to the wait's task, found within `reach` of that id's pending
    /// events. `wait` is stored or planned; a planned wait takes the registering task's compartment.
    /// A store that answers an event id at or before the id read before it, inside a page or on the next
    /// page, breaks its paging contract, and the read ends with `Unavailable`.
    ///
    /// Until a wait registers, correlated events keep their binding and stay pending: binding an unbound
    /// completion or handling a pending one requires its wait. Kernel verbs preserve each stored event's
    /// correlation id and compartment. A walk with no match therefore witnesses absence at its first read.
    /// Finding the same event and version on a second walk establishes that it existed at that walk's first
    /// read. Any earlier match present then would have persisted until its page. A competing registration
    /// conflicts with the new wait's `Absent` put. Both results rest on every writer of the store keeping a
    /// pending event's correlation id and compartment between two pages.
    pub(crate) fn completion_of(
        &self,
        wait: &Wait,
        reach: Reach,
    ) -> Result<Option<(Event, u64)>, KernelError> {
        let store = &self.ports.record_store;
        let mut candidate = None;
        self.attempt(|| {
            let mut after = None;
            loop {
                let first_page = after.is_none();
                let page = store
                    .pending_events_by_correlation(wait.correlation_id, after, PageLimit::MAX)
                    .map_err(unavailable)?;
                let last = matches!(reach, Reach::OnePage) || page.len() < PageLimit::MAX.get();
                for row in page {
                    let (event, version) = unpack::<Event>(row)?;
                    advances(after.as_ref(), &event.id)?;
                    if event.compartment == wait.compartment
                        && event.task.is_none_or(|bound| bound == wait.task)
                    {
                        let witness = Some((event.id, version));
                        if first_page || candidate == witness {
                            return Ok(Plan::Done(Some((event, version))));
                        }
                        candidate = witness;
                        return Ok(Plan::Retry);
                    }
                    after = Some(event.id);
                }
                if last {
                    return Ok(Plan::Done(None));
                }
            }
        })
    }

    /// Among `Open` waits matching both `task.id` and `task.compartment`, `open_wait_of` returns the correlation
    /// ID and store version of the first in key order.
    fn open_wait_of(&self, task: &Task) -> Result<Option<(CorrelationId, u64)>, KernelError> {
        let mut after = None;
        loop {
            let open = self
                .ports
                .record_store
                .open_waits_of_task(task.id, after, ONE)
                .map_err(unavailable)?;
            let first = open.into_iter().next().map(unpack::<Wait>).transpose()?;
            match first {
                Some((wait, _)) if wait.compartment != task.compartment => {
                    advances(after.as_ref(), &wait.correlation_id)?;
                    after = Some(wait.correlation_id);
                }
                first => return Ok(first.map(|(wait, version)| (wait.correlation_id, version))),
            }
        }
    }

    /// `true` when `task` holds an `Intended` or `Dispatched` operation, or one of `requested` names an
    /// operation that is absent or still waits for its send.
    fn leaves_unsent<'a>(
        &self,
        task: TaskId,
        requested: impl Iterator<Item = &'a OperationId>,
    ) -> Result<bool, KernelError> {
        let unsent = |operation: &Operation| {
            matches!(
                operation.state,
                OperationState::Intended | OperationState::Dispatched
            )
        };
        let held = self.records_holding::<Operation>(&IndexEntry::OperationTask(task))?;
        if held.iter().any(|(operation, _)| unsent(operation)) {
            return Ok(true);
        }
        for &id in requested {
            match self.load::<Operation>(&Key::Operation(id))? {
                Some((operation, _)) if !unsent(&operation) => {}
                _ => return Ok(true),
            }
        }
        Ok(false)
    }

    /// One unfenced commit settles the wait under its version, marks a completion event handled and returns a
    /// `Waiting` task to `Pending`. A completion is judged before the wait's state: an absent event is
    /// `NotFound`, an event of another correlation id or of another compartment than the wait's is
    /// `NotCorrelated`, and an event bound to another task is `WrongTask`. A settled wait keeps its record and
    /// its store version.
    pub fn settle_wait(
        &self,
        correlation_id: CorrelationId,
        settlement: Settlement,
    ) -> Result<SettleOutcome, KernelError> {
        self.attempt(|| {
            let Some((mut wait, version)) = self.load::<Wait>(&Key::Wait(correlation_id))? else {
                return Ok(Plan::Done(SettleOutcome::NotRegistered));
            };
            let completion = match settlement {
                Settlement::Completion(id) => {
                    let (event, event_version) = self.fetch::<Event>(Key::Event(id))?;
                    if event.correlation_id != Some(correlation_id)
                        || event.compartment != wait.compartment
                    {
                        return Err(KernelError::NotCorrelated);
                    }
                    if event.task.is_some_and(|bound| bound != wait.task) {
                        return Err(KernelError::WrongTask);
                    }
                    Some((event, event_version))
                }
                Settlement::Timeout => None,
            };
            if wait.state != WaitState::Open {
                return Ok(Plan::Done(SettleOutcome::AlreadySettled(wait.state)));
            }
            let mut transaction = Transaction::new();
            let to = match completion {
                Some((mut event, event_version)) => {
                    if event.status != EventStatus::Handled || event.task.is_none() {
                        event.status = EventStatus::Handled;
                        event.task = Some(wait.task);
                        let expect = Expect::Version(event_version);
                        transaction = transaction.put(Record::Event(event), expect);
                    }
                    WaitState::Completed
                }
                None => {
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
        let open = self
            .ports
            .record_store
            .open_waits_of_task(task, None, PageLimit::MAX)
            .map_err(unavailable)?;
        let mut transaction = Transaction::new();
        for row in open {
            let (mut wait, version) = unpack::<Wait>(row)?;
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

#[cfg(test)]
mod tests {
    use tod_core::port_error::PortError;
    use tod_core::ports::record_store::{
        CommitError, DueIndex, Expect, IndexEntry, PAGE_BOUND, PageLimit, PendingSummary, Record,
        RecordKind, RecordStore, Transaction, Versioned,
    };
    use tod_core::ports::wiring::InMemoryPorts;
    use tod_core::records::{
        CancelRule, CompartmentId, ContentHash, CorrelationId, DeliveryId, DeliveryKey,
        DestinationId, EffectKind, Event, EventId, EventKind, Key, Operation, OperationId,
        OperationState, Receipt, ScopeId, Serves, SourceId, TaskId, Timestamp, Trigger, Wait,
        WorkerId,
    };

    use super::Reach;
    use crate::{Kernel, KernelError};

    /// A full page of pending events of one correlation id bound to another task, then one unbound: one page
    /// of the matching read finds no completion, and the read to the end finds the unbound event.
    #[test]
    fn one_page_stops_at_the_bound_and_the_read_to_the_end_finds_the_match() {
        let ports = InMemoryPorts::new(0);
        let at = Timestamp::from_millis(1);
        let mint = |draw| (ScopeId::mint(at, draw), TaskId::mint(at, draw));
        let (Some(scope), Some(other)) = mint(1) else {
            panic!("a time inside the 48-bit range")
        };
        let (_, Some(task)) = mint(2) else {
            panic!("a time inside the 48-bit range")
        };
        let correlation = CorrelationId::mint(at, 3).expect("a time inside the 48-bit range");
        let compartment = CompartmentId::of(scope);
        let source = SourceId::new("ci").expect("a source id");
        let event = |n: u128, bound: Option<TaskId>| {
            let id = EventId::mint(at, n).expect("a time inside the 48-bit range");
            let key = DeliveryKey::new(&format!("d{n}")).expect("a delivery key");
            let delivery = DeliveryId::new(source.clone(), key);
            let kind = EventKind::new("build").expect("an event kind");
            let hash = ContentHash::of(b"payload");
            let mut event = Event::new(id, delivery, kind, hash, scope, compartment, at);
            event.correlation_id = Some(correlation);
            event.task = bound;
            Record::Event(event)
        };
        let bound = PageLimit::MAX.get() as u128;
        let store = ports.record_store();
        let mut first = Transaction::new();
        for n in 0..bound {
            first = first.put(event(10 + n, Some(other)), Expect::Absent);
        }
        assert_eq!(store.commit(first), Ok(()));
        let last = Transaction::new().put(event(10 + bound, None), Expect::Absent);
        assert_eq!(store.commit(last), Ok(()));
        let kernel = Kernel::new(ports.ports(), WorkerId::mint(at, 4).expect("a worker id"));
        let deadline = Timestamp::from_millis(100);
        let wait = Wait::new(
            correlation,
            task,
            Trigger::CompletionEvent,
            deadline,
            CancelRule::WithTask,
            scope,
            compartment,
            at,
        );
        assert_eq!(kernel.completion_of(&wait, Reach::OnePage), Ok(None));
        let found = kernel.completion_of(&wait, Reach::ToEnd);
        let id = EventId::mint(at, 10 + bound).expect("a time inside the 48-bit range");
        assert_eq!(
            found.map(|hit| hit.map(|(event, _)| event.id)),
            Ok(Some(id))
        );
        let bound_here = Wait {
            task: other,
            ..wait
        };
        let first_id = EventId::mint(at, 10).expect("a time inside the 48-bit range");
        let own = kernel.completion_of(&bound_here, Reach::OnePage);
        assert_eq!(
            own.map(|hit| hit.map(|(event, _)| event.id)),
            Ok(Some(first_id))
        );
    }

    /// `PAGE_BOUND` `Confirmed` operations of one task beside an operation of another task: the pager reads a
    /// full page and then an empty one, and the finish finds nothing unsent. One more `Intended` operation whose
    /// key sorts last puts the 65th row on a second page, where the pager reads it and the finish refuses.
    #[test]
    fn the_pager_crosses_a_page_and_a_finish_sees_the_operation_past_it() {
        let ports = InMemoryPorts::new(0);
        let at = Timestamp::from_millis(1);
        let (Some(scope), Some(task), Some(other)) = (
            ScopeId::mint(at, 1),
            TaskId::mint(at, 2),
            TaskId::mint(at, 3),
        ) else {
            panic!("a time inside the 48-bit range")
        };
        let compartment = CompartmentId::of(scope);
        let tracker = DestinationId::new("tracker").expect("a destination id");
        let operation = |owner: TaskId, n: usize| {
            let kind = EffectKind::new(&format!("effect-{n}")).expect("an effect kind");
            let id = OperationId::derive(compartment, owner, Serves::Goal, &kind, &tracker);
            let hash = ContentHash::of(b"payload");
            Operation::new(id, owner, hash, tracker.clone(), scope, compartment, at)
        };
        let mut own: Vec<Operation> = (0..=PAGE_BOUND).map(|n| operation(task, n)).collect();
        own.sort_by_key(|operation| operation.id);
        let last = own.pop().expect("PAGE_BOUND + 1 operations");
        let store = ports.record_store();
        let mut confirmed = Transaction::new();
        for mut held in own.clone() {
            held.state = OperationState::Confirmed;
            held.receipt = Some(Receipt::new("receipt").expect("a receipt"));
            confirmed = confirmed.put(Record::Operation(held), Expect::Absent);
        }
        assert_eq!(store.commit(confirmed), Ok(()));
        let bystander = Record::Operation(operation(other, 0));
        assert_eq!(
            store.commit(Transaction::new().put(bystander, Expect::Absent)),
            Ok(())
        );
        let kernel = Kernel::new(ports.ports(), WorkerId::mint(at, 4).expect("a worker id"));
        let entry = IndexEntry::OperationTask(task);
        let ids = |kernel: &Kernel| {
            let rows = kernel.records_holding::<Operation>(&entry);
            rows.map(|rows| {
                rows.into_iter()
                    .map(|(held, _)| held.id)
                    .collect::<Vec<_>>()
            })
        };
        let mut want: Vec<OperationId> = own.iter().map(|held| held.id).collect();
        assert_eq!(
            ids(&kernel),
            Ok(want.clone()),
            "one full page and an empty one"
        );
        assert_eq!(kernel.leaves_unsent(task, [].iter()), Ok(false));
        want.push(last.id);
        assert_eq!(
            store.commit(Transaction::new().put(Record::Operation(last), Expect::Absent)),
            Ok(())
        );
        assert_eq!(ids(&kernel), Ok(want), "the 65th row on the second page");
        assert_eq!(kernel.leaves_unsent(task, [].iter()), Ok(true));
    }

    #[test]
    fn a_finish_judges_each_requested_operation_by_its_own_key() {
        let ports = InMemoryPorts::new(0);
        let at = Timestamp::from_millis(1);
        let (Some(scope), Some(task), Some(other)) = (
            ScopeId::mint(at, 1),
            TaskId::mint(at, 2),
            TaskId::mint(at, 3),
        ) else {
            panic!("a time inside the 48-bit range")
        };
        let compartment = CompartmentId::of(scope);
        let tracker = DestinationId::new("tracker").expect("a destination id");
        let operation = |owner: TaskId, n: usize, state: OperationState| {
            let kind = EffectKind::new(&format!("effect-{n}")).expect("an effect kind");
            let id = OperationId::derive(compartment, owner, Serves::Goal, &kind, &tracker);
            let hash = ContentHash::of(b"payload");
            let mut held = Operation::new(id, owner, hash, tracker.clone(), scope, compartment, at);
            held.state = state;
            if state == OperationState::Confirmed {
                held.receipt = Some(Receipt::new("receipt").expect("a receipt"));
            }
            held
        };
        let store = ports.record_store();
        let put = |held: &Operation| {
            let put = Transaction::new().put(Record::Operation(held.clone()), Expect::Absent);
            assert_eq!(store.commit(put), Ok(()));
        };
        let sent = operation(other, 1, OperationState::Confirmed);
        let waiting = operation(other, 2, OperationState::Intended);
        let leaving = operation(other, 3, OperationState::Dispatched);
        let absent = operation(other, 4, OperationState::Intended).id;
        for held in [&sent, &waiting, &leaving] {
            put(held);
        }
        let kernel = Kernel::new(ports.ports(), WorkerId::mint(at, 4).expect("a worker id"));
        let unsent = |requested: &[OperationId]| kernel.leaves_unsent(task, requested.iter());
        assert_eq!(unsent(&[]), Ok(false), "the task holds no operation");
        assert_eq!(unsent(&[sent.id]), Ok(false), "another task's sent one");
        assert_eq!(unsent(&[waiting.id]), Ok(true), "another task's intent");
        assert_eq!(unsent(&[leaving.id]), Ok(true), "another task's mark");
        assert_eq!(unsent(&[absent]), Ok(true), "an absent operation");
        assert_eq!(unsent(&[sent.id, absent]), Ok(true));
        put(&operation(task, 5, OperationState::Confirmed));
        assert_eq!(unsent(&[sent.id]), Ok(false), "its own sent one");
        put(&operation(task, 6, OperationState::Dispatched));
        assert_eq!(unsent(&[]), Ok(true), "its own mark");
        assert_eq!(unsent(&[sent.id]), Ok(true), "its own mark");
    }

    /// `Stuck` simulates a stalled cursor by requesting the first page on every call to
    /// `pending_events_by_correlation` or `records_with`, and panics past four such calls.
    struct Stuck {
        inner: std::sync::Arc<dyn RecordStore>,
        reads: std::sync::atomic::AtomicUsize,
        /// When `inclusive` is true, `Stuck` prepends the cursor row if present, then truncates the page to
        /// `limit`.
        inclusive: bool,
    }

    impl Stuck {
        fn read(&self) {
            let n = self.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            assert!(n < 4, "a walk over a stuck store ends");
        }
        fn reads(&self) -> usize {
            self.reads.load(std::sync::atomic::Ordering::SeqCst)
        }
        fn page(
            &self,
            cursor: Option<Key>,
            limit: PageLimit,
            rest: Result<Vec<Versioned>, PortError>,
        ) -> Result<Vec<Versioned>, PortError> {
            let mut page = Vec::new();
            if let Some(key) = cursor {
                page.extend(self.inner.get(&key)?);
            }
            page.extend(rest?);
            page.truncate(limit.get());
            Ok(page)
        }
    }

    impl RecordStore for Stuck {
        fn now(&self) -> Result<Timestamp, PortError> {
            self.inner.now()
        }
        fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
            self.inner.get(key)
        }
        fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
            panic!("a kernel verb scans the {kind:?} records")
        }
        fn event_by_delivery(&self, delivery: &DeliveryId) -> Result<Option<Versioned>, PortError> {
            self.inner.event_by_delivery(delivery)
        }
        fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
            self.inner.pending_event_summary(source)
        }
        fn pending_events_by_correlation(
            &self,
            correlation: CorrelationId,
            after: Option<EventId>,
            limit: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            self.read();
            if self.inclusive {
                let rest = self
                    .inner
                    .pending_events_by_correlation(correlation, after, limit);
                return self.page(after.map(Key::Event), limit, rest);
            }
            self.inner
                .pending_events_by_correlation(correlation, None, limit)
        }
        fn open_waits_of_task(
            &self,
            task: TaskId,
            after: Option<CorrelationId>,
            limit: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            self.inner.open_waits_of_task(task, after, limit)
        }
        fn records_with(
            &self,
            entry: &IndexEntry,
            after: Option<&Key>,
            limit: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            self.read();
            if self.inclusive {
                let rest = self.inner.records_with(entry, after, limit);
                return self.page(after.cloned(), limit, rest);
            }
            self.inner.records_with(entry, None, limit)
        }
        fn records_due(
            &self,
            index: DueIndex,
            through: Timestamp,
            after: Option<&(Timestamp, Key)>,
            limit: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            self.inner.records_due(index, through, after, limit)
        }
        fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
            self.inner.commit(transaction)
        }
    }

    /// The finish and registration walks each return `Unavailable` after two page reads when the second page
    /// repeats the first.
    #[test]
    fn a_walk_over_a_page_that_repeats_returns_unavailable() {
        let ports = InMemoryPorts::new(0);
        let at = Timestamp::from_millis(1);
        let (Some(scope), Some(task), Some(other)) = (
            ScopeId::mint(at, 1),
            TaskId::mint(at, 2),
            TaskId::mint(at, 3),
        ) else {
            panic!("a time inside the 48-bit range")
        };
        let correlation = CorrelationId::mint(at, 4).expect("a time inside the 48-bit range");
        let compartment = CompartmentId::of(scope);
        let tracker = DestinationId::new("tracker").expect("a destination id");
        let source = SourceId::new("ci").expect("a source id");
        let mut batch = Transaction::new();
        for n in 0..PAGE_BOUND {
            let kind = EffectKind::new(&format!("effect-{n}")).expect("an effect kind");
            let id = OperationId::derive(compartment, task, Serves::Goal, &kind, &tracker);
            let hash = ContentHash::of(b"payload");
            let mut held = Operation::new(id, task, hash, tracker.clone(), scope, compartment, at);
            held.state = OperationState::Confirmed;
            held.receipt = Some(Receipt::new("receipt").expect("a receipt"));
            batch = batch.put(Record::Operation(held), Expect::Absent);
        }
        assert_eq!(ports.record_store().commit(batch), Ok(()));
        let mut batch = Transaction::new();
        for n in 0..PAGE_BOUND as u128 {
            let id = EventId::mint(at, 10 + n).expect("a time inside the 48-bit range");
            let key = DeliveryKey::new(&format!("d{n}")).expect("a delivery key");
            let delivery = DeliveryId::new(source.clone(), key);
            let kind = EventKind::new("build").expect("an event kind");
            let hash = ContentHash::of(b"payload");
            let mut event = Event::new(id, delivery, kind, hash, scope, compartment, at);
            event.correlation_id = Some(correlation);
            event.task = Some(other);
            batch = batch.put(Record::Event(event), Expect::Absent);
        }
        assert_eq!(ports.record_store().commit(batch), Ok(()));
        let worker = WorkerId::mint(at, 5).expect("a worker id");
        let stuck = |inclusive| {
            std::sync::Arc::new(Stuck {
                inner: ports.ports().record_store,
                reads: std::sync::atomic::AtomicUsize::new(0),
                inclusive,
            })
        };
        let kernel_over = |store: &std::sync::Arc<Stuck>| {
            let mut wired = ports.ports();
            wired.record_store = store.clone();
            Kernel::new(wired, worker)
        };
        let wait = Wait::new(
            correlation,
            task,
            Trigger::CompletionEvent,
            Timestamp::from_millis(100),
            CancelRule::WithTask,
            scope,
            compartment,
            at,
        );
        for inclusive in [false, true] {
            let finishing = stuck(inclusive);
            assert_eq!(
                kernel_over(&finishing).leaves_unsent(task, [].iter()),
                Err(KernelError::Unavailable),
                "inclusive: {inclusive}"
            );
            assert_eq!(finishing.reads(), 2, "the stalled page ends the walk");
            let registering = stuck(inclusive);
            assert_eq!(
                kernel_over(&registering).completion_of(&wait, Reach::ToEnd),
                Err(KernelError::Unavailable),
                "inclusive: {inclusive}"
            );
            assert_eq!(registering.reads(), 2, "the stalled page ends the walk");
        }
        assert_eq!(crate::advances(None, &1_u8), Ok(()));
        assert_eq!(crate::advances(Some(&1_u8), &2), Ok(()));
        let stalled = Err(KernelError::Unavailable);
        assert_eq!(crate::advances(Some(&1_u8), &1), stalled, "an equal key");
        assert_eq!(crate::advances(Some(&2_u8), &1), stalled, "an earlier key");
        let control = Kernel::new(ports.ports(), worker);
        assert_eq!(control.leaves_unsent(task, [].iter()), Ok(false));
        assert_eq!(control.completion_of(&wait, Reach::ToEnd), Ok(None));
    }
}
