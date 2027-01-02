use std::collections::{BTreeMap, BTreeSet};

use tod_core::machines;
use tod_core::ports::record_store::{
    Expect, IndexEntry, PageLimit, Record, TRANSACTION_BOUND, TaskRow, Transaction,
};
use tod_core::records::{
    ContentHash, CorrelationId, Event, EventId, EventStatus, Key, Operation, OperationState, Task,
    TaskId, TaskState, Timestamp, Wait, WaitState,
};
use tod_core::verbs::{Lease, SettleOutcome, Settlement, Step, StepEnd, WaitRequest};

use crate::ledger::{has_version_room, operation_id};
use crate::{Kernel, KernelError, Plan, advances, unavailable, unpack};

mod finish;
mod wake;

/// `OnePage` reads from the start, `Resume` advances a caller's cursor by one page, and `ToEnd`
/// walks the index until a match or the end. A full unmatched `Resume` page leaves a continuation.
pub(crate) enum Reach<'a> {
    OnePage,
    Resume(&'a mut Option<EventId>),
    ToEnd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CancelOutcome {
    Cancelled,
    SetAside,
}

/// `InPart` asks for the next plan of the same node.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum End {
    Done,
    Cancelled,
    SetAside,
    InPart,
}

/// One row of a read that asks for the first match alone.
pub(crate) const ONE: PageLimit = PageLimit::new(1).expect("1 lies inside the page bound");

/// `plan_effect` requires four version increments within `max_version`: one for the payload put and three for
/// the send.
const REPLACEMENT_VERSIONS: u64 = 4;

/// The step checks every intent before `plan_effect` stores the first payload. `max` is the record store's
/// `max_version`.
fn puts_intent(current: Option<&(Operation, Expect)>, max: u64) -> Result<bool, KernelError> {
    match current {
        Some((operation, _)) if operation.state != OperationState::Intended => Ok(false),
        Some((_, Expect::Version(version)))
            if !has_version_room(*version, REPLACEMENT_VERSIONS, max) =>
        {
            Err(KernelError::OutOfRange)
        }
        None if !has_version_room(0, REPLACEMENT_VERSIONS, max) => Err(KernelError::OutOfRange),
        _ => Ok(true),
    }
}

/// Callers must establish the correlation ID match before using `completes` to accept an event for `wait`.
pub(crate) fn completes(event: &Event, wait: &Wait) -> Result<(), KernelError> {
    if event.compartment != wait.compartment {
        return Err(KernelError::NotCorrelated);
    }
    if event.task.is_some_and(|bound| bound != wait.task) {
        return Err(KernelError::WrongTask);
    }
    Ok(())
}

/// The refusals that `plan_step` treats as valid for the task version `leased` read.
fn is_refusal(error: &KernelError) -> bool {
    match error {
        KernelError::IllegalTransition
        | KernelError::WrongTask
        | KernelError::NotFound(_)
        | KernelError::Unproven(_) => true,
        KernelError::NotBuilt
        | KernelError::Refused
        | KernelError::Denied(_)
        | KernelError::LeaseLost
        | KernelError::LeaseHeld
        | KernelError::Paused
        | KernelError::RestartBound
        | KernelError::TaskCancelled
        | KernelError::OutcomeUnknown
        | KernelError::SourceUnreadable
        | KernelError::Unavailable
        | KernelError::NotDue
        | KernelError::NotCorrelated
        | KernelError::WaitUnsettled
        | KernelError::WaitOpen
        | KernelError::FormLevel
        | KernelError::PayloadMissing
        | KernelError::TooLarge
        | KernelError::Contended
        | KernelError::OutOfRange
        | KernelError::NotLeased
        | KernelError::Trace(_) => false,
    }
}

/// A wait request judged against the store: a registered correlation id keeps its stored wait, and a new wait
/// comes with the pending event it completes, if one is stored.
#[expect(
    clippy::large_enum_variant,
    reason = "a plan lives for one call on the stack and is matched at once"
)]
enum WaitPlan {
    Registered(Wait),
    New(Wait, Option<(Event, u64)>),
}

/// What `register_wait` committed or found: the state of a wait found stored, or a wait its commit stored.
enum Registration {
    Found(WaitState),
    Stored(Wait),
}

impl Kernel {
    /// One fenced commit of the handled events, the step's waits and effect intents, and the task's next
    /// state, so an event is marked handled together with what continues it. After the fence and the task's
    /// state, the step judges its waits, its handled events, the continuation of a `Continue` mark, and then
    /// the park's witness or the finish's wait check and stages before the step stores a payload. A step that
    /// continues or parks also checks each effect's store versions and compares the step's commit size with
    /// `TRANSACTION_BOUND` before it stores a payload. A park whose
    /// new wait is born `Completed` lists that completion as handled. The task's one put reads its `woken` bit:
    /// a park of a task whose bit is set stores it `Pending` with the bit clear, and a continuing step that
    /// stores a new wait `Completed` beside a completion it does not list sets the bit. The put stores
    /// `grants_since_step` as 0. A wait this commit
    /// stores `Open` takes one further look for its completion after the commit.
    /// A continuing or parking step and `request_effect`
    /// share the checks in `plan_effect`. An effect whose stored operation is past `Intended` keeps the stored
    /// operation. A replacement of an `Intended` operation returns `Unavailable` after the `OutOfRange` check
    /// where exactly one of the effect and the stored operation names `owner`. A new or replacement intent to
    /// `owner` then reads the scope
    /// row keyed by `task.scope`: the read returns `NotFound` with that key for an absent row, and a row whose
    /// compartment differs from the task's returns `Unavailable`.
    /// When an effect matches an `Intended` row with fewer than four versions left, the step's store-version
    /// check returns `OutOfRange`, and `request_effect` returns the row's id.
    /// Each recheck settlement commit requires the fencing token of `lease`.
    /// Lease loss aborts the recheck settlement commit.
    /// Once the store acknowledges the step's own commit, `commit_step` returns `Ok(())` even if a recheck fails.
    /// If the store returns `Unavailable` for the step's commit, `commit_step` skips the rechecks and returns that error even if the commit applied.
    /// The plan moves a listed `Pending` event or a new wait's `Pending` completion to `Handled` only after
    /// `payload_stands` returns `Ok(())`. If `blobs.get` returns `Ok(None)` or bytes whose `ContentHash::of`
    /// differs from `event.payload_hash`, the call answers `PayloadMissing`; if `blobs.get` returns an error, the
    /// call answers `Unavailable`; either answer leaves the plan uncommitted.
    pub fn commit_step(&self, lease: &Lease, step: Step) -> Result<(), KernelError> {
        self.commit(lease, &step, false)
    }

    /// Each planning attempt returns `WrongTask` if the step names a wait registered to a task other than the
    /// leased task.
    /// With `refuse_foreign_waits` enabled, the planner returns `WrongTask` when a pending event's correlation ID
    /// resolves through storage to another task's wait.
    pub(crate) fn commit_own_step(&self, lease: &Lease, step: &Step) -> Result<(), KernelError> {
        self.commit(lease, step, true)
    }

    fn commit(
        &self,
        lease: &Lease,
        step: &Step,
        refuse_foreign_waits: bool,
    ) -> Result<(), KernelError> {
        let planned = self.attempt(|| self.plan_step(lease, step, refuse_foreign_waits));
        let opened = self.size_under(lease, planned)?;
        for wait in &opened {
            self.look_again(lease, wait);
        }
        Ok(())
    }

    /// A `TooLarge` answer stands only after `leased` accepts the lease again, so a lease lost during the call
    /// returns the fence's error.
    fn size_under<T>(
        &self,
        lease: &Lease,
        answer: Result<T, KernelError>,
    ) -> Result<T, KernelError> {
        if matches!(answer, Err(KernelError::TooLarge)) {
            self.leased(lease)?;
        }
        answer
    }

    /// The plan lists the waits that `commit_step` stores as `Open`. A refusal stands while the task row holds
    /// the version `leased` read. If the task version changes, `plan_step` returns `Plan::Retry` so the next
    /// attempt revalidates the lease.
    fn plan_step(
        &self,
        lease: &Lease,
        step: &Step,
        refuse_foreign_waits: bool,
    ) -> Result<Plan<Vec<Wait>>, KernelError> {
        let (task, version) = self.leased(lease)?;
        match self.plan_leased(lease, step, task, version, refuse_foreign_waits) {
            Err(refusal) if is_refusal(&refusal) => {
                self.answer_under(lease.task, version, Err(refusal))
            }
            planned => planned,
        }
    }

    /// The version check binds `answer` to the task state that justified it.
    pub(crate) fn answer_under<T>(
        &self,
        task: TaskId,
        version: u64,
        answer: Result<T, KernelError>,
    ) -> Result<Plan<T>, KernelError> {
        if self.unchanged(&[(Key::Task(task), Some(version))])? {
            answer.map(Plan::Done)
        } else {
            Ok(Plan::Retry)
        }
    }

    /// `leased` supplies `task` and its matching store `version`.
    fn plan_leased(
        &self,
        lease: &Lease,
        step: &Step,
        mut task: Task,
        version: u64,
        refuse_foreign_waits: bool,
    ) -> Result<Plan<Vec<Wait>>, KernelError> {
        if task.state != TaskState::Running {
            return Err(KernelError::IllegalTransition);
        }
        let mut events = BTreeMap::new();
        let mut transaction = Transaction::new().fence(lease.task, lease.token);
        // The task and state of each wait the step names, and whether this commit puts it.
        let (mut named, mut opened, mut lookups) = (BTreeMap::new(), Vec::new(), Vec::new());
        // `unlisted` holds the correlation id of a new wait that starts `Completed` with a completion id missing
        // from `step.handled`.
        let mut unlisted = None;
        for request in &step.waits {
            if named.contains_key(&request.correlation_id) {
                continue;
            }
            let correlation = request.correlation_id;
            match self.plan_wait(&task, request)? {
                WaitPlan::Registered(stored) => {
                    if refuse_foreign_waits && stored.task != task.id {
                        return Err(KernelError::WrongTask);
                    }
                    named.insert(correlation, (stored.task, stored.state, false));
                }
                WaitPlan::New(wait, completion) => {
                    let chosen = completion.as_ref().map(|(event, _)| event.id);
                    lookups.push((wait.clone(), chosen));
                    if let Some((completed, event_version)) = completion {
                        if !step.handled.contains(&completed.id) {
                            unlisted = Some(correlation);
                        }
                        events.insert(completed.id, (completed, event_version));
                    }
                    named.insert(correlation, (wait.task, wait.state, true));
                    if wait.state == WaitState::Open {
                        opened.push(wait.clone());
                    }
                    transaction = transaction.put(Record::Wait(wait), Expect::Absent);
                }
            }
        }
        for &id in &step.handled {
            let (mut event, event_version) = match events.remove(&id) {
                Some(planned) => planned,
                None => self.fetch::<Event>(Key::Event(id))?,
            };
            if event.task != Some(task.id) {
                return Err(KernelError::WrongTask);
            }
            // A completion can leave `Pending` only if its correlated wait has settled (invariant 3).
            // `plan_leased` reloads a stored wait it previously read as `Open`, so the completion check sees
            // any intervening settlement.
            if let Some(correlation) = event.correlation_id
                && event.status == EventStatus::Pending
            {
                let state = match named.get(&correlation) {
                    Some(&(_, state, put)) if put || state != WaitState::Open => Some(state),
                    _ => match self.load::<Wait>(&Key::Wait(correlation))? {
                        Some((wait, _)) if refuse_foreign_waits && wait.task != task.id => {
                            return Err(KernelError::WrongTask);
                        }
                        stored => stored.map(|(wait, _)| wait.state),
                    },
                };
                if state.is_none_or(|state| state == WaitState::Open) {
                    return Err(KernelError::IllegalTransition);
                }
            }
            if event.status == EventStatus::Pending {
                self.payload_stands(&event)?;
            }
            event.status = EventStatus::Handled;
            events.insert(id, (event, event_version));
        }
        let to = match step.then {
            StepEnd::Continue => TaskState::Running,
            StepEnd::Park => TaskState::Waiting,
            StepEnd::Finish => TaskState::Done,
        };
        // A continuing mark names its continuation: a wait of the lease's task or an effect (invariant 1).
        let own_wait = named.values().any(|&(owner, _, _)| owner == task.id);
        if to == TaskState::Running
            && !step.handled.is_empty()
            && !own_wait
            && step.effects.is_empty()
        {
            return Err(KernelError::IllegalTransition);
        }
        // If `step.handled` omits the completion id of a new wait that starts `Completed`, the kernel rechecks
        // the wait key before rejecting the park. A stored wait triggers `Plan::Retry`; continued absence
        // triggers `KernelError::IllegalTransition`.
        if to == TaskState::Waiting
            && let Some(correlation) = unlisted
        {
            if !self.unchanged(&[(Key::Wait(correlation), None)])? {
                return Ok(Plan::Retry);
            }
            return Err(KernelError::IllegalTransition);
        }
        let mut open_wait = !opened.is_empty();
        if matches!(to, TaskState::Waiting | TaskState::Done)
            && !open_wait
            && let Some((correlation, wait_version)) = self.open_wait_of(task.id)?
        {
            // A witness this step also puts conflicts on its `Absent` put, so the plan runs again. A finish that
            // meets a stored open wait reaches `machines::task` with `open_wait` set and is refused there.
            let put = named.get(&correlation).is_some_and(|&(_, _, put)| put);
            if to == TaskState::Waiting && !put {
                let expect = Expect::Version(wait_version);
                transaction = transaction.check(Key::Wait(correlation), expect);
            }
            open_wait = true;
        }
        let next = machines::task(task.state, to, open_wait)?;
        let mut requests = BTreeMap::new();
        for request in &step.effects {
            requests.insert(operation_id(&task, request), request);
        }
        let mut counted = Vec::new();
        if to == TaskState::Done {
            let Some(mut guards) = self.judge_finish(&task, requests.keys())? else {
                return Ok(Plan::Retry);
            };
            let fixed = |(key, _): &mut (Key, u64)| !matches!(key, Key::Link(_) | Key::Claim(_));
            for (key, guard_version) in guards.extract_if(.., fixed) {
                transaction = transaction.check(key, Expect::Version(guard_version));
            }
            counted = guards;
        } else {
            // A `stored_operation` error takes precedence over any `puts_intent` error in the batch.
            let mut stored = Vec::new();
            for (id, request) in requests {
                stored.push((request, self.stored_operation(&task, id)?));
            }
            let mut intents = Vec::new();
            let max = self.ports.record_store.max_version();
            for (request, current) in stored {
                if puts_intent(current.as_ref(), max)? {
                    intents.push((request, current));
                }
            }
            // The bound check reserves one entry for the task before `plan_effect` stores any payload. `rest`
            // holds the puts that follow in the commit, in its order: each intent, each handled event and the
            // task. The size refusal applies only to a plan whose completion choices and row expectations
            // still hold.
            if transaction.len() + intents.len() + events.len() + 1 > TRANSACTION_BOUND {
                let puts = intents.iter().map(|(request, current)| {
                    let expect = current
                        .as_ref()
                        .map_or(Expect::Absent, |(_, expect)| *expect);
                    (Key::Operation(operation_id(&task, request)), expect)
                });
                let marks = events.iter().map(|(&id, (_, event_version))| {
                    (Key::Event(id), Expect::Version(*event_version))
                });
                let rest = puts
                    .chain(marks)
                    .chain([(Key::Task(task.id), Expect::Version(version))]);
                if self.finds_again(&lookups)? && self.stands(&transaction)? && self.hold(rest)? {
                    return Err(KernelError::TooLarge);
                }
                return Ok(Plan::Retry);
            }
            for (request, current) in intents {
                if let Some((operation, expect)) = self.plan_effect(&task, request, current)? {
                    transaction = transaction.put(Record::Operation(operation), expect);
                }
            }
        }
        for (_, (event, event_version)) in events {
            let expect = Expect::Version(event_version);
            transaction = transaction.put(Record::Event(event), expect);
        }
        task.state = next;
        task.grants_since_step = 0;
        // The task's one put answers its `woken` bit: a park stores a woken task `Pending` with the bit clear,
        // and a continuing step whose new wait was born `Completed` beside an unlisted completion sets the bit.
        if next == TaskState::Waiting && task.woken {
            task.state = machines::task(next, TaskState::Pending, false)?;
            task.woken = false;
        } else if next == TaskState::Running && unlisted.is_some() {
            task.woken = true;
        }
        transaction = transaction.put(Record::Task(task), Expect::Version(version));
        let room = TRANSACTION_BOUND.saturating_sub(transaction.len());
        let mut counted = counted
            .into_iter()
            .map(|(key, guard_version)| (key, Expect::Version(guard_version)));
        for (key, expect) in counted.by_ref().take(room) {
            transaction = transaction.check(key, expect);
        }
        if !self.hold(counted)? {
            return Ok(Plan::Retry);
        }
        // The size refusal applies only to a plan whose completion choices and row expectations still hold.
        if transaction.len() > TRANSACTION_BOUND {
            if self.finds_again(&lookups)? && self.stands(&transaction)? {
                return Err(KernelError::TooLarge);
            }
            return Ok(Plan::Retry);
        }
        Ok(Plan::Commit(transaction, opened))
    }

    fn finds_again(&self, lookups: &[(Wait, Option<EventId>)]) -> Result<bool, KernelError> {
        for (wait, chosen) in lookups {
            let found = self.completion_of(wait, Reach::ToEnd)?;
            if found.map(|(event, _)| event.id) != *chosen {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// A pending event that already carries the correlation id completes the wait in the registering commit
    /// and is marked handled there, so an early completion stays observable until then. The registering commit
    /// puts the task's row as the lease check read it, so a finish planned before it conflicts on the task's key
    /// and reads the open waits again. If the finish commits first, registration retries: it returns the stored
    /// state if the finish created the same wait, or `IllegalTransition` if the wait is absent. A wait this call stores
    /// `Open` takes one further look for a completion after the commit, under the fence of `lease`.
    /// The call returns the state that look settles or finds, or `Open` where the look finds no completion or
    /// its read or commit fails.
    /// Under a lease that holds the task's current fencing token, a repeat by the lease's task returns the stored state.
    /// For a repeat, `answer_under` binds the stored wait state to the task row version read by `leased`.
    /// `register_wait` returns `WrongTask` if another task registered the same `correlation_id`.
    /// A new wait needs a `Running` task.
    /// A new wait born `Completed` moves its `Pending` completion to `Handled` only after `payload_stands`
    /// returns `Ok(())`; `PayloadMissing` or `Unavailable` from `payload_stands` ends the call with no wait stored.
    pub fn register_wait(
        &self,
        lease: &Lease,
        wait: WaitRequest,
    ) -> Result<WaitState, KernelError> {
        let registration = self.attempt(|| {
            let (task, version) = self.leased(lease)?;
            let stored = self.load::<Wait>(&Key::Wait(wait.correlation_id))?;
            let answer = match stored {
                Some((stored, _)) if stored.task != task.id => Err(KernelError::WrongTask),
                Some((stored, _)) => Ok(Registration::Found(stored.state)),
                None if task.state != TaskState::Running => Err(KernelError::IllegalTransition),
                None => return self.plan_registration(lease, task, version, &wait),
            };
            self.answer_under(task.id, version, answer)
        });
        Ok(match self.size_under(lease, registration)? {
            Registration::Found(state) => state,
            Registration::Stored(stored) if stored.state == WaitState::Open => {
                self.look_again(lease, &stored)
            }
            Registration::Stored(stored) => stored.state,
        })
    }

    /// `version` must identify the `task` row that `leased` read. The commit's one guard is the lease's fence,
    /// and its puts are that row unchanged under `version`, the wait, and the completion where one is stored.
    /// The task row's version guards which waits the task has; a plan that needs a wait still `Open` checks
    /// that wait's row.
    fn plan_registration(
        &self,
        lease: &Lease,
        task: Task,
        version: u64,
        request: &WaitRequest,
    ) -> Result<Plan<Registration>, KernelError> {
        let (new, completion) = self.new_wait(&task, request)?;
        let stored = new.clone();
        let mut transaction = Transaction::new()
            .fence(lease.task, lease.token)
            .put(Record::Task(task), Expect::Version(version))
            .put(Record::Wait(new), Expect::Absent);
        if let Some((event, event_version)) = completion {
            let expect = Expect::Version(event_version);
            transaction = transaction.put(Record::Event(event), expect);
        }
        Ok(Plan::Commit(transaction, Registration::Stored(stored)))
    }

    fn plan_wait(&self, task: &Task, request: &WaitRequest) -> Result<WaitPlan, KernelError> {
        if let Some((stored, _)) = self.load::<Wait>(&Key::Wait(request.correlation_id))? {
            return Ok(WaitPlan::Registered(stored));
        }
        let (wait, completion) = self.new_wait(task, request)?;
        Ok(WaitPlan::New(wait, completion))
    }

    fn new_wait(
        &self,
        task: &Task,
        request: &WaitRequest,
    ) -> Result<(Wait, Option<(Event, u64)>), KernelError> {
        let correlation = request.correlation_id;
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
                self.payload_stands(&event)?;
                wait.state = machines::wait(wait.state, WaitState::Completed)?;
                event.status = EventStatus::Handled;
                event.task = Some(task.id);
                Some((event, event_version))
            }
            None => None,
        };
        Ok((wait, completion))
    }

    /// When `completion_of` finds a completion, `settle_under` guards the settlement commit with the lease fence.
    /// `look_again` returns the settled or previously stored state. It returns `Open` if `completion_of` finds no
    /// completion or fails, or if `settle_under` fails.
    /// Lease loss aborts the settlement transaction.
    fn look_again(&self, lease: &Lease, wait: &Wait) -> WaitState {
        let Ok(Some((event, _))) = self.completion_of(wait, Reach::ToEnd) else {
            return WaitState::Open;
        };
        let completion = Settlement::Completion(event.id);
        match self.settle_under(Some(lease), wait.correlation_id, completion, None) {
            Ok((SettleOutcome::Settled, _)) => WaitState::Completed,
            Ok((SettleOutcome::AlreadySettled(state), _)) => state,
            _ => WaitState::Open,
        }
    }

    /// The first pending event, in key order, that carries the wait's correlation id, stands in the wait's
    /// compartment and is unbound or bound to the wait's task, found within `reach` of that id's pending events.
    /// An event of another compartment is passed over and stays `Pending` and unbound. `wait` is stored or planned.
    /// Event IDs must strictly increase within each page, including after its first match, and across
    /// pages; otherwise the read ends with `Unavailable`. The search returns `Unavailable` when a correlation
    /// page exceeds its requested row limit.
    ///
    /// Until a wait registers, correlated events keep their binding and stay pending: binding an unbound
    /// completion or handling a pending one requires its wait. A walk with no match therefore witnesses
    /// absence at its first read. Finding the same event and version on a second walk establishes that it
    /// existed at that walk's first read. Any earlier match present then would have persisted until its
    /// page. A competing registration conflicts with the new wait's `Absent` put.
    pub(crate) fn completion_of(
        &self,
        wait: &Wait,
        mut reach: Reach<'_>,
    ) -> Result<Option<(Event, u64)>, KernelError> {
        let store = &self.ports.record_store;
        let mut candidate = None;
        self.attempt(|| {
            let mut after = match &reach {
                Reach::Resume(cursor) => **cursor,
                _ => None,
            };
            loop {
                let first_page = after.is_none();
                let page = store
                    .pending_events_by_correlation(wait.correlation_id, after, PageLimit::MAX)
                    .map_err(unavailable)?;
                if page.len() > PageLimit::MAX.get() {
                    return Err(KernelError::Unavailable);
                }
                let short = page.len() < PageLimit::MAX.get();
                let mut found = None;
                for row in page {
                    let (event, version) = unpack::<Event>(row)?;
                    advances(after.as_ref(), &event.id)?;
                    if event.correlation_id != Some(wait.correlation_id)
                        || event.status != EventStatus::Pending
                    {
                        return Err(KernelError::Unavailable);
                    }
                    after = Some(event.id);
                    if found.is_none() && completes(&event, wait).is_ok() {
                        found = Some((event, version));
                    }
                }
                if let Some((event, version)) = found {
                    let witness = Some((event.id, version));
                    if first_page || matches!(reach, Reach::Resume(_)) || candidate == witness {
                        return Ok(Plan::Done(Some((event, version))));
                    }
                    candidate = witness;
                    return Ok(Plan::Retry);
                }
                if let Reach::Resume(cursor) = &mut reach {
                    **cursor = if short { None } else { after };
                }
                if short || !matches!(reach, Reach::ToEnd) {
                    return Ok(Plan::Done(None));
                }
            }
        })
    }

    /// The first `Open` wait of `task` in key order, with its store version.
    fn open_wait_of(&self, task: TaskId) -> Result<Option<(CorrelationId, u64)>, KernelError> {
        let open = self
            .ports
            .record_store
            .open_waits_of_task(task, None, ONE)
            .map_err(unavailable)?;
        let first = open.into_iter().next().map(unpack::<Wait>).transpose()?;
        Ok(first.map(|(wait, version)| (wait.correlation_id, version)))
    }

    /// One unfenced commit settles an `Open` wait under its version, marks a completion event handled, returns
    /// a `Waiting` task to `Pending` and puts a `Running` task whose `woken` bit is clear with the bit set; a
    /// task in another state, or `Running` with the bit set, is checked at its version. A completion is judged
    /// before the wait's state: the event must exist, carry the wait's correlation id, stand in the wait's
    /// compartment and be unbound or bound to the wait's task. A completion offered to a settled wait ends
    /// `Handled` and bound to the wait's task, in a commit of the event alone, and the call returns
    /// `AlreadySettled`; an event already handled is left as stored. A settled wait keeps its record and its
    /// store version, and a timeout offered to it answers `AlreadySettled` at any store time.
    /// A `Pending` completion moves to `Handled` after `payload_stands` returns `Ok(())`. Its `PayloadMissing` or
    /// `Unavailable` ends the call with the store unchanged and the event still `Pending`. A
    /// `Settlement::Timeout` offered to the `Open` wait at or past `wait.deadline` settles it `TimedOut`.
    pub fn settle_wait(
        &self,
        correlation_id: CorrelationId,
        settlement: Settlement,
    ) -> Result<SettleOutcome, KernelError> {
        self.settle_under(None, correlation_id, settlement, None)
            .map(|(outcome, _)| outcome)
    }

    /// Returns `(outcome, true)` when this settlement committed a new event binding. With `Some(deadline)` in `listed`,
    /// each attempt of a `Settlement::Timeout` returns `NotDue` where the `Open` wait it loads holds another deadline.
    pub(crate) fn settle_event(
        &self,
        correlation_id: CorrelationId,
        settlement: Settlement,
        listed: Option<Timestamp>,
    ) -> Result<(SettleOutcome, bool), KernelError> {
        self.settle_under(None, correlation_id, settlement, listed)
    }

    /// With `Some(lease)`, `settle_under` adds the lease fence as the first guard of each transaction.
    /// The fence judges the token of `lease.task` alone, so it guards the settlement of that task's waits,
    /// and the further look sets the bit of its running task under its verb's fence.
    fn settle_under(
        &self,
        lease: Option<&Lease>,
        correlation_id: CorrelationId,
        settlement: Settlement,
        listed: Option<Timestamp>,
    ) -> Result<(SettleOutcome, bool), KernelError> {
        self.attempt(|| {
            let Some((mut wait, version)) = self.load::<Wait>(&Key::Wait(correlation_id))? else {
                return Ok(Plan::Done((SettleOutcome::NotRegistered, false)));
            };
            let settled = SettleOutcome::AlreadySettled(wait.state);
            let mut transaction = Transaction::new();
            if let Some(lease) = lease {
                debug_assert_eq!(
                    lease.task, wait.task,
                    "a fenced settlement names a wait of the lease's task"
                );
                transaction = transaction.fence(lease.task, lease.token);
            }
            let mut bound = false;
            let to = match settlement {
                Settlement::Completion(id) => {
                    let (mut event, event_version) = self.fetch::<Event>(Key::Event(id))?;
                    if event.correlation_id != Some(correlation_id) {
                        return Err(KernelError::NotCorrelated);
                    }
                    completes(&event, &wait)?;
                    let open = wait.state == WaitState::Open;
                    let unbound = event.task.is_none();
                    if event.status == EventStatus::Handled && !(open && unbound) {
                        if !open {
                            return Ok(Plan::Done((settled, false)));
                        }
                    } else {
                        if event.status == EventStatus::Pending {
                            self.payload_stands(&event)?;
                        }
                        event.status = EventStatus::Handled;
                        bound = unbound;
                        event.task = Some(wait.task);
                        let expect = Expect::Version(event_version);
                        transaction = transaction.put(Record::Event(event), expect);
                        if !open {
                            return Ok(Plan::Commit(transaction, (settled, bound)));
                        }
                    }
                    WaitState::Completed
                }
                Settlement::Timeout => {
                    if wait.state != WaitState::Open {
                        return Ok(Plan::Done((settled, false)));
                    }
                    if listed.is_some_and(|at| at != wait.deadline) || self.now()? < wait.deadline {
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
                Some((mut held, task_version))
                    if held.state == TaskState::Running && !held.woken =>
                {
                    held.woken = true;
                    transaction.put(Record::Task(held), Expect::Version(task_version))
                }
                Some((_, task_version)) => transaction.check(key, Expect::Version(task_version)),
                None => transaction.check(key, Expect::Absent),
            };
            Ok(Plan::Commit(transaction, (SettleOutcome::Settled, bound)))
        })
    }

    /// `plan_leased`, `new_wait` and `settle_under` call this ahead of each move of a `Pending` event to `Handled`,
    /// so a lost payload leaves its event `Pending`.
    pub(crate) fn payload_stands(&self, event: &Event) -> Result<(), KernelError> {
        let blobs = &self.ports.blob_store;
        match blobs.get(event.compartment, &event.payload_hash) {
            Ok(Some(bytes)) if ContentHash::of(&bytes) == event.payload_hash => Ok(()),
            Ok(_) => Err(KernelError::PayloadMissing),
            Err(error) => Err(unavailable(error)),
        }
    }

    /// `cancel` with its outcome left out: it returns `Ok(())` also for a task that `cancel` sets aside.
    pub fn cancel_task(&self, task: TaskId) -> Result<(), KernelError> {
        self.cancel(task).map(drop)
    }

    /// Cancellation visits `task` and its descendants in parent-first order through `IndexEntry::ChildOf`, and
    /// reads a node's children after processing that node. A task met again is skipped and the walk goes on
    /// with the other tasks it holds, so a parent cycle that stored rows hold cannot keep it running.
    ///
    /// For a `task` whose stored body does not decode, `cancel` cancels its open waits and then marks its bound pending
    /// events `Handled`, in groups. It returns `SetAside`, and writes neither the row nor a descendant. An event whose
    /// `correlation_id` names no settled wait stays pending, and the answer is then `WaitUnsettled`. It is `WaitOpen`, with
    /// no event marked, where a wait of the task still reads `Open`, since its `OpenWaitTask` entry is missing. Where the store
    /// takes no put of an event and one is pending for `task`, the answer is `FormLevel` and no row is written.
    pub fn cancel(&self, task: TaskId) -> Result<CancelOutcome, KernelError> {
        let mut nodes = vec![(task, true)];
        let mut visited = BTreeSet::new();
        while let Some((node, root)) = nodes.pop() {
            if !visited.insert(node) {
                continue;
            }
            let (mut ended, mut part) = (End::InPart, false);
            while ended == End::InPart {
                ended = self.attempt(|| self.cancel_node(node, root, part))?;
                part = true;
            }
            if ended == End::SetAside {
                return Ok(CancelOutcome::SetAside);
            }
            if ended == End::Cancelled {
                while self.attempt(|| self.cancel_open_waits(Transaction::new(), node))? {}
            }
            let children = self
                .holding_as(&IndexEntry::ChildOf(node), |(child, _): (Task, u64)| {
                    child.id
                })?;
            nodes.extend(children.into_iter().map(|child| (child, false)));
        }
        Ok(CancelOutcome::Cancelled)
    }

    /// When a node transitions to `Cancelled`, the same commit advances its `fencing_token`. A node below the root whose
    /// body does not decode is `Unavailable`. With `part`, behind a committed group, a `Done` root is `Contended`.
    fn cancel_node(&self, node: TaskId, root: bool, part: bool) -> Result<Plan<End>, KernelError> {
        let row = self.task_row(node)?;
        let row = row.ok_or(KernelError::NotFound(Key::Task(node)))?;
        let (mut held, version) = match row {
            TaskRow::Sound(row) => unpack::<Task>(row)?,
            TaskRow::Undecoded { version, .. } if root => return self.aside(node, version),
            TaskRow::Undecoded { .. } => return Err(KernelError::Unavailable),
        };
        match held.state {
            TaskState::Cancelled => return Ok(Plan::Done(End::Cancelled)),
            TaskState::Done if !root => return Ok(Plan::Done(End::Done)),
            TaskState::Done if part => return Err(KernelError::Contended),
            _ => {}
        }
        held.state = machines::task(held.state, TaskState::Cancelled, false)?;
        held.fencing_token = held
            .fencing_token
            .successor()
            .ok_or(KernelError::OutOfRange)?;
        let put = Transaction::new().put(Record::Task(held), Expect::Version(version));
        Ok(Plan::Commit(put, End::Cancelled))
    }

    /// Adds to `transaction` the cancel of as many open waits of `task` as fit in `TRANSACTION_BOUND`, with `true`
    /// while one is planned.
    pub(crate) fn cancel_open_waits(
        &self,
        mut transaction: Transaction,
        task: TaskId,
    ) -> Result<Plan<bool>, KernelError> {
        let room = PageLimit::new(TRANSACTION_BOUND - transaction.len());
        let open = self
            .ports
            .record_store
            .open_waits_of_task(task, None, room.ok_or(KernelError::TooLarge)?)
            .map_err(unavailable)?;
        for row in open {
            let (mut wait, version) = unpack::<Wait>(row)?;
            wait.state = machines::wait(wait.state, WaitState::Cancelled)?;
            transaction = transaction.put(Record::Wait(wait), Expect::Version(version));
        }
        if transaction.puts().is_empty() {
            return Ok(Plan::Done(false));
        }
        Ok(Plan::Commit(transaction, true))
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
        OperationState, Receipt, ScopeId, Serves, SourceId, Task, TaskId, Timestamp, Trigger, Wait,
        WorkerId,
    };

    use super::{Reach, is_refusal};
    use crate::{Kernel, KernelError};

    /// `plan_step` answers a refusal of its own plan under the task's version. `Paused` and `RestartBound` are
    /// answers of `claim`, and `is_refusal` holds neither.
    #[test]
    fn is_refusal_holds_neither_refusal_of_claim() {
        for error in [KernelError::Paused, KernelError::RestartBound] {
            assert!(!is_refusal(&error), "{error:?}");
        }
    }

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
        let finisher = Task::new(task, Serves::Goal, scope, compartment, at);
        let entry = IndexEntry::OperationTask(task);
        let ids = |kernel: &Kernel| {
            let mut rows = Vec::new();
            kernel
                .visit_holding(&entry, |held: Operation, _| rows.push(held.id))
                .map(|()| rows)
        };
        let mut want: Vec<OperationId> = own.iter().map(|held| held.id).collect();
        assert_eq!(
            ids(&kernel),
            Ok(want.clone()),
            "one full page and an empty one"
        );
        assert_eq!(kernel.holds_unconfirmed(&finisher, [].iter()), Ok(false));
        want.push(last.id);
        assert_eq!(
            store.commit(Transaction::new().put(Record::Operation(last), Expect::Absent)),
            Ok(())
        );
        assert_eq!(ids(&kernel), Ok(want), "the 65th row on the second page");
        assert_eq!(kernel.holds_unconfirmed(&finisher, [].iter()), Ok(true));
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
        let finisher = Task::new(task, Serves::Goal, scope, compartment, at);
        let unsent =
            |requested: &[OperationId]| kernel.holds_unconfirmed(&finisher, requested.iter());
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
        fn max_version(&self) -> u64 {
            self.inner.max_version()
        }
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
        let finisher = Task::new(task, Serves::Goal, scope, compartment, at);
        for inclusive in [false, true] {
            let finishing = stuck(inclusive);
            assert_eq!(
                kernel_over(&finishing).holds_unconfirmed(&finisher, [].iter()),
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
        assert_eq!(control.holds_unconfirmed(&finisher, [].iter()), Ok(false));
        assert_eq!(control.completion_of(&wait, Reach::ToEnd), Ok(None));
    }
}
