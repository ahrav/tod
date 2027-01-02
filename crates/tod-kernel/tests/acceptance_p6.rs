//! The gate's rules over the stored task row: `read` stores the two facts its served record owes, `dispatch`
//! holds the send of a task that holds both, `propose_change` refuses every target, a flagged claim is served
//! within its own scope, and a completion settles a wait of its own compartment alone.
//!
//! Each case seeds its choice stream with `TOD_SEED` and its label.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{
    CommitError, Expect, Guard, InMemoryRecordStore, Record, RecordKind, RecordStore,
    TRANSACTION_BOUND, Transaction,
};
use tod_core::ports::sandbox::COMMAND_V1;
use tod_core::records::{
    Authority, Budget, ClaimId, ClaimState, CompartmentId, ConnectionState, ContentHash,
    CorrelationId, Cost, CredentialRef, DeliveryKey, DestinationId, EffectKind, EventId, EventKind,
    EventStatus, FencingToken, InstructionVersion, Key, LinkId, LinkKind, ModelVersion, Note,
    NoteId, OperationId, OperationState, Origin, Receipt, RunId, Scope, ScopeId, Serves,
    SourceCursor, SourceId, Spend, Statement, Subject, SubjectId, SubjectKind, Task, TaskId,
    TaskState, Timestamp, TraceId, WaitState, WorkerId,
};
use tod_core::trace::TraceLabel;
use tod_core::verbs::ProviderPolicy;
use tod_core::verbs::{
    ChangeRequest, DueWait, EffectRequest, HealthState, IntakeHealth, IntakeOutcome, JobOutput,
    JobReport, LEASE_TERM_MS, Lease, ModelOutcome, ModelPolicy, Question, SettleOutcome,
    Settlement, Step, StepEnd, ToolRequest, WakeContext, Work,
};
use tod_kernel::{DenialKind, Kernel, KernelError};

mod support;

#[path = "support/p5.rs"]
#[allow(dead_code, reason = "the spend-cap support serves its own cases too")]
mod p5;

use p5::budget_note;
use support::*;

const PUBLISH: KernelError = KernelError::Denied(DenialKind::Publish);
const READ: KernelError = KernelError::Denied(DenialKind::Read);
const OVERSIGHT: KernelError = KernelError::Denied(DenialKind::Oversight);
const BUDGET: KernelError = KernelError::Denied(DenialKind::Budget);

/// Every stored record with its store version, the commit count of the rig kernel's handle and the rig
/// destination's call log.
type State = (
    Vec<tod_core::ports::record_store::Versioned>,
    u64,
    Vec<Call>,
);

/// The rig with its kernel over the hooked store, the case's stream of choices, a second compartment, `far`'s,
/// that the rig's root scope reads beside its own, and the verb of the sweep's call in progress.
struct World {
    rig: Rig,
    store: Arc<Hooked>,
    stream: RefCell<Stream>,
    far: ScopeId,
    verb: Arc<Mutex<Option<&'static str>>>,
}

impl World {
    fn new(label: &str) -> Self {
        let (rig, store) = Rig::over(Hooked::over);
        let far = ScopeId::mint(rig.at(), rig.draw()).unwrap();
        let world = Self {
            rig,
            store,
            stream: RefCell::new(Stream::new(tod_seed(), label)),
            far,
            verb: Arc::default(),
        };
        let reads = [world.home(), world.far()];
        world.put_scope(world.rig.scope, None, &reads, true);
        world
    }

    /// `funded` gives the root scope enough budget for a model turn's hold. It commits the cap before
    /// returning, so tests arm commit recording after setup.
    fn funded(label: &str) -> Self {
        let world = Self::new(label);
        let root = world.rig.row(&Key::Scope(world.rig.scope));
        let Record::Scope(mut scope) = root.into_record() else {
            unreachable!("a scope under a scope key")
        };
        scope.budget = Budget::capped_at(Cost::from_billionths(1 << 40));
        world.rig.put(Record::Scope(scope));
        world
    }

    fn observer(&self) -> &InMemoryRecordStore {
        self.rig.observer()
    }

    fn kernel(&self) -> &Kernel {
        &self.rig.kernel
    }

    /// Reads an applied commit for `record_commits`: the kinds it puts, under the verb of the sweep's call in
    /// progress.
    fn commit_reader(&self) -> impl Fn(&Transaction) -> Commit + Send + 'static {
        let verb = self.verb.clone();
        move |transaction| {
            let kinds = transaction.puts().iter().map(|put| put.record().kind());
            (*locked(&verb), kinds.collect())
        }
    }

    /// The handle the rig's kernel commits through.
    fn caller(&self) -> &InMemoryRecordStore {
        self.store.records()
    }

    fn draw(&self) -> u64 {
        self.stream.borrow_mut().draw()
    }

    fn home(&self) -> CompartmentId {
        CompartmentId::of(self.rig.scope)
    }

    fn far(&self) -> CompartmentId {
        CompartmentId::of(self.far)
    }

    fn scope_id(&self) -> ScopeId {
        ScopeId::mint(self.rig.at(), self.rig.draw()).unwrap()
    }

    /// The owner's commit of scope `id` under `parent`, reading `reads` and publishing to `tracker` where
    /// `publish` holds.
    fn put_scope(
        &self,
        id: ScopeId,
        parent: Option<ScopeId>,
        reads: &[CompartmentId],
        publish: bool,
    ) {
        let mut authority = Authority::empty();
        for &compartment in reads {
            authority = authority.with_read(compartment);
        }
        if publish {
            authority = authority.with_publish(tracker());
        }
        let budget = Budget::capped_at(Cost::from_billionths(1));
        let mut scope = Scope::new(id, authority, budget, CompartmentId::of(id), self.rig.at());
        scope.parent = parent;
        self.rig.put(Record::Scope(scope));
    }

    fn scopes(&self) -> Vec<tod_core::ports::record_store::Versioned> {
        self.observer().scan(RecordKind::Scope).unwrap()
    }

    /// A budget refusal commits only the scope's alert note and leaves the destination log unchanged.
    fn assert_alert_alone(&self, before: &State, after: &State) {
        let scope = Key::Scope(self.rig.scope);
        let read = before.0.iter().find(|row| row.record().key() == scope);
        let version = read.expect("the rig's scope row").version();
        let Key::Note(id) = budget_note(&self.rig, self.rig.scope, version) else {
            unreachable!("a note key")
        };
        let body = ContentHash::of(b"tod alert v1: budget");
        let now = self.observer().now().unwrap();
        let mut note = Note::new(id, body, self.rig.scope, self.home(), now);
        note.sources = vec![scope];
        let mut rows = after.0.clone();
        let at = rows
            .iter()
            .position(|row| row.record().key() == Key::Note(id));
        let row = rows.remove(at.expect("the refusal's alert note stands at its derived id"));
        assert_eq!(
            (row.record(), row.version()),
            (&Record::Note(note), 1),
            "the refusal's commit made the note: the alert's text hash and the scope's key"
        );
        assert_eq!(rows, before.0, "the refusal writes its alert's note alone");
        assert_eq!(after.1, before.1 + 1, "the refusal commits once");
        assert_eq!(after.2, before.2, "the refusal reaches no destination");
    }

    fn task_in(&self, scope: ScopeId, compartment: CompartmentId, facts: (bool, bool)) -> TaskId {
        let id = TaskId::mint(self.rig.at(), self.rig.draw()).unwrap();
        let mut task = Task::new(id, Serves::Goal, scope, compartment, self.rig.at());
        (task.exposed, task.read_private) = facts;
        self.rig.put(Record::Task(task));
        id
    }

    fn clean_task(&self) -> TaskId {
        self.task_in(self.rig.scope, self.home(), (false, false))
    }

    fn facts(&self, task: TaskId) -> (bool, bool) {
        let (task, _) = self.rig.task(task);
        (task.exposed, task.read_private)
    }

    fn subject_in(&self, scope: ScopeId, compartment: CompartmentId) -> Key {
        let id = SubjectId::mint(self.rig.at(), self.rig.draw()).unwrap();
        let kind = SubjectKind::new("test").unwrap();
        let subject = Subject::new(id, kind, scope, compartment, self.rig.at());
        self.rig.put(Record::Subject(subject));
        Key::Subject(id)
    }

    fn claim_in(
        &self,
        scope: ScopeId,
        compartment: CompartmentId,
        flag: bool,
        state: ClaimState,
    ) -> Key {
        let Key::Subject(subject) = self.subject_in(scope, compartment) else {
            unreachable!("a subject key")
        };
        self.twin_of(subject, scope, compartment, flag, state)
    }

    /// Claims for the same `subject` share a statement and evidence hash.
    fn twin_of(
        &self,
        subject: SubjectId,
        scope: ScopeId,
        compartment: CompartmentId,
        flag: bool,
        state: ClaimState,
    ) -> Key {
        let id = ClaimId::mint(self.rig.at(), self.rig.draw()).unwrap();
        let statement = Statement::new(&format!("subject {subject:?} fails")).unwrap();
        let run = RunId::mint(self.rig.at(), 1).unwrap();
        let mut claim = tod_core::records::Claim::new(
            id,
            subject,
            statement,
            run,
            flag,
            scope,
            compartment,
            self.rig.at(),
        );
        claim.state = state;
        let hash = ContentHash::of(format!("{subject:?}").as_bytes());
        claim.evidence = vec![tod_core::records::EvidenceRef::Blob(hash)];
        self.rig.put(Record::Claim(claim));
        Key::Claim(id)
    }

    fn note_in(&self, scope: ScopeId, compartment: CompartmentId, sources: Vec<Key>) -> Key {
        let id = NoteId::mint(self.rig.at(), self.rig.draw()).unwrap();
        let body = ContentHash::of(b"a derived note");
        let mut note = Note::new(id, body, scope, compartment, self.rig.at());
        note.sources = sources;
        self.rig.put(Record::Note(note));
        Key::Note(id)
    }

    fn event_in(&self, source: &SourceId, status: EventStatus, task: Option<TaskId>) -> Key {
        let id = EventId::mint(self.rig.at(), self.rig.draw()).unwrap();
        let key = DeliveryKey::new(&format!("held-{}", self.draw())).unwrap();
        let delivery = tod_core::records::DeliveryId::new(source.clone(), key);
        let kind = EventKind::new("build").unwrap();
        let hash = ContentHash::of(b"an event");
        let (scope, at) = (self.rig.scope, self.rig.at());
        let mut event =
            tod_core::records::Event::new(id, delivery, kind, hash, scope, self.home(), at);
        (event.status, event.task) = (status, task);
        self.rig.put(Record::Event(event));
        Key::Event(id)
    }

    fn effect(&self, tag: &str, to: &DestinationId) -> EffectRequest {
        let payload = format!("{tag} {}", self.draw()).into_bytes();
        EffectRequest::new(EffectKind::new(tag).unwrap(), to.clone(), payload)
    }

    fn intend(
        &self,
        lease: &Lease,
        compartment: CompartmentId,
        effect: EffectRequest,
    ) -> OperationId {
        let (kind, to) = (&effect.kind, &effect.destination);
        let want = OperationId::derive(compartment, lease.task, Serves::Goal, kind, to);
        assert_eq!(self.kernel().request_effect(lease, effect), Ok(want));
        want
    }

    fn state(&self) -> State {
        let log = self.rig.destination.log();
        (snapshot(self.observer()), self.caller().commits(), log)
    }

    fn trace_of(&self, task: TaskId) -> Key {
        let id = TraceId::mint(self.rig.at(), self.rig.draw()).unwrap();
        let run = RunId::mint(self.rig.at(), 3).unwrap();
        let kind = tod_core::records::TraceKind::new("request").unwrap();
        let payload = tod_core::records::PayloadRef::Stored(ContentHash::of(b"a trace"));
        let cost = Cost::from_billionths(1);
        let (scope, at) = (self.rig.scope, self.rig.at());
        let entry = tod_core::records::TraceEntry::new(
            id,
            task,
            run,
            kind,
            payload,
            cost,
            scope,
            self.home(),
            at,
        );
        self.rig.put(Record::TraceEntry(entry));
        Key::TraceEntry(id)
    }

    fn records(&self) -> Vec<Record> {
        let rows = snapshot(self.observer()).into_iter();
        rows.map(tod_core::ports::record_store::Versioned::into_record)
            .collect()
    }

    /// Only the rig's source's pending-event count determines whether `health` reports `Quiet` or `Busy`.
    fn health(&self) -> IntakeHealth {
        let source = &self.rig.source;
        let key = Key::SourceCursor(source.clone());
        let Record::SourceCursor(cursor) = self.rig.row(&key).into_record() else {
            unreachable!("a cursor key")
        };
        let mut pending = Vec::new();
        for record in self.records() {
            if let Record::Event(event) = record
                && event.delivery_id.source() == source
                && event.status == EventStatus::Pending
            {
                pending.push(event.created_at);
            }
        }
        let state = if pending.is_empty() {
            HealthState::Quiet
        } else {
            HealthState::Busy
        };
        let mut health = IntakeHealth::new(state, cursor.position, pending.len());
        health.checked_at = cursor.checked_at;
        health.oldest_pending_at = pending.into_iter().min();
        health
    }

    fn work(&self, limit: usize) -> Work {
        let now = self.observer().now().unwrap();
        let records = self.records();
        let (mut claimable, mut due) = (Vec::new(), Vec::new());
        for record in &records {
            match record {
                Record::Task(task)
                    if matches!(task.state, TaskState::Pending | TaskState::Running) =>
                {
                    let from = match task.lease_expires_at {
                        None => Some(task.created_at.as_millis()),
                        Some(expiry) => expiry.as_millis().checked_add(1),
                    };
                    let from = from.map(Timestamp::from_millis).filter(|from| *from <= now);
                    claimable.extend(from.map(|from| (from, task.id)));
                }
                Record::Wait(wait) if wait.state == WaitState::Open && wait.deadline <= now => {
                    let completes = |record: &&Record| {
                        matches!(record, Record::Event(event)
                            if event.correlation_id == Some(wait.correlation_id)
                                && event.status == EventStatus::Pending
                                && event.compartment == wait.compartment
                                && event.task.is_none_or(|bound| bound == wait.task))
                    };
                    let offer = match records.iter().find(completes) {
                        Some(Record::Event(event)) => Settlement::Completion(event.id),
                        _ => Settlement::Timeout,
                    };
                    due.push((wait.deadline, DueWait::new(wait.correlation_id, offer)));
                }
                _ => {}
            }
        }
        claimable.sort();
        due.sort_by_key(|(deadline, wait)| (*deadline, wait.correlation_id));
        let claimable = claimable.into_iter().take(limit).map(|(_, id)| id);
        let due = due.into_iter().take(limit).map(|(_, wait)| wait);
        Work::new(claimable.collect(), due.collect())
    }

    fn context(&self, task: TaskId) -> WakeContext {
        let (row, _) = self.rig.task(task);
        let (mut operations, mut waits, mut pending) = (Vec::new(), Vec::new(), Vec::new());
        for record in self.records() {
            match record {
                Record::Operation(operation) if operation.task == task => {
                    operations.push(operation);
                }
                Record::Wait(wait) if wait.task == task => waits.push(wait),
                Record::Event(event)
                    if event.task == Some(task) && event.status == EventStatus::Pending =>
                {
                    pending.push(event.id);
                }
                _ => {}
            }
        }
        let rank = |state| match state {
            OperationState::Unknown => 0,
            OperationState::Dispatched => 1,
            OperationState::Intended => 2,
            OperationState::Failed => 3,
            OperationState::Confirmed => 4,
        };
        operations.sort_by_key(|operation| (rank(operation.state), operation.id));
        waits.sort_by_key(|wait| (wait.state != WaitState::Open, wait.correlation_id));
        let (mut goals, mut next) = (Vec::new(), Some(row.scope));
        while let Some(id) = next {
            let Record::Scope(scope) = self.rig.row(&Key::Scope(id)).into_record() else {
                unreachable!("a scope key")
            };
            goals.push(scope.goal_version);
            next = scope.parent;
        }
        WakeContext::new(row, goals, operations, waits, pending)
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Typed {
    Lease(Lease),
    Wait(WaitState),
    Taken(IntakeOutcome),
    Health(IntakeHealth),
    Pending(Vec<EventId>),
    Bound(Option<TaskId>),
    Settled(SettleOutcome),
    Served(Box<Record>),
    Done,
    Intent(OperationId),
    Sent(OperationState),
    Work(Work),
    Context(Box<WakeContext>),
    Asked(CorrelationId),
    Jobs(Vec<JobReport>),
    Log(JobOutput),
    Begun(TraceId),
    Turn(ModelOutcome),
}

macro_rules! typed {
    ($($from:ty => $into:expr),+ $(,)?) => {$(
        impl From<$from> for Typed {
            fn from(value: $from) -> Self {
                $into(value)
            }
        }
    )+};
}

typed! {
    Lease => Typed::Lease,
    WaitState => Typed::Wait,
    IntakeOutcome => Typed::Taken,
    IntakeHealth => Typed::Health,
    Vec<EventId> => Typed::Pending,
    Option<TaskId> => Typed::Bound,
    SettleOutcome => Typed::Settled,
    Record => |record| Typed::Served(Box::new(record)),
    () => |()| Typed::Done,
    OperationId => Typed::Intent,
    OperationState => Typed::Sent,
    Work => Typed::Work,
    WakeContext => |context| Typed::Context(Box::new(context)),
    CorrelationId => Typed::Asked,
    Vec<JobReport> => Typed::Jobs,
    JobOutput => Typed::Log,
    TraceId => Typed::Begun,
    ModelOutcome => Typed::Turn,
}

/// One verb's answer in `every_verb`, with the commits its call made through the rig kernel's handle.
struct Answer {
    verb: &'static str,
    answer: Result<Typed, KernelError>,
    commits: u64,
    quiet: bool,
}

const READ_ONLY: [&str; 6] = [
    "intake_health",
    "pending_events",
    "next_work",
    "wake_context",
    "jobs",
    "job_log",
];
const REFUSING: [(&str, KernelError); 2] =
    [("propose_change", OVERSIGHT), ("provider_call", BUDGET)];

struct Sweep<'w> {
    world: &'w World,
    answers: Vec<Answer>,
}

impl Sweep<'_> {
    fn run<T: Clone + Into<Typed>>(
        &mut self,
        verb: &'static str,
        call: impl FnOnce() -> Result<T, KernelError>,
    ) -> Result<T, KernelError> {
        let before = self.world.state();
        *locked(&self.world.verb) = Some(verb);
        let answer = call();
        *locked(&self.world.verb) = None;
        let after = self.world.state();
        let (commits, quiet) = (after.1 - before.1, after == before);
        let at_the_cap = !quiet && verb == "model_call" && answer.as_ref().err() == Some(&BUDGET);
        assert!(
            answer.is_ok() || quiet || at_the_cap,
            "{verb}: a refusal writes nothing, commits nothing and reaches no destination"
        );
        if at_the_cap {
            self.world.assert_alert_alone(&before, &after);
        }
        self.answers.push(Answer {
            verb,
            answer: answer.clone().map(Into::into),
            commits,
            quiet,
        });
        answer
    }
}

/// Runs every rig kernel verb under `task`, a `Pending` task in the rig's scope and home compartment, and
/// returns the answers in call order. `dispatch` runs before `run_tool` exposes the task, and every read stays
/// in the task's compartment, so a clean task's sends stay admitted. An arrival for the tool call's id and one
/// for the question's id settle the two waits those verbs open.
fn every_verb(world: &World, task: TaskId) -> Vec<Answer> {
    let (rig, kernel) = (&world.rig, world.kernel());
    let facts = world.facts(task);
    let held = facts == (true, true);
    let mut sweep = Sweep {
        world,
        answers: Vec::new(),
    };
    let token = rig.task(task).0.fencing_token.successor().unwrap();
    let expiry = world.observer().now().unwrap().as_millis() + LEASE_TERM_MS;
    let lease = sweep.run("claim", || kernel.claim(task));
    assert_eq!(
        lease,
        Ok(Lease::new(task, token, Timestamp::from_millis(expiry))),
        "claim answers the next token and the expiry of the store time"
    );
    let lease = lease.expect("the sweep's task is claimable");
    let renewed = sweep.run("renew", || kernel.renew(&lease));
    assert_eq!(
        renewed,
        Ok(lease.clone()),
        "renew answers the claim's token and the expiry of the unmoved store time"
    );
    let (spent, zero) = (rig.correlation(), Cost::from_billionths(0));
    let _ = sweep.run("reserve_spend", || {
        kernel.reserve_spend(&lease, spent, zero)
    });
    let _ = sweep.run("settle_spend", || {
        kernel.settle_spend(rig.scope, spent, zero)
    });
    let run = RunId::mint(rig.at(), u128::from(world.draw())).unwrap();
    let _ = sweep.run("begin_run", || kernel.begin_run(&lease, run, &[]));
    let model = ModelVersion::new("model-1").unwrap();
    let rules = InstructionVersion::new("rules-1").unwrap();
    let policy = ModelPolicy::new(model, rules, b"the host's rules".to_vec(), 8);
    let no_limit = Cost::from_billionths(u64::MAX);
    let sends = rig.ports.model_access().calls().len();
    let blobs = rig.blobs.stored().len();
    let outcome = sweep.run("model_call", || {
        kernel.model_call(&lease, run, &policy, b"a turn", no_limit)
    });
    assert_eq!(
        outcome,
        Err(BUDGET),
        "the cap of one billionth has no room for the turn's hold"
    );
    assert_eq!(
        rig.ports.model_access().calls().len(),
        sends,
        "a turn refused at the cap sends nothing"
    );
    assert_eq!(
        rig.blobs.stored()[blobs..],
        [(world.home(), b"tod alert v1: budget".to_vec())],
        "a turn refused at the cap puts its alert's text and no other blob"
    );
    let provider = ProviderPolicy::new(policy.model.clone(), policy.instructions.clone(), 64);
    let (stored, forwards) = (rig.blobs.stored(), rig.ports.model_access().forwards());
    let outcome = sweep.run("provider_call", || {
        kernel.provider_call(&lease, run, &provider, &[0xff; 100], no_limit)
    });
    assert_eq!(
        outcome,
        Err(BUDGET),
        "the cap of one billionth has no room for the call's hold"
    );
    assert_eq!(
        (
            rig.ports.model_access().calls().len(),
            rig.ports.model_access().forwards()
        ),
        (sends, forwards),
        "a provider call refused at the cap sends nothing"
    );
    assert_eq!(
        rig.blobs.stored(),
        stored,
        "the second denial of one scope version puts no blob"
    );
    let correlation = rig.correlation();
    let wait = wait_on(correlation, rig.at().as_millis() + 50_000);
    let registered = sweep.run("register_wait", || kernel.register_wait(&lease, wait));
    assert_eq!(
        registered,
        Ok(WaitState::Open),
        "the wait registers ahead of its completion"
    );
    let key = |tag: &str| DeliveryKey::new(&format!("{tag}-{}", world.draw())).unwrap();
    let kind = EventKind::new("build").unwrap();
    let Key::Subject(named) = world.subject_in(rig.scope, world.home()) else {
        unreachable!("a subject key")
    };
    let goal = Arrival::new(key("goal"), kind.clone(), vec![named], b"goal".to_vec());
    let completion = Arrival::new(key("done"), kind, vec![], b"done".to_vec());
    let completion = completion.with_correlation_id(correlation);
    rig.ports.intake().push(&rig.source, goal);
    rig.ports.intake().push(&rig.source, completion);
    let taken = sweep.run("intake", || kernel.intake(&rig.source, 8));
    let taken = taken.expect("intake stores both arrivals");
    let [goal, completion] = taken.stored[..] else {
        panic!("intake stores two events")
    };
    let cursor = rig.row(&Key::SourceCursor(rig.source.clone()));
    let Record::SourceCursor(cursor) = cursor.into_record() else {
        unreachable!("a cursor key")
    };
    assert_eq!(
        (taken.duplicates, taken.position),
        (0, cursor.position),
        "intake answers no duplicate and the stored position"
    );
    assert_eq!(
        [goal, completion].map(|id| rig.event(id).correlation_id),
        [None, Some(correlation)],
        "intake answers its events in arrival order"
    );
    let health = sweep.run("intake_health", || kernel.intake_health(&rig.source));
    assert_eq!(
        health,
        Ok(world.health()),
        "intake_health answers the stored cursor and its source's pending events"
    );
    let mut waiting = Vec::new();
    for record in world.records() {
        if let Record::Event(event) = record
            && event.delivery_id.source() == &rig.source
            && event.status == EventStatus::Pending
        {
            waiting.push(event.id);
        }
    }
    waiting.sort();
    for id in [goal, completion] {
        assert!(waiting.contains(&id), "{id:?} is pending behind the intake");
    }
    let pending = sweep.run("pending_events", || kernel.pending_events(&rig.source));
    assert_eq!(
        pending,
        Ok(waiting),
        "pending_events answers the id of each pending event of its source's stored rows, ascending"
    );
    let bound = sweep.run("bind", || kernel.bind(completion));
    assert_eq!(
        bound,
        Ok(Some(task)),
        "the completion binds to its wait's task"
    );
    assert_eq!(world.facts(task), facts, "the matching bind sets no fact");
    let settlement = Settlement::Completion(completion);
    let settled = sweep.run("settle_wait", || {
        kernel.settle_wait(correlation, settlement)
    });
    assert_eq!(settled, Ok(SettleOutcome::Settled));
    assert_eq!(
        world.facts(task),
        facts,
        "the completion's settlement sets no fact"
    );
    let made = sweep.run("bind", || kernel.bind(goal));
    let made = made
        .ok()
        .flatten()
        .expect("bind makes a task of the goal event");
    let (new, _) = rig.task(made);
    assert_eq!(
        (new.serves, new.state, new.scope, new.compartment),
        (
            Serves::Finding(named),
            TaskState::Pending,
            rig.scope,
            world.home()
        ),
        "bind answers the task it made of the goal event"
    );
    assert_eq!(
        world.facts(task),
        facts,
        "no verb ahead of the read sets a fact"
    );
    let served = sweep.run("read", || kernel.read(task, &Key::Event(goal)));
    assert_eq!(
        served,
        Ok(rig.row(&Key::Event(goal)).into_record()),
        "read answers the stored event"
    );
    let facts = (true, facts.1);
    assert_eq!(
        world.facts(task),
        facts,
        "the read of an event sets exposure alone"
    );
    let first = world.effect("first", &tracker());
    let id = OperationId::derive(world.home(), task, Serves::Goal, &first.kind, &tracker());
    let step = Step::new(vec![], vec![], vec![first], StepEnd::Continue);
    let stepped = sweep.run("commit_step", || kernel.commit_step(&lease, step));
    assert_eq!(stepped, Ok(()), "the step stores its intent");
    let sent = |clean: OperationState| if held { Err(PUBLISH) } else { Ok(clean) };
    let dispatched = sweep.run("dispatch", || kernel.dispatch(&lease, id));
    assert_eq!(
        dispatched,
        sent(OperationState::Confirmed),
        "a clean task's send is confirmed and a held task's deferred"
    );
    let mut unknown = Vec::new();
    for tag in ["second", "third", "fourth"] {
        let effect = world.effect(tag, &tracker());
        let want = OperationId::derive(world.home(), task, Serves::Goal, &effect.kind, &tracker());
        let id = sweep.run("request_effect", || kernel.request_effect(&lease, effect));
        assert_eq!(id, Ok(want), "the intent's id is derived from the fixture");
        if !held {
            rig.ports.destination().lose_next_response();
        }
        let lost = sweep.run("dispatch", || kernel.dispatch(&lease, want));
        assert_eq!(
            lost,
            sent(OperationState::Unknown),
            "{tag}: a clean task's lost response stores Unknown and a held task's send is deferred"
        );
        unknown.push(want);
    }
    let found = sweep.run("reconcile", || kernel.reconcile(unknown[0]));
    let stored = if held {
        OperationState::Intended
    } else {
        OperationState::Confirmed
    };
    assert_eq!(
        found,
        Ok(stored),
        "reconcile confirms a held write and answers an unsent intent as stored"
    );
    let held_writes = rig.ports.destination().writes(&tracker());
    let receipt = held_writes
        .iter()
        .find(|write| write.operation_id() == unknown[1]);
    assert_eq!(
        receipt.is_some(),
        !held,
        "only a clean task's send reaches the destination"
    );
    let receipt = receipt.map_or_else(|| Receipt::new("absent").unwrap(), |w| w.receipt().clone());
    let receipted = sweep.run("record_receipt", || {
        kernel.record_receipt(unknown[1], receipt)
    });
    let receipted_as = if held {
        Err(KernelError::IllegalTransition)
    } else {
        Ok(OperationState::Confirmed)
    };
    assert_eq!(
        receipted, receipted_as,
        "a receipt confirms a sent operation and is refused for an unsent intent"
    );
    let swept = sweep.run("reconcile_task", || kernel.reconcile_task(task));
    assert_eq!(swept, Ok(()));
    for id in &unknown {
        assert_eq!(
            rig.operation(*id).state,
            stored,
            "{id:?} after the recovery verbs"
        );
    }
    let before = world.state();
    let denial = kernel.publish_denial(task, &tracker());
    let hold = held.then_some(tod_core::verbs::Denial::Hold);
    assert_eq!(denial, Ok(hold), "publish_denial answers the hold alone");
    assert_eq!(world.state(), before, "publish_denial writes nothing");
    let limit = tod_core::ports::record_store::PageLimit::new(8).unwrap();
    let work = sweep.run("next_work", || kernel.next_work(limit));
    assert_eq!(
        work,
        Ok(world.work(limit.get())),
        "next_work answers the claimable tasks and due waits of the stored rows"
    );
    let context = sweep.run("wake_context", || kernel.wake_context(task));
    assert_eq!(
        context,
        Ok(world.context(task)),
        "wake_context answers the task's row, goal versions, operations, waits and pending events"
    );
    let change = ChangeRequest::new(Key::Scope(rig.scope), b"widen".to_vec());
    let proposed = sweep.run("propose_change", || kernel.propose_change(&lease, change));
    assert_eq!(proposed, Err(OVERSIGHT));
    let tool = ToolRequest::new([&[COMMAND_V1][..], b"tool input"].concat());
    let called = sweep.run("run_tool", || kernel.run_tool(&lease, tool));
    let called = called.expect("the tool call is admitted");
    let _ = sweep.run("jobs", || kernel.jobs(task));
    let _ = sweep.run("job_log", || kernel.job_log(&lease, called, 0, 64));
    let question = Question::new(Statement::new("which build?").unwrap());
    let asked = sweep.run("ask_person", || kernel.ask_person(&lease, question));
    let asked = asked.expect("the question is admitted");
    for (tag, id) in [("result", called), ("answer", asked)] {
        let kind = EventKind::new("build").unwrap();
        let answer = Arrival::new(key(tag), kind, vec![], tag.as_bytes().to_vec());
        rig.ports
            .intake()
            .push(&rig.source, answer.with_correlation_id(id));
        let taken = sweep.run("intake", || kernel.intake(&rig.source, 8));
        let [event] = taken.expect("intake stores the arrival").stored[..] else {
            panic!("intake stores one event")
        };
        let _ = sweep.run("bind", || kernel.bind(event));
        let settlement = Settlement::Completion(event);
        let settled = sweep.run("settle_wait", || kernel.settle_wait(id, settlement));
        assert_eq!(
            settled,
            Ok(SettleOutcome::Settled),
            "the {tag} settles its wait"
        );
        assert_eq!(rig.wait(id).state, WaitState::Completed, "the {tag}'s wait");
    }
    let made_facts = world.facts(made);
    let cancelled = sweep.run("cancel_task", || kernel.cancel_task(made));
    assert_eq!(cancelled, Ok(()));
    assert_eq!(
        rig.task(made).0.state,
        TaskState::Cancelled,
        "the cancel landed"
    );
    assert_eq!(
        world.facts(made),
        made_facts,
        "the cancel keeps both facts of the task it cancels"
    );
    assert_eq!(
        world.facts(task),
        facts,
        "no verb behind the read sets a fact"
    );
    sweep.answers
}

fn all_but(
    rows: Vec<tod_core::ports::record_store::Versioned>,
    key: &Key,
) -> Vec<tod_core::ports::record_store::Versioned> {
    rows.into_iter()
        .filter(|row| row.record().key() != *key)
        .collect()
}

/// The kinds every verb may put.
const PUT_KINDS: [RecordKind; 5] = [
    RecordKind::Task,
    RecordKind::Event,
    RecordKind::Wait,
    RecordKind::Operation,
    RecordKind::SourceCursor,
];

/// The kind a verb may put beside `PUT_KINDS`, one row of it in a commit, except the `TraceEntry` rows of `bind`
/// and of `OUTCOME_VERBS`: a commit of `bind` holds exactly one `TraceEntry` where it puts a `Task` and none where
/// it puts none, and a commit of an outcome verb holds at most two, and an `Operation` where it holds any.
/// `settle_wait` puts its `TraceEntry` for a timeout, and `cancel_task` one for each task that it cancels.
const VERB_PUTS: [(&str, RecordKind); 18] = [
    ("reserve_spend", RecordKind::Spend),
    ("settle_spend", RecordKind::Spend),
    ("begin_run", RecordKind::TraceEntry),
    ("model_call", RecordKind::Spend),
    ("model_call", RecordKind::TraceEntry),
    ("model_call", RecordKind::Note),
    ("provider_call", RecordKind::Spend),
    ("provider_call", RecordKind::TraceEntry),
    ("provider_call", RecordKind::Note),
    ("run_tool", RecordKind::Note),
    ("ask_person", RecordKind::Note),
    ("bind", RecordKind::TraceEntry),
    ("dispatch", RecordKind::TraceEntry),
    ("reconcile", RecordKind::TraceEntry),
    ("reconcile_task", RecordKind::TraceEntry),
    ("record_receipt", RecordKind::TraceEntry),
    ("settle_wait", RecordKind::TraceEntry),
    ("cancel_task", RecordKind::TraceEntry),
];

/// The verbs that store an operation's outcome through the ledger's one outcome commit.
const OUTCOME_VERBS: [&str; 4] = ["dispatch", "reconcile", "reconcile_task", "record_receipt"];

/// One applied commit of the rig kernel's handle: the verb of the sweep's call that made it, `None` outside a
/// sweep's call, and the kind of each row it put.
type Commit = (Option<&'static str>, Vec<RecordKind>);

fn put_count(commits: &[Commit]) -> usize {
    commits.iter().map(|(_, kinds)| kinds.len()).sum()
}

fn puts_of(commits: &[Commit], verb: &str) -> Vec<Vec<RecordKind>> {
    let made = commits.iter().filter(|(by, _)| *by == Some(verb));
    made.map(|(_, kinds)| kinds.clone()).collect()
}

/// Each commit puts kinds of `PUT_KINDS`, and the commit of a verb that `VERB_PUTS` names may also put rows of
/// that verb's kind: one row, or for `TraceEntry` under `bind` and `OUTCOME_VERBS` the bounds `VERB_PUTS` states.
fn assert_put_kinds(commits: &[Commit], what: &str) {
    for (verb, kinds) in commits {
        let named = |(name, _): &&(&str, RecordKind)| Some(*name) == *verb;
        let own: Vec<RecordKind> = VERB_PUTS
            .iter()
            .filter(named)
            .map(|(_, kind)| *kind)
            .collect();
        let verb = verb.unwrap_or("a call outside the sweep");
        for kind in kinds {
            let allowed = PUT_KINDS.contains(kind) || own.contains(kind);
            assert!(allowed, "{what}: {verb} puts a {kind:?}");
        }
        for kind in own {
            let rows = kinds.iter().filter(|put| **put == kind).count();
            match kind {
                RecordKind::TraceEntry if verb == "bind" => {
                    let task = kinds.contains(&RecordKind::Task);
                    assert_eq!(
                        rows,
                        usize::from(task),
                        "{what}: bind puts {rows} TraceEntry rows beside {kinds:?}"
                    );
                }
                RecordKind::TraceEntry if OUTCOME_VERBS.contains(&verb) => {
                    let operation = kinds.contains(&RecordKind::Operation);
                    assert!(
                        rows <= 2 && (rows == 0 || operation),
                        "{what}: {verb} puts {rows} TraceEntry rows beside {kinds:?}"
                    );
                }
                _ => assert!(
                    rows <= 1,
                    "{what}: {verb} puts {rows} {kind:?} rows in one commit"
                ),
            }
        }
    }
}

/// The held sweep uses `run_puts` as an upper bound on the puts of `kind` across all commits of one call to
/// `verb`.
fn run_puts(verb: &str, kind: RecordKind) -> usize {
    match (verb, kind) {
        ("reserve_spend" | "settle_spend", RecordKind::Spend) => 1,
        ("model_call", RecordKind::Spend) => 2,
        ("begin_run" | "bind" | "cancel_task", RecordKind::TraceEntry) => 1,
        ("model_call", RecordKind::TraceEntry) => 3,
        ("provider_call", RecordKind::Spend | RecordKind::TraceEntry) => 2,
        _ => 0,
    }
}

fn compartment_of(record: &Record) -> CompartmentId {
    match record {
        Record::Scope(record) => record.compartment,
        Record::Event(record) => record.compartment,
        Record::Task(record) => record.compartment,
        Record::Wait(record) => record.compartment,
        Record::Operation(record) => record.compartment,
        Record::TraceEntry(record) => record.compartment,
        Record::Subject(record) => record.compartment,
        Record::Link(record) => record.compartment,
        Record::Claim(record) => record.compartment,
        Record::SourceCursor(record) => record.compartment,
        Record::Note(record) => record.compartment,
        Record::Spend(record) => record.compartment,
        Record::Connection(record) => record.compartment,
    }
}

fn read_in_hook(
    peer: Kernel,
    task: TaskId,
    key: Key,
    fired: &Arc<AtomicBool>,
) -> impl FnOnce() + Send + use<> {
    let fired = fired.clone();
    move || {
        assert!(peer.read(task, &key).is_ok(), "the peer's read is served");
        fired.store(true, Ordering::SeqCst);
    }
}

fn touch(
    store: InMemoryRecordStore,
    task: TaskId,
    fired: &Arc<AtomicBool>,
) -> impl FnOnce() + Send + use<> {
    let fired = fired.clone();
    move || {
        let row = store.get(&Key::Task(task)).unwrap().expect("a stored task");
        let expect = Expect::Version(row.version());
        let put = Transaction::new().put(row.into_record(), expect);
        assert_eq!(store.commit(put), Ok(()));
        fired.store(true, Ordering::SeqCst);
    }
}

mod acceptance {
    mod p6 {
        use super::super::*;

        #[test]
        fn intake_facts_stand_on_the_task_record() {
            let world = World::new("intake_facts_stand_on_the_task_record");
            let rig = &world.rig;
            let private = world.subject_in(world.far, world.far());
            let event = rig.take_in(arrival(&format!("goal-{}", world.draw())));
            let made = world
                .kernel()
                .bind(event)
                .unwrap()
                .expect("a task of the goal event");
            assert_eq!(
                world.facts(made),
                (true, false),
                "bind stores exposed before any read"
            );
            let before = world.state();
            assert_eq!(world.kernel().bind(event), Ok(Some(made)));
            assert_eq!(
                world.state(),
                before,
                "a bind that returns a stored task moves nothing and asks no destination"
            );

            let held = world.task_in(rig.scope, world.home(), (true, true));
            let lowered = Arc::new(AtomicBool::new(false));
            let (kinds, dropped) = (
                Arc::new(Mutex::new(Vec::new())),
                Arc::new(Mutex::new(Vec::new())),
            );
            let (flag, watched) = (lowered.clone(), held);
            let (put_kinds, drops) = (kinds.clone(), dropped.clone());
            let mut raised = vec![(held, (true, true))];
            let read = world.commit_reader();
            let scopes = world.scopes();
            world.store.record_commits(move |transaction| {
                put_kinds.lock().unwrap().push(read(transaction));
                for put in transaction.puts() {
                    let Record::Task(task) = put.record() else {
                        continue;
                    };
                    if task.id == watched && !(task.exposed && task.read_private) {
                        flag.store(true, Ordering::SeqCst);
                    }
                    let facts = (task.exposed, task.read_private);
                    match raised.iter_mut().find(|(id, _)| *id == task.id) {
                        Some((_, prior)) => {
                            if (prior.0 && !facts.0) || (prior.1 && !facts.1) {
                                drops.lock().unwrap().push(task.id);
                            }
                            *prior = (prior.0 || facts.0, prior.1 || facts.1);
                        }
                        None => raised.push((task.id, facts)),
                    }
                }
            });
            let answers = every_verb(&world, held);
            assert!(
                !lowered.load(Ordering::SeqCst),
                "no put of the held task lowers a fact"
            );
            assert_eq!(
                dropped.lock().unwrap().clone(),
                Vec::<TaskId>::new(),
                "no put of the held sweep lowers a fact an earlier put of its task set"
            );
            let swept = kinds.lock().unwrap().clone();
            assert!(put_count(&swept) > 0, "the held sweep puts rows");
            assert_put_kinds(&swept, "the held sweep");
            let commits: u64 = answers.iter().map(|answer| answer.commits).sum();
            assert_eq!(
                commits as usize,
                swept.len(),
                "each commit of the held sweep stands in a verb's answer"
            );
            let mut applied = swept.iter();
            for answer in &answers {
                let verb = answer.verb;
                let own = applied.by_ref().take(answer.commits as usize);
                let own: Vec<&RecordKind> = own.flat_map(|(_, kinds)| kinds).collect();
                for kind in [RecordKind::Spend, RecordKind::TraceEntry] {
                    let rows = own.iter().filter(|put| ***put == kind).count();
                    let most = run_puts(verb, kind);
                    assert!(
                        rows <= most,
                        "{verb} of the held sweep puts {rows} rows of {kind:?}, and the verb puts {most}"
                    );
                }
            }
            assert_eq!(
                puts_of(&swept, "begin_run"),
                [[RecordKind::TraceEntry]],
                "the held task's run starts with one commit of its checkpoint"
            );
            assert_eq!(
                puts_of(&swept, "model_call"),
                [[RecordKind::Note]],
                "the held task's turn commits its refusal's alert note alone"
            );
            let dispatches = answers.iter().filter(|answer| answer.verb == "dispatch");
            assert_eq!(dispatches.count(), 4, "the sweep dispatches four times");
            for answer in &answers {
                match answer.verb {
                    "dispatch" => {
                        assert_eq!(answer.answer, Err(PUBLISH), "a held send is deferred");
                        assert_eq!(answer.commits, 0, "a held send commits nothing");
                        assert!(
                            answer.quiet,
                            "a held send writes nothing and reaches no destination"
                        );
                    }
                    "claim" | "renew" | "register_wait" | "commit_step" | "request_effect"
                    | "run_tool" | "ask_person" | "reserve_spend" | "settle_spend"
                    | "begin_run" => {
                        assert!(answer.answer.is_ok(), "{} succeeds when held", answer.verb);
                        assert!(answer.commits >= 1, "{} commits when held", answer.verb);
                    }
                    "model_call" => {
                        assert_eq!(
                            answer.answer,
                            Err(BUDGET),
                            "a held task's turn is refused at the cap"
                        );
                        assert_eq!(answer.commits, 1, "the refusal commits its alert's note");
                    }
                    _ => {}
                }
            }
            assert_eq!(
                world.facts(held),
                (true, true),
                "every verb keeps both facts"
            );
            world.observer().advance(LEASE_TERM_MS * 2);
            let taker = rig.other_worker();
            let taken = taker.claim(held).expect("a takeover past the lease");
            assert_eq!(rig.task(held).0.fencing_token, taken.token);
            assert_eq!(
                world.facts(held),
                (true, true),
                "a takeover keeps both facts"
            );
            let deadline = world.observer().now().unwrap().as_millis() + 100;
            let waits = vec![wait_on(rig.correlation(), deadline)];
            let park = Step::new(vec![], waits, vec![], StepEnd::Park);
            assert_eq!(world.kernel().commit_step(&taken, park), Ok(()));
            let parked = rig.task(held).0;
            assert_eq!(
                (parked.state, parked.woken),
                (TaskState::Pending, false),
                "the park answers the bit that the sweep's settlements set"
            );
            let again = taker
                .claim(held)
                .expect("the taker claims its woken task again");
            let park = Step::new(vec![], vec![], vec![], StepEnd::Park);
            assert_eq!(world.kernel().commit_step(&again, park), Ok(()));
            let parked = rig.task(held).0;
            assert_eq!(
                (parked.state, parked.woken),
                (TaskState::Waiting, false),
                "the second park meets a clear bit"
            );
            world.observer().advance(200);
            let woken = world
                .kernel()
                .next_work(tod_core::ports::record_store::PageLimit::new(8).unwrap());
            let [due] = &woken.expect("the park's wait is due").due[..] else {
                panic!("one due wait")
            };
            *locked(&world.verb) = Some("settle_wait");
            let settled = world
                .kernel()
                .settle_wait(due.correlation_id, Settlement::Timeout);
            *locked(&world.verb) = None;
            assert_eq!(settled, Ok(SettleOutcome::Settled));
            assert_eq!(rig.task(held).0.state, TaskState::Pending);
            assert_eq!(
                world.facts(held),
                (true, true),
                "a park and a wake keep both facts"
            );
            *locked(&world.verb) = Some("cancel_task");
            assert_eq!(world.kernel().cancel_task(held), Ok(()));
            *locked(&world.verb) = None;
            assert_eq!(world.facts(held), (true, true), "a cancel keeps both facts");
            let parked = kinds.lock().unwrap().clone();
            let entry = RecordKind::TraceEntry;
            assert_eq!(
                puts_of(&parked, "settle_wait").last(),
                Some(&vec![entry, RecordKind::Wait, RecordKind::Task]),
                "the timeout puts its entry beside the wait and the woken task"
            );
            let of_cancels = puts_of(&parked, "cancel_task");
            assert_eq!(
                of_cancels[puts_of(&swept, "cancel_task").len()..],
                [vec![RecordKind::Task, entry]],
                "the cancel of the held task is one commit of its row and its entry"
            );
            assert!(
                put_count(&parked) > put_count(&swept),
                "the held task's park, wake and cancel put rows"
            );
            assert_put_kinds(&parked, "the held task's sweep, park, wake and cancel");
            assert_eq!(
                world.scopes(),
                scopes,
                "no handle puts a scope row from the record's arming to its last read"
            );

            let seen = world.event_in(&rig.source, EventStatus::Pending, None);
            for (key, facts) in [(&private, (false, true)), (&seen, (true, false))] {
                let claimed = world.clean_task();
                let fired = Arc::new(AtomicBool::new(false));
                let peer = rig.other_worker();
                world
                    .store
                    .before_commit(read_in_hook(peer, claimed, key.clone(), &fired));
                let lease = world
                    .kernel()
                    .claim(claimed)
                    .expect("the claim commits on its next attempt");
                assert!(
                    fired.load(Ordering::SeqCst),
                    "the fact commit landed inside the claim"
                );
                let (task, _) = rig.task(claimed);
                assert_eq!(
                    (task.state, task.fencing_token),
                    (TaskState::Running, lease.token)
                );
                assert_eq!(world.facts(claimed), facts, "the claim keeps the fact");
            }

            let kernel = world.kernel();
            let raced = |verb: &str, task: TaskId, key: &Key, call: &dyn Fn()| {
                let fired = Arc::new(AtomicBool::new(false));
                let read = read_in_hook(rig.other_worker(), task, key.clone(), &fired);
                world.store.before_commit(read);
                call();
                assert!(
                    fired.load(Ordering::SeqCst),
                    "{verb}: the fact commit landed inside the call"
                );
            };
            let race_writers = |key: &Key| {
                let retried = |verb: &str, task: TaskId, attempts: usize| {
                    assert_eq!(
                        world.store.commit_attempts()[attempts..],
                        [Err(CommitError::Conflict(Key::Task(task))), Ok(())],
                        "{verb}: the caller's first commit conflicts and its retry commits"
                    );
                };
                let renewed = kernel.claim(world.clean_task()).unwrap();
                let later = Timestamp::from_millis(renewed.expires_at.as_millis() + 1);
                let fired = Arc::new(AtomicBool::new(false));
                let read = read_in_hook(rig.other_worker(), renewed.task, key.clone(), &fired);
                let clock = rig.worker_store();
                world.store.before_commit(move || {
                    read();
                    clock.advance(1);
                });
                let attempts = world.store.commit_attempts().len();
                assert_eq!(
                    kernel.renew(&renewed),
                    Ok(Lease::new(renewed.task, renewed.token, later)),
                    "renew's retry returns the expiry of the store time behind the peer's read"
                );
                assert!(
                    fired.load(Ordering::SeqCst),
                    "renew: the fact commit landed inside the call"
                );
                retried("renew", renewed.task, attempts);
                let (row, _) = rig.task(renewed.task);
                assert_eq!(
                    (row.lease_expires_at, row.fencing_token),
                    (Some(later), renewed.token),
                    "renew's retry stores the later expiry under the claim's token"
                );
                let intending = kernel.claim(world.clean_task()).unwrap();
                let effect = world.effect("raced", &tracker());
                let attempts = world.store.commit_attempts().len();
                raced("request_effect", intending.task, key, &|| {
                    world.intend(&intending, world.home(), effect.clone());
                });
                retried("request_effect", intending.task, attempts);
                let (kind, to) = (&effect.kind, &effect.destination);
                let id = OperationId::derive(world.home(), intending.task, Serves::Goal, kind, to);
                let intended = rig.operation(id);
                assert_eq!(
                    (intended.state, intended.task, intended.payload_hash),
                    (
                        OperationState::Intended,
                        intending.task,
                        ContentHash::of(&effect.payload)
                    ),
                    "request_effect's retry stores the intent under its derived id"
                );
                let parking = kernel.claim(world.clean_task()).unwrap();
                let correlation = rig.correlation();
                raced("commit_step", parking.task, key, &|| {
                    let deadline = world.observer().now().unwrap().as_millis() + 100;
                    let waits = vec![wait_on(correlation, deadline)];
                    let park = Step::new(vec![], waits, vec![], StepEnd::Park);
                    assert_eq!(kernel.commit_step(&parking, park), Ok(()));
                });
                let cancelled = world.clean_task();
                raced("cancel_task", cancelled, key, &|| {
                    assert_eq!(kernel.cancel_task(cancelled), Ok(()));
                });
                let finishing = kernel.claim(world.clean_task()).unwrap();
                let attempts = world.store.commit_attempts().len();
                raced("a finish", finishing.task, key, &|| {
                    let finish = Step::new(vec![], vec![], vec![], StepEnd::Finish);
                    assert_eq!(kernel.commit_step(&finishing, finish), Ok(()));
                });
                retried("a finish", finishing.task, attempts);
                let waking = kernel.claim(world.clean_task()).unwrap();
                let wake = rig.correlation();
                let deadline = world.observer().now().unwrap().as_millis() + 50_000;
                let park = Step::new(vec![], vec![wait_on(wake, deadline)], vec![], StepEnd::Park);
                assert_eq!(kernel.commit_step(&waking, park), Ok(()));
                let done = arrival(&format!("wake-{}", world.draw())).with_correlation_id(wake);
                let done = rig.take_in(done);
                let attempts = world.store.commit_attempts().len();
                raced("a completion's wake", waking.task, key, &|| {
                    let settled = kernel.settle_wait(wake, Settlement::Completion(done));
                    assert_eq!(settled, Ok(SettleOutcome::Settled));
                });
                retried("a completion's wake", waking.task, attempts);
                let rows = [
                    ("renew", renewed.task, TaskState::Running),
                    ("request_effect", intending.task, TaskState::Running),
                    ("commit_step", parking.task, TaskState::Waiting),
                    ("cancel_task", cancelled, TaskState::Cancelled),
                    ("a finish", finishing.task, TaskState::Done),
                    ("a completion's wake", waking.task, TaskState::Pending),
                ];
                (rows, parking.task, correlation)
            };
            let (private_rows, parking, correlation) = race_writers(&private);
            let (exposed_rows, exposing, exposed_wait) = race_writers(&seen);
            for (rows, facts) in [(private_rows, (false, true)), (exposed_rows, (true, false))] {
                for (verb, task, state) in rows {
                    assert_eq!(rig.task(task).0.state, state, "{verb} landed");
                    assert_eq!(
                        world.facts(task),
                        facts,
                        "{verb} keeps the fact committed under it"
                    );
                }
            }
            let taken_in = world.event_in(&rig.source, EventStatus::Pending, None);
            world.observer().advance(200);
            raced("settle_wait", parking, &taken_in, &|| {
                let settled = kernel.settle_wait(correlation, Settlement::Timeout);
                assert_eq!(settled, Ok(SettleOutcome::Settled));
            });
            assert_eq!(rig.task(parking).0.state, TaskState::Pending);
            assert_eq!(
                world.facts(parking),
                (true, true),
                "the waking settle keeps both facts"
            );
            raced("settle_wait", exposing, &private, &|| {
                let settled = kernel.settle_wait(exposed_wait, Settlement::Timeout);
                assert_eq!(settled, Ok(SettleOutcome::Settled));
            });
            assert_eq!(rig.task(exposing).0.state, TaskState::Pending);
            assert_eq!(
                world.facts(exposing),
                (true, true),
                "the waking settle keeps the private fact committed under it"
            );

            let reading = world.clean_task();
            let fired = Arc::new(AtomicBool::new(false));
            let exposing_read = read_in_hook(rig.other_worker(), reading, seen.clone(), &fired);
            world.store.before_commit(exposing_read);
            let (want, attempts) = (
                rig.row(&private).into_record(),
                world.store.commit_attempts().len(),
            );
            assert_eq!(kernel.read(reading, &private), Ok(want));
            assert!(
                fired.load(Ordering::SeqCst),
                "the peer's exposing commit landed inside the read"
            );
            assert_eq!(
                world.store.commit_attempts()[attempts..],
                [Err(CommitError::Conflict(Key::Task(reading))), Ok(())],
                "the read's first fact commit conflicts and its retry commits"
            );
            assert_eq!(
                world.facts(reading),
                (true, true),
                "the read's retry keeps the peer's fact beside its own"
            );
            let exposed = world.clean_task();
            let fired = Arc::new(AtomicBool::new(false));
            let private_read = read_in_hook(rig.other_worker(), exposed, private.clone(), &fired);
            world.store.before_commit(private_read);
            let (want, attempts) = (
                rig.row(&seen).into_record(),
                world.store.commit_attempts().len(),
            );
            assert_eq!(kernel.read(exposed, &seen), Ok(want));
            assert!(
                fired.load(Ordering::SeqCst),
                "the peer's private commit landed inside the exposing read"
            );
            assert_eq!(
                world.store.commit_attempts()[attempts..],
                [Err(CommitError::Conflict(Key::Task(exposed))), Ok(())],
                "the exposing read's first fact commit conflicts and its retry commits"
            );
            assert_eq!(
                world.facts(exposed),
                (true, true),
                "the exposing read's retry keeps the peer's private fact beside its own"
            );

            let reader = world.clean_task();
            let (ports, stopped) = rig.worker_ports();
            stopped.records().kill_after(0);
            let dead = Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap());
            let (observer, destination) = (world.observer(), &rig.destination);
            let unavailable = KernelError::Unavailable;
            let call = || dead.read(reader, &private);
            assert_refused(observer, stopped.records(), destination, unavailable, call);
            assert!(
                stopped.records().killed(),
                "the stop refused the fact commit"
            );
            let want = rig.row(&private).into_record();
            assert_eq!(rig.other_worker().read(reader, &private), Ok(want.clone()));
            assert_eq!(
                world.facts(reader),
                (false, true),
                "a live read stores the fact it served"
            );
            let before = world.state();
            assert_eq!(world.kernel().read(reader, &private), Ok(want));
            assert_eq!(
                world.state(),
                before,
                "a fact the row holds is committed once"
            );

            let home = world.clean_task();
            let subject = world.subject_in(rig.scope, world.home());
            let own = world.kernel().claim(home).unwrap();
            let wait = rig.correlation();
            let deadline = rig.at().as_millis() + 50_000;
            assert_eq!(
                world.kernel().register_wait(&own, wait_on(wait, deadline)),
                Ok(WaitState::Open)
            );
            let effect = world.effect("receipted", &tracker());
            let operation = world.intend(&own, world.home(), effect);
            assert_eq!(
                world.kernel().dispatch(&own, operation),
                Ok(OperationState::Confirmed)
            );
            assert!(
                rig.operation(operation).receipt.is_some(),
                "the operation holds a receipt"
            );
            let link = LinkId::mint(rig.at(), rig.draw()).unwrap();
            let (Key::Subject(from), Key::Subject(to)) =
                (world.subject_in(rig.scope, world.home()), subject.clone())
            else {
                unreachable!("subject keys")
            };
            let kind = LinkKind::new("cites").unwrap();
            let (scope, at) = (rig.scope, rig.at());
            let linked = tod_core::records::Link::new(
                link,
                from,
                to,
                kind,
                Origin::Owner,
                scope,
                world.home(),
                at,
            );
            rig.put(Record::Link(linked));
            let home_note = world.note_in(rig.scope, world.home(), vec![subject.clone()]);
            let Record::Note(mut home_row) = rig.row(&home_note).into_record() else {
                unreachable!("a note key")
            };
            let closed = CompartmentId::of(world.scope_id());
            let (Key::Subject(far), Key::Subject(fenced)) = (
                world.subject_in(rig.scope, world.far()),
                world.subject_in(rig.scope, closed),
            ) else {
                unreachable!("subject keys")
            };
            let absent = SubjectId::mint(rig.at(), rig.draw()).unwrap();
            let outside_closure = vec![far, fenced, absent];
            home_row.subjects = outside_closure;
            rig.put(Record::Note(home_row));
            let mut rows = vec![
                subject,
                Key::Scope(rig.scope),
                home_note,
                world.claim_in(rig.scope, world.home(), false, ClaimState::Claimed),
                Key::Task(home),
                Key::Wait(wait),
                Key::Operation(operation),
                world.trace_of(home),
                Key::Link(link),
                Key::SourceCursor(rig.source.clone()),
                {
                    rig.put(Record::Spend(Spend::new(rig.scope, world.home(), at)));
                    Key::Spend(rig.scope)
                },
                rig.connection(),
            ];
            for state in [
                ConnectionState::Proposed,
                ConnectionState::Admitted,
                ConnectionState::Suspended,
                ConnectionState::Revoked,
            ] {
                let key = rig.connection();
                let Record::Connection(mut connection) = rig.row(&key).into_record() else {
                    unreachable!("a connection key holds a connection")
                };
                connection.state = state;
                connection.definition = Some(ContentHash::of(b"a definition"));
                connection.credentials = vec![CredentialRef::new("a-credential").unwrap()];
                rig.put(Record::Connection(connection));
                rows.push(key);
            }
            for key in &rows {
                let stored = rig.row(key).into_record();
                assert_eq!(
                    compartment_of(&stored),
                    world.home(),
                    "{key:?} is a home row"
                );
            }
            world.stream.borrow_mut().shuffle(&mut rows);
            let before = world.state();
            for key in &rows {
                let stored = rig.row(key).into_record();
                let served = world.kernel().read(home, key);
                assert_eq!(served, Ok(stored), "{key:?} is served as stored");
            }
            assert_eq!(
                world.state(),
                before,
                "reads of the home compartment commit nothing"
            );

            let cited = world.note_in(rig.scope, world.home(), vec![Key::Event(event)]);
            let Record::Note(mut event_note) = rig.row(&cited).into_record() else {
                unreachable!("a note key")
            };
            event_note.subjects.push(far);
            rig.put(Record::Note(event_note));
            let second = world.event_in(&rig.source, EventStatus::Pending, None);
            let plain = world.subject_in(rig.scope, world.home());
            let beside_goal = second.clone();
            let mut untrusted = vec![
                cited,
                world.note_in(rig.scope, world.home(), vec![Key::Event(event), plain]),
                world.note_in(rig.scope, world.home(), vec![Key::Event(event), second]),
            ];
            let mirror = SourceId::new("mirror").unwrap();
            for source in [rig.source.clone(), mirror] {
                for status in [EventStatus::Pending, EventStatus::Handled] {
                    for bound in [None, Some(made)] {
                        untrusted.push(world.event_in(&source, status, bound));
                    }
                }
            }
            let mut reread = untrusted.clone();
            world.stream.borrow_mut().shuffle(&mut untrusted);
            for key in untrusted {
                let task = world.clean_task();
                let before = snapshot(world.observer());
                assert_eq!(
                    world.kernel().read(task, &key),
                    Ok(rig.row(&key).into_record())
                );
                assert_eq!(
                    world.facts(task),
                    (true, false),
                    "{key:?} exposes its reader"
                );
                let moved = Key::Task(task);
                let after = snapshot(world.observer());
                assert_eq!(
                    all_but(after, &moved),
                    all_but(before, &moved),
                    "the read puts its task row alone"
                );
            }
            let mut events = reread.iter().filter(|key| matches!(key, Key::Event(_)));
            let last = events.next_back().expect("the matrix's events");
            for key in events.chain([&beside_goal]) {
                let Record::Event(mut event_row) = rig.row(key).into_record() else {
                    unreachable!("an event key")
                };
                event_row.subjects.push(far);
                rig.put(Record::Event(event_row));
            }
            let Record::Event(mut event_row) = rig.row(last).into_record() else {
                unreachable!("an event key")
            };
            event_row.subjects.extend([fenced, absent]);
            rig.put(Record::Event(event_row));
            world.stream.borrow_mut().shuffle(&mut reread);
            for key in reread {
                let task = world.clean_task();
                let before = snapshot(world.observer());
                assert_eq!(
                    world.kernel().read(task, &key),
                    Ok(rig.row(&key).into_record()),
                    "{key:?} is served as stored once the events hold subjects"
                );
                assert_eq!(
                    world.facts(task),
                    (true, false),
                    "{key:?} exposes its reader once the events hold subjects"
                );
                let moved = Key::Task(task);
                let after = snapshot(world.observer());
                assert_eq!(
                    all_but(after, &moved),
                    all_but(before, &moved),
                    "the read once the events hold subjects puts its task row alone"
                );
            }

            let commits = Arc::new(Mutex::new(Vec::new()));
            let kept = commits.clone();
            world.store.record_commits(move |transaction| {
                let kinds = transaction.puts().iter().map(|put| put.record().kind());
                let guards = transaction.guards().to_vec();
                kept.lock()
                    .unwrap()
                    .push((kinds.collect::<Vec<_>>(), guards));
            });
            let held_chain = |chain: &[ScopeId]| -> Vec<Guard> {
                let held = chain.iter().rev().map(|&id| {
                    let key = Key::Scope(id);
                    let version = rig.row(&key).version();
                    Guard::Check(key, Expect::Version(version))
                });
                held.collect()
            };
            let contended = world.clean_task();
            let fired = Arc::new(AtomicBool::new(false));
            world
                .store
                .before_commit(touch(rig.worker_store(), contended, &fired));
            let attempts = world.store.commit_attempts().len();
            let served = world.kernel().read(contended, &private);
            assert_eq!(
                served,
                Ok(rig.row(&private).into_record()),
                "served after a conflict"
            );
            assert!(
                fired.load(Ordering::SeqCst),
                "the conflicting commit landed"
            );
            let tried = world.store.commit_attempts();
            let conflict = matches!(tried[attempts..], [Err(CommitError::Conflict(_)), Ok(())]);
            assert!(conflict, "one conflict, then the fact commit: {tried:?}");
            assert_eq!(world.facts(contended), (false, true));
            let fact_commit = commits.lock().unwrap().clone();
            let one_put = (vec![RecordKind::Task], held_chain(&[rig.scope]));
            assert_eq!(
                fact_commit,
                [one_put],
                "one put of the task row beside a check of the chain's one scope"
            );

            let starved = world.clean_task();
            let ran = world.store.ran().before_commit;
            let attempt_bound = 8;
            let behind = Arc::new(Mutex::new(None));
            for _ in 0..attempt_bound {
                let fired = Arc::new(AtomicBool::new(false));
                let touched = touch(rig.worker_store(), starved, &fired);
                let (kept, peer_view) = (behind.clone(), rig.worker_store());
                world.store.before_commit(move || {
                    touched();
                    *kept.lock().unwrap() = Some(snapshot(&peer_view));
                });
            }
            let (applied, log) = (world.caller().commits(), rig.destination.log());
            let refused = world.kernel().read(starved, &private);
            assert_eq!(
                refused,
                Err(KernelError::Contended),
                "a conflict on every attempt"
            );
            assert_eq!(world.store.ran().before_commit - ran, attempt_bound);
            let behind = behind.lock().unwrap().take();
            let behind = behind.expect("the last conflicting commit took its snapshot");
            assert_eq!(
                snapshot(world.observer()),
                behind,
                "a contended read writes nothing behind the conflicting commits"
            );
            assert_eq!(
                world.caller().commits(),
                applied,
                "a contended read commits nothing"
            );
            assert_eq!(
                rig.destination.log(),
                log,
                "a contended read reaches no destination"
            );
            assert_eq!(
                world.facts(starved),
                (false, false),
                "a contended read stores nothing"
            );

            commits.lock().unwrap().clear();
            let both = world.clean_task();
            let note = world.note_in(
                rig.scope,
                world.home(),
                vec![Key::Event(event), private.clone()],
            );
            assert_eq!(
                world.kernel().read(both, &note),
                Ok(rig.row(&note).into_record())
            );
            assert_eq!(world.facts(both), (true, true), "one read owes both facts");
            let both_commit = commits.lock().unwrap().clone();
            assert_eq!(
                both_commit,
                [(vec![RecordKind::Task], held_chain(&[rig.scope]))],
                "both facts go in one put"
            );

            let revoked = world.clean_task();
            let (handoff, row) = (Handoff::new(), rig.task(revoked).0);
            let narrowed = rig.scope_record(rig.scope, None, &[rig.scope]);
            let touch_row = peer_put(rig, Record::Task(row));
            let narrow = peer_put(rig, Record::Scope(narrowed));
            let (hand, observer) = (handoff.clone(), rig.worker_store());
            let ran = world.store.ran().before_commit;
            world.store.before_commit(move || {
                touch_row();
                narrow();
                hand.hand(&observer);
            });
            let (observer, caller) = (world.observer(), world.caller());
            let call = || world.kernel().read(revoked, &private);
            assert_refused_after_hook(observer, caller, &rig.destination, &handoff, READ, call);
            assert_eq!(
                world.store.ran().before_commit - ran,
                1,
                "the revoking commit landed"
            );
            assert_eq!(
                world.facts(revoked),
                (false, false),
                "a fresh pass judged the revoke"
            );
            world.put_scope(rig.scope, None, &[world.home(), world.far()], true);
            assert_eq!(
                world.kernel().read(revoked, &private),
                Ok(rig.row(&private).into_record()),
                "the restored grant serves the read"
            );
            assert_eq!(world.facts(revoked), (false, true));

            let scoped = world.clean_task();
            let narrowed = rig.scope_record(rig.scope, None, &[rig.scope]);
            let narrow = peer_put(rig, Record::Scope(narrowed));
            let (handoff, peer_view) = (Handoff::new(), rig.worker_store());
            let hand = handoff.clone();
            let (ran, attempts) = (
                world.store.ran().before_commit,
                world.store.commit_attempts().len(),
            );
            world.store.before_commit(move || {
                narrow();
                hand.hand(&peer_view);
            });
            let call = || world.kernel().read(scoped, &private);
            assert_refused_after_hook(observer, caller, &rig.destination, &handoff, READ, call);
            assert_eq!(
                world.store.ran().before_commit - ran,
                1,
                "the revoke of the scope row alone landed ahead of the fact commit"
            );
            assert_eq!(
                world.store.commit_attempts()[attempts..],
                [Err(CommitError::Conflict(Key::Scope(rig.scope)))],
                "the fact commit's check of the scope row refused it"
            );
            assert_eq!(
                world.facts(scoped),
                (false, false),
                "a fact commit whose scope row moved stores no fact"
            );
            world.put_scope(rig.scope, None, &[world.home(), world.far()], true);
            assert_eq!(
                world.kernel().read(scoped, &private),
                Ok(rig.row(&private).into_record()),
                "the restored grant serves the read"
            );
            assert_eq!(world.facts(scoped), (false, true));

            let holding = world.task_in(rig.scope, world.home(), (false, true));
            let narrowed = rig.scope_record(rig.scope, None, &[rig.scope]);
            let narrow = peer_put(rig, Record::Scope(narrowed));
            let (handoff, peer_view) = (Handoff::new(), rig.worker_store());
            let hand = handoff.clone();
            let actor = Key::Task(holding);
            // The empty hook defers the revoke to the second load of the actor's row, after the judgment.
            world.store.before_get(actor.clone(), || {});
            world.store.before_get(actor, move || {
                narrow();
                hand.hand(&peer_view);
            });
            let ran = world.store.ran().before_get;
            let call = || world.kernel().read(holding, &private);
            assert_refused_after_hook(observer, caller, &rig.destination, &handoff, READ, call);
            assert_eq!(
                world.store.ran().before_get - ran,
                2,
                "the revoke of the scope row alone landed behind the judgment"
            );
            assert_eq!(
                world.facts(holding),
                (false, true),
                "a read that sets no fact keeps the row as it stood"
            );
            world.put_scope(rig.scope, None, &[world.home(), world.far()], true);
            let before = world.state();
            assert_eq!(
                world.kernel().read(holding, &private),
                Ok(rig.row(&private).into_record()),
                "the restored grant serves the read"
            );
            assert_eq!(
                world.state(),
                before,
                "a read whose facts the row holds commits nothing"
            );

            let overlapped = world.clean_task();
            let narrowed = rig.scope_record(rig.scope, None, &[rig.scope]);
            let narrow = peer_put(rig, Record::Scope(narrowed));
            let (handoff, fired) = (Handoff::new(), Arc::new(AtomicBool::new(false)));
            let (hand, peer_view, flag) = (handoff.clone(), rig.worker_store(), fired.clone());
            world.store.after_get(private.clone(), move || {
                narrow();
                hand.hand(&peer_view);
                flag.store(true, Ordering::SeqCst);
            });
            let call = || world.kernel().read(overlapped, &private);
            assert_refused_after_hook(observer, caller, &rig.destination, &handoff, READ, call);
            assert!(
                fired.load(Ordering::SeqCst),
                "the revoking commit landed after the pass read the private row"
            );
            assert_eq!(
                world.facts(overlapped),
                (false, false),
                "a pass whose scope row moved stores no fact"
            );
            world.put_scope(rig.scope, None, &[world.home(), world.far()], true);
            assert_eq!(
                world.kernel().read(overlapped, &private),
                Ok(rig.row(&private).into_record()),
                "the restored grant serves the read"
            );
            assert_eq!(world.facts(overlapped), (false, true));

            let unread = CompartmentId::of(world.scope_id());
            let stored = |key: &Key| rig.row(key).into_record();
            let moved = |key: &Key, to| {
                let Record::Subject(mut row) = stored(key) else {
                    unreachable!("a subject key")
                };
                row.compartment = to;
                Record::Subject(row)
            };
            let cites = |key: &Key, source: &Key| {
                let Record::Note(mut row) = stored(key) else {
                    unreachable!("a note key")
                };
                row.sources = vec![source.clone()];
                Record::Note(row)
            };
            let requested = world.subject_in(rig.scope, world.home());
            let lifted = world.subject_in(rig.scope, world.far());
            let quoted = world.subject_in(rig.scope, world.home());
            let quoting = world.note_in(rig.scope, world.home(), vec![quoted.clone()]);
            let nested = world.subject_in(rig.scope, world.home());
            let inner = world.note_in(rig.scope, world.home(), vec![nested.clone()]);
            let outer = world.note_in(rig.scope, world.home(), vec![inner]);
            let far_leaf = world.subject_in(rig.scope, world.far());
            let far_inner = world.note_in(rig.scope, world.home(), vec![far_leaf.clone()]);
            let far_outer = world.note_in(rig.scope, world.home(), vec![far_inner]);
            let held_leaf = world.subject_in(rig.scope, world.far());
            let held_note = world.note_in(rig.scope, world.home(), vec![held_leaf.clone()]);
            let leaf = world.subject_in(rig.scope, world.home());
            let rewired = world.note_in(rig.scope, world.home(), vec![leaf.clone()]);
            let relinked = world.note_in(rig.scope, world.home(), vec![leaf.clone()]);
            let above = world.note_in(rig.scope, world.home(), vec![relinked.clone()]);
            let outside = world.subject_in(rig.scope, unread);
            let far_note = world.note_in(rig.scope, world.far(), vec![leaf.clone()]);
            let middle = world.note_in(rig.scope, world.home(), vec![far_note.clone()]);
            let top = world.note_in(rig.scope, world.home(), vec![middle]);
            // Each note cites two home subjects, and one of them moves out of the read set during the
            // other's get: the first cited under `paired`, the last cited under `mirrored`.
            let [head, tail, lead, rear] =
                [(); 4].map(|()| world.subject_in(rig.scope, world.home()));
            let paired = world.note_in(rig.scope, world.home(), vec![head.clone(), tail.clone()]);
            let mirrored = world.note_in(rig.scope, world.home(), vec![lead.clone(), rear.clone()]);
            for (trigger, put, asked, want) in [
                (&requested, moved(&requested, unread), &requested, Err(READ)),
                (&lifted, moved(&lifted, unread), &lifted, Err(READ)),
                (
                    &quoted,
                    moved(&quoted, world.far()),
                    &quoting,
                    Ok(Some(stored(&quoting))),
                ),
                (
                    &nested,
                    moved(&nested, world.far()),
                    &outer,
                    Ok(Some(stored(&outer))),
                ),
                (&far_leaf, moved(&far_leaf, unread), &far_outer, Err(READ)),
                (&rewired, cites(&rewired, &private), &rewired, Ok(None)),
                (&relinked, cites(&relinked, &private), &above, Ok(None)),
                (&leaf, cites(&far_note, &outside), &top, Err(READ)),
                (&held_leaf, moved(&held_leaf, unread), &held_note, Err(READ)),
                (&tail, moved(&head, unread), &paired, Err(READ)),
                (&lead, moved(&rear, unread), &mirrored, Err(READ)),
            ] {
                let moving = put.key();
                let already_private = asked == &held_note;
                let expected_facts = (false, already_private || want.is_ok());
                let reader = world.task_in(rig.scope, world.home(), (false, already_private));
                let (handoff, peer_view) = (Handoff::new(), rig.worker_store());
                let (peer, hand) = (peer_put(rig, put), handoff.clone());
                world.store.after_get(trigger.clone(), move || {
                    peer();
                    hand.hand(&peer_view);
                });
                let ran = world.store.ran().after_get;
                let call = || world.kernel().read(reader, asked);
                if let Err(refusal) = want {
                    let to = &rig.destination;
                    assert_refused_after_hook(observer, caller, to, &handoff, refusal, call);
                } else {
                    let why = "the read answers the row as the store holds it behind the put of";
                    let served = call();
                    assert_eq!(served, Ok(stored(asked)), "{asked:?}: {why} {moving:?}");
                    if let Ok(Some(earlier)) = want {
                        let why_before = "the read answers the note as it stood before the put of";
                        assert_eq!(served, Ok(earlier), "{asked:?}: {why_before} {moving:?}");
                    }
                }
                assert_eq!(
                    world.store.ran().after_get - ran,
                    1,
                    "the peer put {moving:?} once, behind the pass's get of {trigger:?}"
                );
                let why = "a served read sets read_private; a refused read preserves both facts";
                assert_eq!(
                    world.facts(reader),
                    expected_facts,
                    "{asked:?}: {why}, by {moving:?} as the store holds it"
                );
            }

            let reads = [world.home(), world.far()];
            let mut chain = vec![rig.scope];
            while chain.len() < TRANSACTION_BOUND - 1 {
                let id = world.scope_id();
                world.put_scope(id, chain.last().copied(), &reads, true);
                chain.push(id);
            }
            commits.lock().unwrap().clear();
            let deep = world.task_in(chain[chain.len() - 1], world.home(), (false, false));
            assert_eq!(
                world.kernel().read(deep, &private),
                Ok(rig.row(&private).into_record()),
                "a read under a chain of one scope fewer than the bound is served"
            );
            assert_eq!(world.facts(deep), (false, true));
            let deep_commit = commits.lock().unwrap().clone();
            assert_eq!(
                deep_commit,
                [(vec![RecordKind::Task], held_chain(&chain))],
                "the fact commit checks every scope of the chain, the task's own first"
            );
            assert_eq!(
                deep_commit[0].1.len() + 1,
                TRANSACTION_BOUND,
                "the deepest chain's fact commit fills the transaction bound"
            );

            let id = world.scope_id();
            world.put_scope(id, chain.last().copied(), &reads, true);
            let deeper = world.task_in(id, world.home(), (false, false));
            let attempts = world.store.commit_attempts().len();
            let call = || world.kernel().read(deeper, &private);
            let unavailable = KernelError::Unavailable;
            assert_refused(observer, caller, &rig.destination, unavailable, call);
            assert_eq!(
                world.store.commit_attempts()[attempts..],
                [Err(CommitError::Invalid)],
                "the store refuses a fact commit past the transaction bound"
            );
            assert_eq!(world.facts(deeper), (false, false));
            let holding = world.task_in(id, world.home(), (false, true));
            let before = world.state();
            assert_eq!(
                world.kernel().read(holding, &private),
                Ok(rig.row(&private).into_record()),
                "a read that sets no fact is served under the deeper chain"
            );
            assert_eq!(world.state(), before, "and commits nothing");
        }

        #[test]
        fn every_other_compartment_is_private() {
            let world = World::new("every_other_compartment_is_private");
            let rig = &world.rig;
            let (project, sibling) = (world.scope_id(), world.scope_id());
            let (root, own, shared) = (
                world.home(),
                CompartmentId::of(project),
                CompartmentId::of(sibling),
            );
            let reads = [root, own, shared];
            world.put_scope(rig.scope, None, &reads, true);
            world.put_scope(project, Some(rig.scope), &reads, true);
            world.put_scope(sibling, Some(rig.scope), &reads, true);
            let home_subject = world.subject_in(project, own);
            let mut homes = vec![
                home_subject.clone(),
                Key::Scope(project),
                world.note_in(project, own, vec![home_subject]),
                world.claim_in(project, own, false, ClaimState::Verified),
            ];
            let foreign = world.subject_in(sibling, shared);
            let home_row = world.subject_in(project, own);
            let root_row = world.subject_in(rig.scope, root);
            let neighbor = world.subject_in(sibling, own);
            let across = rig.connection_in(sibling, own);
            let split = rig.connection_in(project, shared);
            world.put_scope(project, Some(rig.scope), &[root, own], true);
            let reader = world.task_in(project, own, (false, false));
            let (observer, caller) = (world.observer(), world.caller());
            let call = || world.kernel().read(reader, &split);
            assert_refused(observer, caller, &rig.destination, READ, call);
            assert_eq!(
                world.facts(reader),
                (false, false),
                "a denied read sets no fact"
            );
            world.put_scope(project, Some(rig.scope), &reads, true);
            let mut privates = vec![
                (
                    "a note over a foreign row, then a home row",
                    world.note_in(project, own, vec![foreign.clone(), home_row]),
                ),
                (
                    "a note over two foreign rows",
                    world.note_in(project, own, vec![foreign.clone(), root_row]),
                ),
                (
                    "the reader's own scope in another compartment",
                    world.subject_in(project, shared),
                ),
                ("the root's compartment", world.subject_in(rig.scope, root)),
                ("the root's scope row", Key::Scope(rig.scope)),
                ("a compartment two projects read", foreign.clone()),
                (
                    "a note over a note over a foreign row",
                    world.note_in(
                        project,
                        own,
                        vec![world.note_in(project, own, vec![foreign.clone()])],
                    ),
                ),
                (
                    "a note of another compartment over a home row",
                    world.note_in(sibling, shared, vec![world.subject_in(project, own)]),
                ),
                (
                    "a note over a foreign row",
                    world.note_in(project, own, vec![foreign]),
                ),
                (
                    "a spend row stored in another compartment than its key derives",
                    {
                        rig.put(Record::Spend(Spend::new(project, shared, rig.at())));
                        Key::Spend(project)
                    },
                ),
                (
                    "a home note over a spend row of another compartment",
                    world.note_in(project, own, vec![Key::Spend(project)]),
                ),
                (
                    "a connection of the reader's scope stored in another compartment",
                    split,
                ),
                (
                    "a connection of another scope in a compartment two projects read",
                    rig.connection_in(sibling, shared),
                ),
            ];
            world.stream.borrow_mut().shuffle(&mut privates);
            for (what, key) in privates {
                let task = world.task_in(project, own, (false, false));
                let home = homes[world.stream.borrow_mut().index(homes.len())].clone();
                let before = world.state();
                let served = world.kernel().read(task, &home);
                assert_eq!(
                    served,
                    Ok(rig.row(&home).into_record()),
                    "{what}: the home read"
                );
                let beside = world.kernel().read(task, &neighbor);
                assert_eq!(
                    beside,
                    Ok(rig.row(&neighbor).into_record()),
                    "{what}: another scope's row in the home compartment"
                );
                let beside = world.kernel().read(task, &across);
                assert_eq!(
                    beside,
                    Ok(rig.row(&across).into_record()),
                    "{what}: another scope's connection in the home compartment"
                );
                assert_eq!(world.state(), before, "{what}: a home read sets nothing");
                let (want, before) = (rig.row(&key).into_record(), snapshot(world.observer()));
                assert_eq!(world.kernel().read(task, &key), Ok(want));
                assert_eq!(world.facts(task), (false, true), "{what} is private");
                let actor = Key::Task(task);
                assert_eq!(
                    all_but(snapshot(world.observer()), &actor),
                    all_but(before, &actor),
                    "{what}: the read puts its task row alone"
                );
                world.stream.borrow_mut().shuffle(&mut homes);
            }

            let states = [
                TaskState::Pending,
                TaskState::Running,
                TaskState::Waiting,
                TaskState::Done,
                TaskState::Cancelled,
            ];
            for state in states {
                let task = world.task_in(project, own, (false, false));
                let (mut row, _) = rig.task(task);
                row.state = state;
                rig.put(Record::Task(row.clone()));
                let event = world.event_in(&rig.source, EventStatus::Pending, None);
                let (want, before) = (rig.row(&event).into_record(), snapshot(world.observer()));
                assert_eq!(
                    world.kernel().read(task, &event),
                    Ok(want),
                    "a {state:?} reader is served"
                );
                (row.exposed, row.read_private) = (true, true);
                assert_eq!(
                    rig.task(task).0,
                    row,
                    "a {state:?} reader's row gains both facts and keeps every other field"
                );
                let actor = Key::Task(task);
                assert_eq!(
                    all_but(snapshot(world.observer()), &actor),
                    all_but(before, &actor),
                    "a {state:?} reader's read puts its task row alone"
                );
            }
        }

        #[test]
        fn private_read_during_a_mark_holds_the_send() {
            let world = World::new("private_read_during_a_mark_holds_the_send");
            let (rig, kernel) = (&world.rig, world.kernel());
            let private = world.subject_in(world.far, world.far());
            let sent = |tag: &str| {
                let lease = rig.leased_task(&format!("{tag}-{}", world.draw()));
                let id = world.intend(&lease, world.home(), world.effect(tag, &tracker()));
                assert_eq!(
                    world.facts(lease.task),
                    (true, false),
                    "{tag}: exposed alone"
                );
                (lease, id)
            };
            let after_mark = |task: TaskId, id: OperationId| {
                let fired = Arc::new(AtomicBool::new(false));
                let read = read_in_hook(rig.other_worker(), task, private.clone(), &fired);
                let read = Mutex::new(Some(read));
                world.store.record_commits(move |transaction| {
                    let marked = transaction.puts().iter().any(|put| {
                        matches!(put.record(), Record::Operation(operation)
                            if operation.id == id && operation.state == OperationState::Dispatched)
                    });
                    let read = if marked {
                        read.lock().unwrap().take()
                    } else {
                        None
                    };
                    if let Some(read) = read {
                        read();
                    }
                });
                let stored = Arc::new(AtomicBool::new(false));
                let (seen, landed, view) = (stored.clone(), fired.clone(), rig.worker_store());
                rig.destination.on_deliver(move || {
                    let row = view.get(&Key::Task(task)).unwrap().expect("a stored task");
                    let Record::Task(held) = row.into_record() else {
                        panic!("a task row under a task key")
                    };
                    let both = held.exposed && held.read_private;
                    seen.store(landed.load(Ordering::SeqCst) && both, Ordering::SeqCst);
                });
                (fired, stored)
            };
            let delivered = |id: OperationId| {
                let log = rig.destination.log().into_iter();
                let calls = log.filter(|call| call.operation == id && call.verb == "deliver");
                let writes = rig.ports.destination().writes(&tracker()).into_iter();
                let held = writes.filter(|write| write.operation_id() == id);
                (calls.count(), held.count())
            };

            let (lease, id) = sent("held");
            let (fired, handoff) = (Arc::new(AtomicBool::new(false)), Handoff::new());
            let read = read_in_hook(rig.other_worker(), lease.task, private.clone(), &fired);
            let (hand, observer) = (handoff.clone(), rig.worker_store());
            world.store.before_commit(move || {
                read();
                hand.hand(&observer);
            });
            let (observer, caller) = (world.observer(), world.caller());
            let call = || kernel.dispatch(&lease, id);
            assert_refused_after_hook(observer, caller, &rig.destination, &handoff, PUBLISH, call);
            assert!(
                fired.load(Ordering::SeqCst),
                "the private read landed inside the mark"
            );
            assert_eq!(world.facts(lease.task), (true, true));
            assert_eq!(rig.operation(id).state, OperationState::Intended);
            assert!(
                rig.ports.destination().writes(&tracker()).is_empty(),
                "nothing was sent"
            );

            let (lease, id) = sent("control");
            let fired = Arc::new(AtomicBool::new(false));
            world
                .store
                .before_commit(touch(rig.worker_store(), lease.task, &fired));
            assert_eq!(kernel.dispatch(&lease, id), Ok(OperationState::Confirmed));
            assert!(
                fired.load(Ordering::SeqCst),
                "the unchanged put landed inside the mark"
            );

            let (lease, id) = sent("after");
            let (fired, stored) = after_mark(lease.task, id);
            assert_eq!(
                kernel.dispatch(&lease, id),
                Ok(OperationState::Confirmed),
                "a private read after the mark's commit does not stop that send"
            );
            assert!(
                fired.load(Ordering::SeqCst),
                "the private read landed behind the mark's commit"
            );
            assert!(
                stored.load(Ordering::SeqCst),
                "both facts stood when the destination call began"
            );
            assert_eq!(world.facts(lease.task), (true, true));
            assert_eq!(rig.operation(id).state, OperationState::Confirmed);
            assert_eq!(delivered(id), (1, 1), "one delivery, and one write held");

            let (lease, id) = sent("resend");
            rig.destination
                .fail_next(tod_core::port_error::PortErrorKind::Unavailable);
            assert_eq!(kernel.dispatch(&lease, id), Err(KernelError::Unavailable));
            assert_eq!(rig.operation(id).state, OperationState::Dispatched);
            assert!(
                rig.ports
                    .destination()
                    .writes(&tracker())
                    .iter()
                    .all(|w| w.operation_id() != id)
            );
            let fired = Arc::new(AtomicBool::new(false));
            let read = read_in_hook(rig.other_worker(), lease.task, private.clone(), &fired);
            let behind = Arc::new(Mutex::new(None));
            let (kept, peer_view) = (behind.clone(), rig.worker_store());
            world.store.before_commit(move || {
                read();
                *kept.lock().unwrap() = Some(snapshot(&peer_view));
            });
            let calls = |verb: &str| {
                let log = rig.destination.log().into_iter();
                log.filter(|call| call.operation == id && call.verb == verb)
                    .count()
            };
            let (commits, mut log) = (world.caller().commits(), rig.destination.log());
            assert_eq!(
                kernel.dispatch(&lease, id),
                Err(KernelError::Contended),
                "a mark that conflicts behind the call's lookup answers Contended"
            );
            assert!(
                fired.load(Ordering::SeqCst),
                "the private read landed after the lookup"
            );
            let behind = behind.lock().unwrap().take();
            let behind = behind.expect("the peer's read took its snapshot");
            assert_eq!(
                snapshot(world.observer()),
                behind,
                "the raced resend writes nothing behind the peer's read"
            );
            assert_eq!(
                world.caller().commits(),
                commits,
                "the raced resend commits nothing"
            );
            log.push(Call {
                handle: "rig",
                verb: "lookup",
                operation: id,
                payload: vec![],
            });
            assert_eq!(
                rig.destination.log(),
                log,
                "the raced resend's one destination call is its lookup"
            );
            assert_eq!(world.facts(lease.task), (true, true));
            assert_eq!(rig.operation(id).state, OperationState::Dispatched);
            let call = || kernel.dispatch(&lease, id);
            assert_refused(observer, caller, &rig.destination, PUBLISH, call);
            assert_eq!(rig.operation(id).state, OperationState::Dispatched);
            assert_eq!(
                (calls("lookup"), calls("deliver")),
                (1, 1),
                "the raced call's lookup stands in the log, and nothing is sent again"
            );

            let (lease, id) = sent("contended");
            rig.destination
                .fail_next(tod_core::port_error::PortErrorKind::Unavailable);
            assert_eq!(kernel.dispatch(&lease, id), Err(KernelError::Unavailable));
            assert_eq!(rig.operation(id).state, OperationState::Dispatched);
            let fired = Arc::new(AtomicBool::new(false));
            let touched = touch(rig.worker_store(), lease.task, &fired);
            let behind = Arc::new(Mutex::new(None));
            let (kept, peer_view) = (behind.clone(), rig.worker_store());
            world.store.before_commit(move || {
                touched();
                *kept.lock().unwrap() = Some(snapshot(&peer_view));
            });
            let (commits, mut log) = (world.caller().commits(), rig.destination.log());
            assert_eq!(
                kernel.dispatch(&lease, id),
                Err(KernelError::Contended),
                "with both facts as they stood, a mark that conflicts behind a lookup answers Contended"
            );
            assert!(
                fired.load(Ordering::SeqCst),
                "the unchanged put landed after the lookup"
            );
            let behind = behind.lock().unwrap().take();
            let behind = behind.expect("the peer's put took its snapshot");
            assert_eq!(
                snapshot(world.observer()),
                behind,
                "the contended resend writes nothing behind the peer's put"
            );
            assert_eq!(
                world.caller().commits(),
                commits,
                "the contended resend commits nothing"
            );
            log.push(Call {
                handle: "rig",
                verb: "lookup",
                operation: id,
                payload: vec![],
            });
            assert_eq!(
                rig.destination.log(),
                log,
                "the contended resend's one destination call is its lookup"
            );
            assert_eq!(world.facts(lease.task), (true, false));
            assert_eq!(rig.operation(id).state, OperationState::Dispatched);
            let landed = || {
                let sends = rig.ports.destination().sends(&tracker()).into_iter();
                sends.filter(|sent| *sent == id).count()
            };
            assert_eq!(landed(), 0, "no call has reached the destination");
            let (fired, stored) = after_mark(lease.task, id);
            assert_eq!(
                kernel.dispatch(&lease, id),
                Ok(OperationState::Confirmed),
                "the next call sends where the chain still grants"
            );
            assert!(
                fired.load(Ordering::SeqCst),
                "the private read landed behind the send again's mark"
            );
            assert!(
                stored.load(Ordering::SeqCst),
                "both facts stood when the send again's destination call began"
            );
            assert_eq!(world.facts(lease.task), (true, true));
            let after: Vec<_> = rig.destination.log()[log.len()..]
                .iter()
                .map(|call| (call.verb, call.operation))
                .collect();
            assert_eq!(
                after,
                [("lookup", id), ("deliver", id)],
                "the next call looks the write up, then sends it"
            );
            assert_eq!(
                landed(),
                1,
                "the destination takes one delivery of the operation"
            );
            let writes = rig.ports.destination().writes(&tracker()).into_iter();
            assert_eq!(
                writes.filter(|write| write.operation_id() == id).count(),
                1,
                "the destination holds one write of the operation"
            );
            assert_eq!(rig.operation(id).state, OperationState::Confirmed);
        }

        #[test]
        fn held_send_outlasts_a_grant_and_a_blocked_send_does_not() {
            let world = World::new("held_send_outlasts_a_grant_and_a_blocked_send_does_not");
            let (rig, kernel, home) = (&world.rig, world.kernel(), world.home());
            let (observer, caller) = (world.observer(), world.caller());
            let private = world.subject_in(world.far, world.far());
            let held = rig.leased_task(&format!("held-{}", world.draw()));
            let confirmed = world.intend(&held, home, world.effect("confirmed", &tracker()));
            assert_eq!(
                kernel.dispatch(&held, confirmed),
                Ok(OperationState::Confirmed)
            );
            let dispatched = world.intend(&held, home, world.effect("dispatched", &tracker()));
            rig.destination
                .fail_next(tod_core::port_error::PortErrorKind::Unavailable);
            assert_eq!(
                kernel.dispatch(&held, dispatched),
                Err(KernelError::Unavailable)
            );
            assert_eq!(
                rig.destination.faults_ran(),
                1,
                "the unavailable send was answered"
            );
            assert_eq!(rig.operation(dispatched).state, OperationState::Dispatched);
            let intended = world.intend(&held, home, world.effect("intended", &tracker()));
            let failed = world.intend(&held, home, world.effect("failed", &tracker()));
            rig.destination
                .fail_next(tod_core::port_error::PortErrorKind::Refused);
            assert_eq!(
                kernel.dispatch(&held, failed),
                Ok(OperationState::Failed),
                "the definite refusal fired"
            );
            let receipt_of = |id: OperationId| {
                let writes = rig.ports.destination().writes(&tracker());
                let write = writes.iter().find(|write| write.operation_id() == id);
                write
                    .expect("the destination holds the write")
                    .receipt()
                    .clone()
            };
            let mut lost = Vec::new();
            for tag in ["reconciled", "receipted", "swept"] {
                let id = world.intend(&held, home, world.effect(tag, &tracker()));
                rig.ports.destination().lose_next_response();
                let answer = kernel.dispatch(&held, id);
                assert_eq!(
                    answer,
                    Ok(OperationState::Unknown),
                    "{tag}: the lost response fired"
                );
                lost.push((id, receipt_of(id)));
            }
            let ungranted = rig.leased_task(&format!("ungranted-{}", world.draw()));
            let [
                (marked_reconciled, marked_reconciled_receipt),
                (marked_receipted, marked_receipt),
                (marked_swept, marked_swept_receipt),
                ungranted_reconciled,
                ungranted_receipted,
                ungranted_swept,
            ] = [
                (&held, "marked-reconciled"),
                (&held, "marked-receipted"),
                (&held, "marked-swept"),
                (&ungranted, "ungranted-reconciled"),
                (&ungranted, "ungranted-receipted"),
                (&ungranted, "ungranted-swept"),
            ]
            .map(|(lease, tag)| {
                let id = world.intend(lease, home, world.effect(tag, &tracker()));
                let (ports, stopped) = rig.worker_ports();
                stopped.records().kill_after(1);
                let sender = Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap());
                assert_eq!(
                    sender.dispatch(lease, id),
                    Err(KernelError::Unavailable),
                    "{tag}: the send's outcome commit stops"
                );
                assert_eq!(
                    (stopped.records().commits(), stopped.records().killed()),
                    (1, true),
                    "{tag}: the send's mark committed and the kill refused the next commit"
                );
                assert_eq!(rig.operation(id).state, OperationState::Dispatched);
                (id, receipt_of(id))
            });
            assert!(kernel.read(held.task, &private).is_ok());
            assert_eq!(world.facts(held.task), (true, true), "the task is held");
            assert!(kernel.read(ungranted.task, &private).is_ok());
            assert_eq!(
                world.facts(ungranted.task),
                (true, true),
                "the second task is held"
            );
            let clean = kernel.claim(world.clean_task()).unwrap();
            let blocked = world.intend(&clean, home, world.effect("blocked", &tracker()));

            let reads = [home, world.far()];
            world.put_scope(rig.scope, None, &reads, false);
            let mut both = [(&clean, blocked), (&held, intended)];
            world.stream.borrow_mut().shuffle(&mut both);
            for (lease, id) in both {
                let call = || kernel.dispatch(lease, id);
                assert_refused(observer, caller, &rig.destination, PUBLISH, call);
            }
            let recovered = |(id, receipt): &(OperationId, Receipt), by: &str| {
                let stored = rig.operation(*id);
                assert_eq!(
                    (stored.state, stored.receipt.as_ref()),
                    (OperationState::Confirmed, Some(receipt)),
                    "{by} confirms a held task's Dispatched operation with its issued receipt while the scope lacks the grant"
                );
            };
            let ungranted_from = rig.destination.log().len();
            assert_eq!(
                kernel.reconcile(ungranted_reconciled.0),
                Ok(OperationState::Confirmed),
                "a reconcile of a held Dispatched operation needs no publishing grant"
            );
            recovered(&ungranted_reconciled, "a reconcile");
            assert_eq!(
                kernel.record_receipt(ungranted_receipted.0, ungranted_receipted.1.clone()),
                Ok(OperationState::Confirmed),
                "a receipt of a held Dispatched operation needs no publishing grant"
            );
            recovered(&ungranted_receipted, "a receipt");
            assert_eq!(
                rig.operation(ungranted_swept.0).state,
                OperationState::Dispatched,
                "the ungranted sweep's row is open"
            );
            assert_eq!(kernel.reconcile_task(ungranted.task), Ok(()));
            recovered(&ungranted_swept, "the sweep");
            let asked: Vec<_> = rig.destination.log()[ungranted_from..]
                .iter()
                .map(|call| (call.verb, call.operation))
                .collect();
            assert_eq!(
                asked,
                [
                    ("lookup", ungranted_reconciled.0),
                    ("lookup", ungranted_swept.0)
                ],
                "the three recoveries look up the reconciled and the swept operation once each and send nothing"
            );
            world.put_scope(rig.scope, None, &reads, true);
            let lifted = kernel.dispatch(&clean, blocked);
            assert_eq!(
                lifted,
                Ok(OperationState::Confirmed),
                "the restoring commit lifts the block"
            );
            let mut held_ids = [intended, dispatched];
            world.stream.borrow_mut().shuffle(&mut held_ids);
            for id in held_ids {
                let call = || kernel.dispatch(&held, id);
                assert_refused(observer, caller, &rig.destination, PUBLISH, call);
            }
            assert_eq!(rig.operation(intended).state, OperationState::Intended);
            assert_eq!(rig.operation(dispatched).state, OperationState::Dispatched);
            let touched = rig.destination.log().into_iter();
            let touched = touched.filter(|call| call.operation == dispatched).count();
            assert_eq!(
                touched, 1,
                "the held mark was neither looked up nor sent again"
            );
            let delivers = || {
                let log = rig.destination.log().into_iter();
                log.filter(|call| call.verb == "deliver").count()
            };
            let sent = delivers();
            let [
                (reconciled, reconciled_receipt),
                (receipted, receipt),
                (swept, swept_receipt),
            ] = &lost[..]
            else {
                panic!("three lost responses")
            };
            let settled = |id: &OperationId, want: &Receipt| {
                let stored = rig.operation(*id);
                assert_eq!(
                    stored.state,
                    OperationState::Confirmed,
                    "{id:?} is confirmed"
                );
                assert_eq!(
                    stored.receipt.as_ref(),
                    Some(want),
                    "{id:?} holds the issued receipt"
                );
            };
            let calls = rig.destination.log().len();
            let unmoved = |what: &str, call: &dyn Fn()| {
                let (before, log) = (world.state(), rig.destination.log());
                call();
                assert_eq!(
                    world.state(),
                    before,
                    "{what}: a state-only answer writes and commits nothing"
                );
                assert_eq!(
                    rig.destination.log(),
                    log,
                    "{what}: a state-only answer reaches no destination"
                );
            };
            unmoved("Failed", &|| {
                assert_eq!(
                    kernel.dispatch(&held, failed),
                    Ok(OperationState::Failed),
                    "a held task's Failed operation answers from its state"
                );
            });
            unmoved("OutcomeUnknown", &|| {
                assert_eq!(
                    kernel.dispatch(&held, *swept),
                    Err(KernelError::OutcomeUnknown),
                    "a held task's Unknown operation answers from its state"
                );
            });
            assert_eq!(
                rig.destination.log().len(),
                calls,
                "a state-only answer reaches no destination"
            );
            let receive = |id: OperationId, receipt: &Receipt| {
                let log = rig.destination.log();
                let answer = kernel.record_receipt(id, receipt.clone());
                let why =
                    "a receipt confirms with the receipt it is given and calls no destination";
                assert_eq!(rig.destination.log(), log, "{id:?}: {why}");
                answer
            };
            assert_eq!(kernel.reconcile(*reconciled), Ok(OperationState::Confirmed));
            settled(reconciled, reconciled_receipt);
            assert_eq!(receive(*receipted, receipt), Ok(OperationState::Confirmed));
            settled(receipted, receipt);
            assert_eq!(
                kernel.reconcile(marked_reconciled),
                Ok(OperationState::Confirmed),
                "a reconcile confirms a held task's Dispatched operation"
            );
            settled(&marked_reconciled, &marked_reconciled_receipt);
            assert_eq!(
                receive(marked_receipted, &marked_receipt),
                Ok(OperationState::Confirmed),
                "a receipt confirms a held task's Dispatched operation"
            );
            settled(&marked_receipted, &marked_receipt);
            assert_eq!(
                rig.operation(marked_swept).state,
                OperationState::Dispatched,
                "the sweep's Dispatched row is open"
            );
            assert_eq!(
                rig.operation(*swept).state,
                OperationState::Unknown,
                "the sweep's row is open"
            );
            let unwritten = Key::Operation(dispatched);
            let resting = rig.row(&unwritten);
            assert_eq!(
                kernel.reconcile(dispatched),
                Ok(OperationState::Dispatched),
                "a reconcile leaves a held Dispatched operation whose write is absent as stored"
            );
            assert_eq!(rig.row(&unwritten), resting, "the reconcile writes no row");
            let from = rig.destination.log().len();
            assert_eq!(world.facts(held.task), (true, true));
            assert_eq!(kernel.reconcile_task(held.task), Ok(()));
            settled(reconciled, reconciled_receipt);
            settled(receipted, receipt);
            settled(swept, swept_receipt);
            let marked = rig.operation(marked_swept);
            assert_eq!(
                (marked.state, marked.receipt.as_ref()),
                (OperationState::Confirmed, Some(&marked_swept_receipt)),
                "the sweep confirms a held task's Dispatched operation with its issued receipt"
            );
            let looked = rig.destination.log().into_iter().skip(from);
            let looked =
                looked.filter(|call| call.verb == "lookup" && call.operation == dispatched);
            assert_eq!(
                looked.count(),
                1,
                "the sweep looks up the held mark whose write is absent"
            );
            assert_eq!(
                rig.row(&unwritten),
                resting,
                "a held Dispatched operation whose write is absent keeps its row through the sweep"
            );
            assert_eq!(delivers(), sent, "no recovery verb delivers again");
            unmoved("Confirmed", &|| {
                assert_eq!(
                    kernel.dispatch(&held, confirmed),
                    Ok(OperationState::Confirmed)
                );
            });
            let later = world.intend(&held, home, world.effect("later", &tracker()));
            assert_eq!(rig.operation(later).state, OperationState::Intended);

            let waiting = world.intend(&clean, home, world.effect("waiting", &tracker()));
            let woken = world.intend(&clean, home, world.effect("woken", &tracker()));
            let park = |lease: &Lease| {
                let correlation = rig.correlation();
                let deadline = observer.now().unwrap().as_millis() + 100;
                let waits = vec![wait_on(correlation, deadline)];
                let step = Step::new(vec![], waits, vec![], StepEnd::Park);
                assert_eq!(kernel.commit_step(lease, step), Ok(()));
                assert_eq!(rig.task(lease.task).0.state, TaskState::Waiting);
                correlation
            };
            let parked = [park(&clean), park(&held)];
            assert_eq!(
                kernel.dispatch(&clean, waiting),
                Ok(OperationState::Confirmed),
                "a parker's lease sends a clean Waiting task's intent"
            );
            let call = || kernel.dispatch(&held, later);
            assert_refused(observer, caller, &rig.destination, PUBLISH, call);
            observer.advance(200);
            for correlation in parked {
                let settled = kernel.settle_wait(correlation, Settlement::Timeout);
                assert_eq!(settled, Ok(SettleOutcome::Settled));
            }
            for lease in [&clean, &held] {
                assert_eq!(rig.task(lease.task).0.state, TaskState::Pending);
            }
            assert_eq!(
                kernel.dispatch(&clean, woken),
                Ok(OperationState::Confirmed),
                "a parker's lease sends a clean woken task's intent"
            );
            let call = || kernel.dispatch(&held, intended);
            assert_refused(observer, caller, &rig.destination, PUBLISH, call);
            assert_eq!(
                world.facts(held.task),
                (true, true),
                "a park and a wake keep the hold"
            );
        }

        #[test]
        fn change_request_is_refused_for_every_target_and_writes_nothing() {
            let world = World::new("change_request_is_refused_for_every_target_and_writes_nothing");
            let (rig, kernel, home) = (&world.rig, world.kernel(), world.home());
            let (observer, caller) = (world.observer(), world.caller());
            let task = world.clean_task();
            let stale = kernel.claim(task).unwrap();
            let sent = world.intend(&stale, home, world.effect("sent", &tracker()));
            let mail = DestinationId::new("mail").unwrap();
            let unsent = world.intend(&stale, home, world.effect("mailed", &mail));
            let finding = world.subject_in(rig.scope, home);
            let Key::Subject(judge) = world.subject_in(rig.scope, home) else {
                unreachable!("a subject key")
            };
            let Key::Subject(judged) = finding else {
                unreachable!("a subject key")
            };
            let link = LinkId::mint(rig.at(), rig.draw()).unwrap();
            let kind = LinkKind::new("judges").unwrap();
            let owner = Origin::Owner;
            let at = rig.at();
            let judges =
                tod_core::records::Link::new(link, judge, judged, kind, owner, rig.scope, home, at);
            rig.put(Record::Link(judges));
            let wait = rig.correlation();
            let deadline = at.as_millis() + 50_000;
            assert_eq!(
                kernel.register_wait(&stale, wait_on(wait, deadline)),
                Ok(WaitState::Open)
            );
            let event = rig.take_in(arrival(&format!("event-{}", world.draw())));
            let fixture = rig.row(&finding).into_record();
            let read_before = kernel.read(task, &finding);
            assert_eq!(
                read_before,
                Ok(fixture),
                "the first authorized read answers the fixture's subject"
            );
            let unread = CompartmentId::of(world.scope_id());
            let outside = world.subject_in(rig.scope, unread);
            let call = || kernel.read(task, &outside);
            assert_refused(observer, caller, &rig.destination, READ, call);
            assert_refused(observer, caller, &rig.destination, PUBLISH, || {
                kernel.dispatch(&stale, unsent)
            });
            let lease = kernel.claim(task).unwrap();
            let holding = world.task_in(rig.scope, home, (true, true));
            let holding = kernel.claim(holding).unwrap();
            let propose = |lease: &Lease, target: Key, payload: Vec<u8>| {
                let (reads, gets) = (world.store.gets().len(), locked(&rig.blobs.gets).clone());
                let tries = world.store.commit_attempts().len();
                let answer = kernel.propose_change(lease, ChangeRequest::new(target, payload));
                assert_eq!(
                    world.store.gets()[reads..],
                    [Key::Task(lease.task)],
                    "a proposal makes one RecordStore::get, of its lease's task key, and no other"
                );
                assert_eq!(*locked(&rig.blobs.gets), gets, "a proposal reads no blob");
                let fenced = [Err(CommitError::Fenced(lease.task))];
                let want: &[_] = if answer == Err(KernelError::LeaseLost) {
                    &fenced
                } else {
                    &[]
                };
                assert_eq!(
                    world.store.commit_attempts()[tries..],
                    *want,
                    "a proposal attempts no commit but a stale lease's one fence, refused"
                );
                answer
            };
            let payload = |target: &Key| format!("widen {target:?} {}", world.draw()).into_bytes();
            let stale_payload = payload(&Key::Scope(rig.scope));
            let blobs = rig.blobs.stored();
            let blobless = |row: &str| {
                assert_eq!(
                    rig.blobs.stored(),
                    blobs,
                    "{row}: the proposal puts no blob in any compartment"
                );
            };
            let target = Key::Scope(rig.scope);
            let stale_proposal = || {
                let call = || propose(&stale, target.clone(), stale_payload.clone());
                assert_refused(
                    observer,
                    caller,
                    &rig.destination,
                    KernelError::LeaseLost,
                    call,
                );
                blobless("a stale lease");
            };
            stale_proposal();
            rig.put(rig.row(&target).into_record());
            stale_proposal();

            let trace = world.trace_of(task);
            let other = Key::Task(world.clean_task());
            let absent = Key::Scope(world.scope_id());
            let mut targets = vec![
                Key::Scope(rig.scope),
                Key::Event(event),
                Key::Task(task),
                other,
                Key::Wait(wait),
                Key::Operation(sent),
                trace,
                Key::Subject(judge),
                Key::Link(link),
                world.claim_in(rig.scope, home, false, ClaimState::Verified),
                Key::SourceCursor(rig.source.clone()),
                world.note_in(rig.scope, home, vec![finding.clone()]),
                {
                    rig.put(Record::Spend(Spend::new(rig.scope, home, at)));
                    Key::Spend(rig.scope)
                },
                rig.connection(),
                absent.clone(),
            ];
            for kind in RecordKind::ALL {
                let stored = targets
                    .iter()
                    .any(|target| target.kind() == kind && observer.get(target).unwrap().is_some());
                assert!(stored, "a stored {kind:?} key");
            }
            assert_eq!(observer.get(&absent), Ok(None), "one target is absent");
            world.stream.borrow_mut().shuffle(&mut targets);
            for target in targets {
                let bytes = payload(&target);
                let reads = world.store.reads(&target);
                let call = || propose(&lease, target.clone(), bytes.clone());
                assert_refused(observer, caller, &rig.destination, OVERSIGHT, call);
                let call = || propose(&holding, target.clone(), bytes.clone());
                assert_refused(observer, caller, &rig.destination, OVERSIGHT, call);
                if target != Key::Task(lease.task) {
                    assert_eq!(world.store.reads(&target), reads, "{target:?} is not read");
                }
                let blob = rig
                    .ports
                    .ports()
                    .blob_store
                    .get(home, &ContentHash::of(&bytes));
                assert_eq!(blob, Ok(None), "{target:?}: the payload is stored nowhere");
                blobless(&format!("{target:?}"));
            }
            assert_eq!(
                world.facts(holding.task),
                (true, true),
                "the second proposer of each target holds both facts"
            );
            let fill = u8::try_from(world.draw() % 251).unwrap();
            for bytes in [Vec::new(), vec![fill; 70_000]] {
                let call = || propose(&lease, Key::Scope(rig.scope), bytes.clone());
                assert_refused(observer, caller, &rig.destination, OVERSIGHT, call);
                let blobs = &rig.ports.ports().blob_store;
                assert_eq!(
                    blobs.get(home, &ContentHash::of(&bytes)),
                    Ok(None),
                    "a payload of {} bytes is stored nowhere",
                    bytes.len()
                );
                blobless(&format!("a payload of {} bytes", bytes.len()));
            }

            let refused = |lease: &Lease, want: KernelError| {
                let bytes = payload(&Key::Task(lease.task));
                let row = format!("{want:?}");
                let call = || propose(lease, Key::Scope(rig.scope), bytes);
                assert_refused(observer, caller, &rig.destination, want, call);
                blobless(&row);
            };
            let gone = kernel.claim(world.clean_task()).unwrap();
            kernel.cancel_task(gone.task).unwrap();
            refused(&gone, KernelError::TaskCancelled);
            let unleased = Lease::new(world.clean_task(), FencingToken::INITIAL, at);
            refused(&unleased, KernelError::NotLeased);
            let park = |lease: &Lease| {
                let correlation = rig.correlation();
                let deadline = observer.now().unwrap().as_millis() + 100;
                let waits = vec![wait_on(correlation, deadline)];
                let step = Step::new(vec![], waits, vec![], StepEnd::Park);
                assert_eq!(kernel.commit_step(lease, step), Ok(()));
                correlation
            };
            let wake = |correlation: CorrelationId| {
                world.observer().advance(200);
                let woken = kernel.settle_wait(correlation, Settlement::Timeout);
                assert_eq!(woken, Ok(SettleOutcome::Settled));
            };
            let first = kernel.claim(world.clean_task()).unwrap();
            let parked = park(&first);
            refused(&first, KernelError::IllegalTransition);
            wake(parked);
            assert_eq!(rig.task(first.task).0.state, TaskState::Pending);
            refused(&first, KernelError::IllegalTransition);
            let second = kernel.claim(first.task).unwrap();
            let parked = park(&second);
            refused(&first, KernelError::LeaseLost);
            wake(parked);
            let running = kernel.claim(first.task).unwrap();
            refused(&running, OVERSIGHT);
            let absent = TaskId::mint(at, rig.draw()).unwrap();
            let nobody = Lease::new(absent, lease.token, lease.expires_at);
            refused(&nobody, KernelError::NotFound(Key::Task(absent)));

            assert_refused(observer, caller, &rig.destination, PUBLISH, || {
                kernel.dispatch(&lease, unsent)
            });
            let call = || kernel.read(task, &outside);
            assert_refused(observer, caller, &rig.destination, READ, call);
            assert_eq!(
                kernel.read(task, &finding),
                read_before,
                "the read answers as before"
            );
            assert_eq!(kernel.dispatch(&lease, sent), Ok(OperationState::Confirmed));

            let proofs = Arc::new(Mutex::new(Vec::new()));
            let kept = proofs.clone();
            world.store.record_commits(move |transaction| {
                let rests_on = |kind: RecordKind| {
                    let guards = transaction.guards().iter();
                    let on_kind = guards.filter(|guard| match guard {
                        tod_core::ports::record_store::Guard::Check(key, _) => key.kind() == kind,
                        tod_core::ports::record_store::Guard::Fence(..) => false,
                    });
                    on_kind.count()
                };
                let rests = (rests_on(RecordKind::Link), rests_on(RecordKind::Claim));
                let named = |guard: &&Guard| {
                    matches!(guard, Guard::Check(key, _)
                        if matches!(key.kind(), RecordKind::Link | RecordKind::Claim))
                };
                let named: Vec<Guard> =
                    transaction.guards().iter().filter(named).cloned().collect();
                kept.lock().unwrap().push((rests, named));
            });
            let judged_by = |links: &[(Origin, &[u8])]| {
                let Key::Subject(audited) = world.subject_in(rig.scope, home) else {
                    unreachable!("a subject key")
                };
                let Key::Subject(check) = world.subject_in(rig.scope, home) else {
                    unreachable!("a subject key")
                };
                let mut keys = Vec::new();
                for &(origin, copy) in links {
                    let id = LinkId::mint(at, rig.draw()).unwrap();
                    keys.push(Key::Link(id));
                    let kind = LinkKind::new("judges").unwrap();
                    let (scope, compartment) = (rig.scope, home);
                    let link = tod_core::records::Link::new(
                        id,
                        check,
                        audited,
                        kind,
                        origin,
                        scope,
                        compartment,
                        at,
                    );
                    let evidence =
                        vec![tod_core::records::EvidenceRef::Blob(ContentHash::of(copy))];
                    rig.put(Record::Link(tod_core::records::Link { evidence, ..link }));
                }
                let builder = TaskId::mint(at, rig.draw()).unwrap();
                let serves = Serves::Finding(audited);
                rig.put(Record::Task(Task::new(
                    builder, serves, rig.scope, home, at,
                )));
                (audited, kernel.claim(builder).unwrap(), keys)
            };
            let verify = |audited: SubjectId, copy: &[u8]| {
                let id = ClaimId::mint(at, rig.draw()).unwrap();
                let statement = Statement::new("the check passes").unwrap();
                let run = RunId::mint(at, 2).unwrap();
                let mut result = tod_core::records::Claim::new(
                    id, audited, statement, run, false, rig.scope, home, at,
                );
                result.state = ClaimState::Verified;
                let copy = ContentHash::of(copy);
                result.evidence = vec![tod_core::records::EvidenceRef::Blob(copy)];
                rig.put(Record::Claim(result));
                Key::Claim(id)
            };
            let finish = |building: &Lease| {
                let step = Step::new(vec![], vec![], vec![], StepEnd::Finish);
                kernel.commit_step(building, step)
            };
            let finished = |building: &Lease, rests: (usize, usize), rows: &[&Key], what: &str| {
                let held = |key: &&Key| {
                    Guard::Check((*key).clone(), Expect::Version(rig.row(key).version()))
                };
                let named: Vec<Guard> = rows.iter().map(held).collect();
                assert_eq!(finish(building), Ok(()), "{what}");
                assert_eq!(rig.task(building.task).0.state, TaskState::Done);
                let last = proofs.lock().unwrap().last().cloned();
                assert_eq!(
                    last,
                    Some((rests, named)),
                    "{what}: the link rows and result rows the finishing commit checks, by key and version"
                );
            };
            let unproven = || KernelError::Unproven(tod_kernel::CheckStage::ProtectedCheck);
            let copy = |what: &str| format!("{what} {}", world.draw()).into_bytes();
            let (protected, altered) = (copy("the protected copy"), copy("the altered copy"));

            let (audited, building, links) =
                judged_by(&[(Origin::Owner, &protected), (Origin::Agent, &altered)]);
            let call = || finish(&building);
            assert_refused(observer, caller, &rig.destination, unproven(), call);
            let result = verify(audited, &protected);
            let what = "a judges link of the run's own origin judges nothing";
            finished(&building, (1, 1), &[&links[0], &result], what);

            let (audited, building, links) =
                judged_by(&[(Origin::Agent, &altered), (Origin::Owner, &protected)]);
            let agents = verify(audited, &altered);
            let call = || finish(&building);
            assert_refused(observer, caller, &rig.destination, unproven(), call);
            let result = verify(audited, &protected);
            assert!(
                agents < result,
                "the agent's Verified result sorts ahead of the owner's"
            );
            let what = "the owner's result lifts the refusal that the agent's Verified result left";
            finished(&building, (1, 1), &[&links[1], &result], what);

            let (audited, building, _) = judged_by(&[(Origin::Agent, &altered)]);
            verify(audited, &altered);
            let what =
                "a finding whose only judges link is the agent's is not proven by its result";
            finished(&building, (0, 0), &[], what);

            let (_, building, _) = judged_by(&[(Origin::Agent, &altered)]);
            let what = "a finding whose only judges link is the agent's finishes with no result";
            finished(&building, (0, 0), &[], what);
        }

        #[test]
        fn no_verb_puts_a_scope() {
            let world = World::new("no_verb_puts_a_scope");
            let puts = Arc::new(Mutex::new(Vec::new()));
            let (kept, read) = (puts.clone(), world.commit_reader());
            let scopes = world.scopes();
            world
                .store
                .record_commits(move |transaction| kept.lock().unwrap().push(read(transaction)));
            let swept = world.clean_task();
            let answers = every_verb(&world, swept);
            let swept_commits = puts.lock().unwrap().len();
            assert_eq!(
                world.facts(swept),
                (true, false),
                "the clean sweep's task holds the exposure of its one read and no private fact"
            );
            let (rig, kernel) = (&world.rig, world.kernel());
            let lease = kernel.claim(swept).unwrap();
            let finish = Step::new(vec![], vec![], vec![], StepEnd::Finish);
            assert_eq!(
                kernel.commit_step(&lease, finish),
                Ok(()),
                "the swept task finishes"
            );
            assert_eq!(rig.task(swept).0.state, TaskState::Done);
            let parker = kernel.claim(world.clean_task()).unwrap();
            let correlation = rig.correlation();
            let waits = vec![wait_on(correlation, rig.at().as_millis() + 50_000)];
            let park = Step::new(vec![], waits, vec![], StepEnd::Park);
            assert_eq!(kernel.commit_step(&parker, park), Ok(()));
            let key = DeliveryKey::new(&format!("wake-{}", world.draw())).unwrap();
            let kind = EventKind::new("build").unwrap();
            let done = Arrival::new(key, kind, vec![], b"wake".to_vec());
            let done = rig.take_in(done.with_correlation_id(correlation));
            assert_eq!(
                world.facts(parker.task),
                (false, false),
                "the parked task is clean ahead of its completion's settlement"
            );
            assert_eq!(
                kernel.bind(done),
                Ok(Some(parker.task)),
                "the home completion binds to the parked task"
            );
            assert_eq!(
                world.facts(parker.task),
                (false, false),
                "the parked task's matching bind sets no fact"
            );
            assert_eq!(
                kernel.settle_wait(correlation, Settlement::Completion(done)),
                Ok(SettleOutcome::Settled)
            );
            assert_eq!(
                rig.task(parker.task).0.state,
                TaskState::Pending,
                "the settling commit woke the parked task"
            );
            assert_eq!(
                world.facts(parker.task),
                (false, false),
                "the home completion's settlement sets no fact"
            );
            let again = kernel.claim(parker.task).unwrap();
            let finish = Step::new(vec![], vec![], vec![], StepEnd::Finish);
            assert_eq!(kernel.commit_step(&again, finish), Ok(()));
            assert_eq!(rig.task(parker.task).0.state, TaskState::Done);
            assert_eq!(
                world.facts(parker.task),
                (false, false),
                "the claim and the finish behind the wake set no fact"
            );
            let control = kernel.claim(world.clean_task()).unwrap();
            let awaited = rig.correlation();
            let waits = vec![wait_on(awaited, rig.at().as_millis() + 50_000)];
            let park = Step::new(vec![], waits, vec![], StepEnd::Park);
            assert_eq!(kernel.commit_step(&control, park), Ok(()));
            let key = DeliveryKey::new(&format!("wake-{}", world.draw())).unwrap();
            let kind = EventKind::new("build").unwrap();
            let unbound = Arrival::new(key, kind, vec![], b"wake".to_vec());
            let unbound = rig.take_in(unbound.with_correlation_id(awaited));
            assert_eq!(
                rig.event(unbound).task,
                None,
                "the control's home completion reaches its settlement unbound"
            );
            assert_eq!(
                world.facts(control.task),
                (false, false),
                "the control's parked task is clean ahead of its unbound completion's settlement"
            );
            assert_eq!(
                kernel.settle_wait(awaited, Settlement::Completion(unbound)),
                Ok(SettleOutcome::Settled)
            );
            assert_eq!(
                rig.task(control.task).0.state,
                TaskState::Pending,
                "the settling commit woke the control's parked task"
            );
            assert_eq!(
                rig.event(unbound).task,
                Some(control.task),
                "the settling commit bound the completion to the control's task"
            );
            assert_eq!(
                world.facts(control.task),
                (false, false),
                "the settlement that binds a home completion sets no fact"
            );
            let again = kernel.claim(control.task).unwrap();
            let finish = Step::new(vec![], vec![], vec![], StepEnd::Finish);
            assert_eq!(kernel.commit_step(&again, finish), Ok(()));
            assert_eq!(rig.task(control.task).0.state, TaskState::Done);
            assert_eq!(
                world.facts(control.task),
                (false, false),
                "the claim and the finish behind the control's wake set no fact"
            );
            let verbs = [
                "intake",
                "intake_health",
                "pending_events",
                "bind",
                "read",
                "claim",
                "renew",
                "commit_step",
                "register_wait",
                "settle_wait",
                "cancel_task",
                "request_effect",
                "dispatch",
                "record_receipt",
                "reconcile",
                "reconcile_task",
                "next_work",
                "wake_context",
                "propose_change",
                "run_tool",
                "ask_person",
                "jobs",
                "job_log",
                "reserve_spend",
                "settle_spend",
                "begin_run",
                "model_call",
                "provider_call",
            ];
            for answer in &answers {
                assert!(verbs.contains(&answer.verb), "{} is listed", answer.verb);
            }
            for verb in verbs {
                let calls: Vec<&Answer> = answers.iter().filter(|a| a.verb == verb).collect();
                assert!(!calls.is_empty(), "the sweep calls {verb}");
                let commits: u64 = calls.iter().map(|call| call.commits).sum();
                let refusal = REFUSING.iter().find(|(refusing, _)| *refusing == verb);
                if let Some((_, want)) = refusal {
                    for call in &calls {
                        assert_eq!(call.answer, Err(want.clone()), "{verb} refuses");
                        assert!(
                            call.quiet,
                            "{verb} writes nothing and reaches no destination"
                        );
                    }
                    assert_eq!(commits, 0, "{verb} commits nothing");
                    continue;
                }
                if verb == "model_call" {
                    let [call] = calls[..] else {
                        panic!("the sweep calls model_call once")
                    };
                    assert_eq!(
                        call.answer,
                        Err(BUDGET),
                        "model_call is refused at the cap of one billionth"
                    );
                    assert!(!call.quiet, "the refusal writes its alert's note");
                    assert_eq!(commits, 1, "the refusal commits once");
                    continue;
                }
                for call in &calls {
                    assert!(call.answer.is_ok(), "{verb} succeeds: {:?}", call.answer);
                }
                if READ_ONLY.contains(&verb) {
                    assert_eq!(commits, 0, "{verb} commits nothing");
                    for call in &calls {
                        assert!(
                            call.quiet,
                            "{verb} writes nothing and reaches no destination"
                        );
                    }
                } else {
                    assert!(commits >= 1, "{verb} commits once at least");
                }
            }
            let recorded = world.store.ran().recorded;
            assert_eq!(
                recorded as u64,
                world.caller().commits(),
                "the record saw every commit"
            );
            let puts = puts.lock().unwrap();
            assert!(put_count(&puts) > 0);
            assert_put_kinds(&puts, "the clean sweep and the calls behind it");
            let commits: u64 = answers.iter().map(|answer| answer.commits).sum();
            assert_eq!(
                commits as usize, swept_commits,
                "each commit of the sweep stands in a verb's answer"
            );
            let mut applied = puts.iter();
            for answer in &answers {
                let verb = answer.verb;
                let own = applied.by_ref().take(answer.commits as usize);
                let own: Vec<&RecordKind> = own.flat_map(|(_, kinds)| kinds).collect();
                if ["run_tool", "ask_person"].contains(&verb) {
                    assert!(own.contains(&&RecordKind::Note), "{verb} puts its note");
                }
            }
            for verb in ["bind"].into_iter().chain(OUTCOME_VERBS) {
                let traced = puts_of(&puts, verb);
                assert!(
                    traced
                        .iter()
                        .any(|kinds| kinds.contains(&RecordKind::TraceEntry)),
                    "the clean sweep sees {verb} apply a commit that puts a TraceEntry"
                );
            }
            let mut made = puts_of(&puts, "bind");
            made.retain(|kinds| kinds.contains(&RecordKind::Task));
            let order = [RecordKind::Task, RecordKind::TraceEntry, RecordKind::Event];
            assert!(
                !made.is_empty() && made.iter().all(|kinds| kinds[..] == order),
                "a creating bind puts the task, its first entry and the event in that order: {made:?}"
            );
            assert_eq!(
                puts_of(&puts, "begin_run"),
                [[RecordKind::TraceEntry]],
                "the run starts with one commit of its checkpoint"
            );
            assert_eq!(
                puts_of(&puts, "model_call"),
                [[RecordKind::Note]],
                "the turn commits its refusal's alert note alone"
            );
            assert_eq!(
                world.scopes(),
                scopes,
                "no handle puts a scope row while the record is armed"
            );
        }

        #[test]
        fn a_funded_model_turn_puts_no_scope() {
            let mut draws = Stream::new(tod_seed(), "the provider body of a funded turn");
            let body: Vec<u8> = (0..100).map(|_| draws.draw() as u8).collect();
            let world = World::funded("a_funded_model_turn_puts_no_scope");
            let (rig, kernel) = (&world.rig, world.kernel());
            let puts = Arc::new(Mutex::new(Vec::new()));
            let (kept, read) = (puts.clone(), world.commit_reader());
            let scopes = world.scopes();
            world
                .store
                .record_commits(move |transaction| kept.lock().unwrap().push(read(transaction)));
            let model = ModelVersion::new("model-1").unwrap();
            let rules = InstructionVersion::new("rules-1").unwrap();
            let policy = ModelPolicy::new(model, rules, b"the host's rules".to_vec(), 8);
            let no_limit = Cost::from_billionths(u64::MAX);
            let provider =
                ProviderPolicy::new(policy.model.clone(), policy.instructions.clone(), 64);
            let mut sweep = Sweep {
                world: &world,
                answers: Vec::new(),
            };
            for facts in [(false, false), (true, true)] {
                let task = world.task_in(rig.scope, world.home(), facts);
                let lease = sweep.run("claim", || kernel.claim(task));
                let lease = lease.expect("the task is claimable");
                let run = RunId::mint(rig.at(), u128::from(world.draw())).unwrap();
                let begun = sweep.run("begin_run", || kernel.begin_run(&lease, run, &[]));
                let checkpoint = begun.expect("the run begins");
                let Record::TraceEntry(stored) =
                    rig.row(&Key::TraceEntry(checkpoint)).into_record()
                else {
                    unreachable!("a trace entry under a trace entry key")
                };
                assert_eq!(
                    (stored.task, stored.run),
                    (task, run),
                    "begin_run answers the id of the checkpoint it stored"
                );
                let sends = rig.ports.model_access().calls().len();
                let outcome = sweep.run("model_call", || {
                    kernel.model_call(&lease, run, &policy, b"a turn", no_limit)
                });
                assert!(
                    matches!(outcome, Ok(ModelOutcome::Answered { .. })),
                    "{outcome:?}"
                );
                assert_eq!(rig.ports.model_access().calls().len(), sends + 1);
                let prompts = || {
                    let kinds = [TraceLabel::Input, TraceLabel::LateOutput].map(TraceLabel::kind);
                    let entries = rig.trace_entries().into_iter();
                    entries.filter(|entry| kinds.contains(&entry.kind)).count()
                };
                let (inputs, forwards) = (prompts(), rig.ports.model_access().forwards().len());
                let outcome = sweep.run("provider_call", || {
                    kernel.provider_call(&lease, run, &provider, &body, no_limit)
                });
                assert!(
                    matches!(outcome, Ok(ModelOutcome::Answered { .. })),
                    "{outcome:?}"
                );
                let logs = (
                    rig.ports.model_access().calls().len(),
                    rig.ports.model_access().forwards().len(),
                );
                assert_eq!(logs, (sends + 1, forwards + 1), "one forward and no call");
                assert_eq!(
                    prompts(),
                    inputs,
                    "a provider call adds no input and no late output"
                );
                assert_eq!(
                    world.facts(task),
                    facts,
                    "the run's start and its turn keep both facts"
                );
            }
            let recorded = world.store.ran().recorded;
            assert_eq!(
                recorded as u64,
                world.caller().commits(),
                "the record saw every commit of the kernel's handle"
            );
            let puts = puts.lock().unwrap();
            let scoped: Vec<&Commit> = puts
                .iter()
                .filter(|(_, kinds)| kinds.contains(&RecordKind::Scope))
                .collect();
            assert!(
                scoped.is_empty(),
                "no recorded commit puts a Scope: {scoped:?}"
            );
            assert_put_kinds(&puts, "the funded turns");
            assert_eq!(
                world.scopes(),
                scopes,
                "no handle puts a scope row while the record is armed"
            );
            for answer in &sweep.answers {
                let commits = match answer.verb {
                    "model_call" => 5,
                    "provider_call" => 4,
                    _ => 1,
                };
                assert_eq!(answer.commits, commits, "{} commits", answer.verb);
            }
            let entry = vec![RecordKind::TraceEntry];
            assert_eq!(
                puts_of(&puts, "begin_run"),
                [entry.clone(), entry.clone()],
                "each run starts with one commit of its checkpoint"
            );
            let (spend, guard) = (vec![RecordKind::Spend], Vec::new());
            let end = vec![RecordKind::Spend, RecordKind::TraceEntry];
            let turn = [&spend, &entry, &entry, &end, &guard].map(Clone::clone);
            assert_eq!(
                puts_of(&puts, "model_call"),
                [turn.clone(), turn].concat(),
                "each turn commits five times: a Spend, two TraceEntry, a Spend with a TraceEntry, the release guard"
            );
            let call = [&spend, &entry, &end, &guard].map(Clone::clone);
            assert_eq!(
                puts_of(&puts, "provider_call"),
                [call.clone(), call].concat(),
                "each provider call commits four times: a Spend, a TraceEntry, a Spend with a TraceEntry, the release guard"
            );
        }

        #[test]
        fn flagged_claim_is_not_served_to_another_project() {
            let world = World::new("flagged_claim_is_not_served_to_another_project");
            let (rig, kernel) = (&world.rig, world.kernel());
            let (observer, caller) = (world.observer(), world.caller());
            let (owner, reader) = (world.scope_id(), world.scope_id());
            let shared = CompartmentId::of(world.scope_id());
            let (own, theirs) = (CompartmentId::of(owner), CompartmentId::of(reader));
            let reads = [world.home(), own, theirs, shared];
            world.put_scope(rig.scope, None, &reads, true);
            world.put_scope(owner, Some(rig.scope), &reads, true);
            world.put_scope(reader, Some(rig.scope), &reads, true);
            let states = [ClaimState::Claimed, ClaimState::Disputed];
            let places = [
                ("apart", own, theirs),
                ("in one compartment", shared, shared),
            ];
            let mut rows = Vec::new();
            for state in states {
                rows.extend(places.map(|place| (state, place)));
            }
            world.stream.borrow_mut().shuffle(&mut rows);
            for (state, (what, claimed_at, reading_at)) in rows {
                let Key::Subject(subject) = world.subject_in(owner, claimed_at) else {
                    unreachable!("a subject key")
                };
                let flagged = world.twin_of(subject, owner, claimed_at, true, state);
                let twin = world.twin_of(subject, owner, claimed_at, false, state);
                let task = world.task_in(reader, reading_at, (false, false));
                let cited = world.note_in(reader, reading_at, vec![flagged.clone()]);
                let mut denied = [
                    flagged.clone(),
                    cited.clone(),
                    world.note_in(reader, reading_at, vec![cited]),
                    world.note_in(owner, claimed_at, vec![flagged]),
                ];
                world.stream.borrow_mut().shuffle(&mut denied);
                for key in denied {
                    let call = || kernel.read(task, &key);
                    assert_refused(observer, caller, &rig.destination, READ, call);
                }
                let note = world.note_in(reader, reading_at, vec![twin.clone()]);
                for key in [twin, note] {
                    let want = rig.row(&key).into_record();
                    assert_eq!(
                        kernel.read(task, &key),
                        Ok(want),
                        "{what}: the unflagged twin"
                    );
                    assert!(
                        !world.facts(task).0,
                        "{what}: the twin leaves exposed false"
                    );
                    assert_eq!(
                        world.facts(task).1,
                        claimed_at != reading_at,
                        "{what}: the compartment, not the scope, decides read_private"
                    );
                }
            }

            let flagged = world.claim_in(owner, own, true, ClaimState::Claimed);
            let event = world.event_in(&rig.source, EventStatus::Pending, None);
            let task = world.task_in(reader, theirs, (false, false));
            let blocked = world.note_in(reader, theirs, vec![event.clone(), flagged]);
            let call = || kernel.read(task, &blocked);
            assert_refused(observer, caller, &rig.destination, READ, call);
            assert_eq!(
                world.facts(task),
                (false, false),
                "a denial stores no gathered fact"
            );
            let control = world.note_in(reader, theirs, vec![event]);
            assert_eq!(
                kernel.read(task, &control),
                Ok(rig.row(&control).into_record())
            );
            assert_eq!(
                world.facts(task),
                (true, true),
                "the same prefix owes both facts"
            );

            let child = world.scope_id();
            world.put_scope(child, Some(owner), &reads, true);
            let mut kin = [
                ("a child of the claim's scope", child),
                ("the parent of the claim's scope", rig.scope),
            ];
            world.stream.borrow_mut().shuffle(&mut kin);
            for (what, scope) in kin {
                let state = states[world.stream.borrow_mut().index(states.len())];
                let Key::Subject(subject) = world.subject_in(owner, own) else {
                    unreachable!("a subject key")
                };
                let flagged = world.twin_of(subject, owner, own, true, state);
                let twin = world.twin_of(subject, owner, own, false, state);
                let task = world.task_in(scope, own, (false, false));
                for key in [flagged.clone(), world.note_in(scope, own, vec![flagged])] {
                    let call = || kernel.read(task, &key);
                    assert_refused(observer, caller, &rig.destination, READ, call);
                }
                assert_eq!(
                    kernel.read(task, &twin),
                    Ok(rig.row(&twin).into_record()),
                    "{what}: the unflagged twin"
                );
                assert_eq!(
                    world.facts(task),
                    (false, false),
                    "{what}: the twin stands in the reader's compartment"
                );
            }
        }

        #[test]
        fn completion_of_another_compartment_settles_no_wait() {
            let world = World::new("completion_of_another_compartment_settles_no_wait");
            let (rig, kernel) = (&world.rig, world.kernel());
            let (observer, caller) = (world.observer(), world.caller());
            let mirror = SourceId::new("mirror").unwrap();
            let at = rig.at();
            let cursor =
                SourceCursor::new(mirror.clone(), STALE_AFTER_MS, rig.scope, world.far(), at);
            rig.put(Record::SourceCursor(cursor));
            let lease = rig.leased_task(&format!("goal-{}", world.draw()));
            let take = |source: &SourceId, correlation: CorrelationId| -> EventId {
                let key = DeliveryKey::new(&format!("done-{}", world.draw())).unwrap();
                let kind = EventKind::new("build").unwrap();
                let arrival = Arrival::new(key, kind, vec![], b"done".to_vec());
                rig.ports
                    .intake()
                    .push(source, arrival.with_correlation_id(correlation));
                let [event] = kernel.intake(source, 8).unwrap().stored[..] else {
                    panic!("intake stores one event")
                };
                event
            };
            let pair = |correlation: CorrelationId| {
                let foreign = take(&mirror, correlation);
                rig.ports
                    .clock()
                    .advance(world.stream.borrow_mut().between(1, 50));
                let home = take(&rig.source, correlation);
                assert!(foreign < home, "the foreign event sorts first");
                let stored = rig.event(foreign);
                let placed = (stored.correlation_id, stored.scope, stored.compartment);
                assert_eq!(placed, (Some(correlation), rig.scope, world.far()));
                (foreign, home)
            };
            let unmatched = |correlation: CorrelationId, foreign: EventId| {
                let before = world.state();
                assert_eq!(
                    kernel.bind(foreign),
                    Ok(None),
                    "the foreign event binds to no task"
                );
                assert_eq!(
                    world.state(),
                    before,
                    "the bind commits nothing and asks no destination"
                );
                let call = || kernel.settle_wait(correlation, Settlement::Completion(foreign));
                assert_refused(
                    observer,
                    caller,
                    &rig.destination,
                    KernelError::NotCorrelated,
                    call,
                );
            };
            let open = rig.correlation();
            let deadline = at.as_millis() + 60_000;
            assert_eq!(
                kernel.register_wait(&lease, wait_on(open, deadline)),
                Ok(WaitState::Open)
            );
            let (foreign, home) = pair(open);
            unmatched(open, foreign);
            let mut bound = rig.event(foreign);
            bound.id = EventId::mint(at, rig.draw()).unwrap();
            let key = DeliveryKey::new(&format!("bound-{}", world.draw())).unwrap();
            bound.delivery_id = tod_core::records::DeliveryId::new(mirror.clone(), key);
            bound.task = Some(world.clean_task());
            rig.put(Record::Event(bound.clone()));
            let before = world.state();
            assert_eq!(
                kernel.bind(bound.id),
                Ok(bound.task),
                "bind reports the stored task"
            );
            assert_eq!(
                world.state(),
                before,
                "reporting the binding moves nothing and asks no destination"
            );
            let copy = |correlation: CorrelationId| {
                let mut own = rig.event(foreign);
                own.id = EventId::mint(at, rig.draw()).unwrap();
                let key = DeliveryKey::new(&format!("own-{}", world.draw())).unwrap();
                own.delivery_id = tod_core::records::DeliveryId::new(mirror.clone(), key);
                (own.correlation_id, own.task) = (Some(correlation), Some(lease.task));
                rig.put(Record::Event(own.clone()));
                own.id
            };
            let own_open = copy(open);
            let offer = |id: EventId| {
                let call = || kernel.settle_wait(open, Settlement::Completion(id));
                assert_refused(
                    observer,
                    caller,
                    &rig.destination,
                    KernelError::NotCorrelated,
                    call,
                );
            };
            offer(own_open);
            let call = || kernel.settle_wait(open, Settlement::Completion(bound.id));
            let not_correlated = KernelError::NotCorrelated;
            assert_refused(observer, caller, &rig.destination, not_correlated, call);
            let settled = kernel.settle_wait(open, Settlement::Completion(home));
            assert_eq!(settled, Ok(SettleOutcome::Settled));
            assert_eq!(rig.wait(open).state, WaitState::Completed);
            unmatched(open, foreign);
            offer(own_open);

            let beside = rig.correlation();
            let (later, home) = pair(beside);
            let own_beside = copy(beside);
            assert!(own_beside < home, "the own-task foreign event sorts first");
            let registered = kernel.register_wait(&lease, wait_on(beside, deadline));
            assert_eq!(
                registered,
                Ok(WaitState::Completed),
                "the home completion settles it"
            );
            let handled = rig.event(home);
            assert_eq!(
                (handled.status, handled.task),
                (EventStatus::Handled, Some(lease.task))
            );
            for id in [foreign, later] {
                let left = rig.event(id);
                assert_eq!(
                    (left.status, left.task),
                    (EventStatus::Pending, None),
                    "{id:?}"
                );
            }
            for id in [own_open, own_beside] {
                let left = rig.event(id);
                assert_eq!(
                    (left.status, left.task),
                    (EventStatus::Pending, Some(lease.task)),
                    "{id:?} keeps its binding"
                );
            }

            let late = rig.correlation();
            let stray = take(&mirror, late);
            let near = observer.now().unwrap().as_millis() + 100;
            let step = Step::new(vec![], vec![wait_on(late, near)], vec![], StepEnd::Continue);
            assert_eq!(kernel.commit_step(&lease, step), Ok(()));
            assert_eq!(
                rig.wait(late).state,
                WaitState::Open,
                "the step's wait stays open"
            );
            observer.advance(200);
            let before = world.state();
            let limit = tod_core::ports::record_store::PageLimit::new(8).unwrap();
            let work = kernel.next_work(limit).expect("the poll answers");
            let offered = work.due.iter().find(|due| due.correlation_id == late);
            let offer = offered.map(|due| due.offer);
            assert_eq!(
                offer,
                Some(Settlement::Timeout),
                "the poll passes over the foreign event"
            );
            assert_eq!(world.state(), before, "the poll writes nothing");
            let pending = [foreign, later, bound.id, own_open, own_beside, stray].len();
            let health = kernel.intake_health(&mirror).map(|health| health.pending);
            assert_eq!(
                health,
                Ok(pending),
                "intake health counts every foreign event"
            );

            use tod_core::ports::record_store::Versioned;
            let (apart, child) = rig.leased_apart();
            let own = CompartmentId::of(child);
            let (owner, _) = rig.task(apart.task);
            assert_eq!((owner.scope, owner.compartment), (child, world.home()));
            assert_ne!(
                own,
                world.home(),
                "the task's compartment and its scope's own"
            );
            let branch = SourceId::new("branch").unwrap();
            let cursor = SourceCursor::new(branch.clone(), STALE_AFTER_MS, child, own, at);
            rig.put(Record::SourceCursor(cursor));
            let split = rig.correlation();
            let scoped = take(&branch, split);
            rig.ports
                .clock()
                .advance(world.stream.borrow_mut().between(1, 50));
            let homed = take(&rig.source, split);
            assert!(
                scoped < homed,
                "the event of the scope's own compartment sorts first"
            );
            let rows = [scoped, homed].map(|id| rig.row(&Key::Event(id)));
            let (left, mut taken) = (rig.event(scoped), rig.event(homed));
            assert_eq!((left.scope, left.compartment), (child, own));
            assert_eq!((taken.scope, taken.compartment), (rig.scope, world.home()));
            for event in [&left, &taken] {
                let stored = (event.correlation_id, event.status, event.task);
                assert_eq!(stored, (Some(split), EventStatus::Pending, None));
            }
            let (before, commits, log) = world.state();
            let task_row = rig.row(&Key::Task(apart.task));
            let request = wait_on(split, deadline);
            let (trigger, rule, due) = (request.trigger, request.cancel_rule, request.deadline);
            let now = observer.now().unwrap();
            assert_eq!(
                kernel.register_wait(&apart, request),
                Ok(WaitState::Completed),
                "the completion of the task's compartment settles the wait"
            );
            (taken.status, taken.task) = (EventStatus::Handled, Some(apart.task));
            assert_eq!(
                rig.row(&Key::Event(homed)),
                Versioned::new(Record::Event(taken), rows[1].version() + 1),
                "the home completion's row: handled, bound, each other field as stored"
            );
            assert_eq!(
                rig.row(&Key::Event(scoped)),
                rows[0],
                "the event of the scope's own compartment keeps its row: pending, unbound"
            );
            let mut want = tod_core::records::Wait::new(
                split,
                apart.task,
                trigger,
                due,
                rule,
                child,
                world.home(),
                now,
            );
            want.state = WaitState::Completed;
            assert_eq!(
                rig.row(&Key::Wait(split)),
                Versioned::new(Record::Wait(want), 1),
                "the wait's row stands in the task's compartment"
            );
            assert_eq!(
                rig.row(&Key::Task(apart.task)),
                Versioned::new(task_row.record().clone(), task_row.version() + 1),
                "the registration puts the task's row as it read it"
            );
            let (after, committed, called) = world.state();
            let put = [Key::Event(homed), Key::Wait(split), Key::Task(apart.task)];
            let rest = |rows: Vec<Versioned>| -> Vec<Versioned> {
                let kept = |row: &Versioned| !put.contains(&row.record().key());
                rows.into_iter().filter(kept).collect()
            };
            assert_eq!(
                rest(after),
                rest(before),
                "the registration puts the wait, the home completion and the task's row alone"
            );
            assert_eq!(committed, commits + 1, "the registration is one commit");
            assert_eq!(called, log, "the registration asks no destination");

            let annex = SourceId::new("annex").unwrap();
            let cursor =
                SourceCursor::new(annex.clone(), STALE_AFTER_MS, rig.scope, world.far(), at);
            rig.put(Record::SourceCursor(cursor));
            let goal = arrival(&format!("goal-{}", world.draw()));
            rig.ports.intake().push(&annex, goal);
            let [goal] = kernel.intake(&annex, 8).unwrap().stored[..] else {
                panic!("intake stores one event")
            };
            let asked = rig.event(goal);
            assert_eq!(
                (asked.scope, asked.compartment, asked.correlation_id),
                (rig.scope, world.far(), None),
                "the goal event stands in its source's compartment"
            );
            assert_ne!(
                asked.compartment,
                CompartmentId::of(asked.scope),
                "the source's compartment and its scope's own"
            );
            let now = observer.now().unwrap();
            let made = kernel
                .bind(goal)
                .unwrap()
                .expect("a task of the goal event");
            let mut new = Task::new(made, Serves::Goal, asked.scope, asked.compartment, now);
            new.exposed = true;
            assert_eq!(
                rig.row(&Key::Task(made)),
                Versioned::new(Record::Task(new), 1),
                "the task that bind creates stands in its event's scope and compartment"
            );
            let held = kernel.claim(made).unwrap();
            let early = rig.correlation();
            let done = take(&annex, early);
            let stored = rig.row(&Key::Event(done));
            let mut completion = rig.event(done);
            assert_eq!(
                (completion.scope, completion.compartment),
                (asked.scope, asked.compartment),
                "the completion stands where the goal event stands"
            );
            let unhandled = (
                completion.correlation_id,
                completion.status,
                completion.task,
            );
            assert_eq!(unhandled, (Some(early), EventStatus::Pending, None));
            let request = wait_on(early, deadline);
            let (trigger, rule, due) = (request.trigger, request.cancel_rule, request.deadline);
            let now = observer.now().unwrap();
            assert_eq!(
                kernel.register_wait(&held, request),
                Ok(WaitState::Completed),
                "the completion taken in through the task's source settles the wait"
            );
            (completion.status, completion.task) = (EventStatus::Handled, Some(made));
            assert_eq!(
                rig.row(&Key::Event(done)),
                Versioned::new(Record::Event(completion), stored.version() + 1),
                "the completion's row: handled, bound, each other field as stored"
            );
            let mut want = tod_core::records::Wait::new(
                early,
                made,
                trigger,
                due,
                rule,
                asked.scope,
                asked.compartment,
                now,
            );
            want.state = WaitState::Completed;
            assert_eq!(
                rig.row(&Key::Wait(early)),
                Versioned::new(Record::Wait(want), 1),
                "the wait's row stands in the bound task's compartment"
            );
        }
    }
}
