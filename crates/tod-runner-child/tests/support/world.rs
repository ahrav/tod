//! The wired acceptance cases share the core's in-memory store, sandbox and model adapters, a worker over
//! `ChildRunner` whose peer is this test binary under a role, and a bare driver that plays the same task script
//! in process with the kernel calls the relay's tables name.
//!
//! The including test file mounts `peer.rs` as `crate::peer` and this file as `crate::world`; its role map
//! uses `world::role` as its fallback.

#[path = "../../../tod-kernel/tests/support/script.rs"]
pub mod script;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use tod_core::port_error::PortError;
use tod_core::ports::intake::Arrival;
use tod_core::ports::model_access::{ModelAccess, ModelAnswer, ModelError, ModelRequest};
use tod_core::ports::record_store::{
    CommitError, DueIndex, Expect, InMemoryRecordStore, IndexEntry, PageLimit, PendingSummary,
    Record, RecordKind, RecordStore, Transaction, Versioned,
};
use tod_core::ports::runner::{PeerMove, ScriptedPeer};
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::{
    Authority, Budget, CancelRule, CompartmentId, ContentHash, CorrelationId, Cost, DeliveryId,
    DeliveryKey, DestinationId, EffectKind, Event, EventId, EventKind, EventStatus,
    InstructionVersion, Key, ModelVersion, Operation, OperationId, OperationState, RunId, Scope,
    ScopeId, SourceCursor, SourceId, Statement, Task, TaskId, TaskState, Timestamp, Trigger, Wait,
    WaitState, WorkerId, encode,
};
use tod_core::run::{MAX_FRAME_BODY_LEN, RunRefusal, RunReply, RunRequest};
use tod_core::verbs::{
    CallKind, EffectRequest, Lease, ModelOutcome, ModelPolicy, ProviderPolicy, Question,
    Settlement, StepEnd, ToolRequest, call_note_id,
};
use tod_kernel::{EndCause, Kernel, KernelError, PassKind, RequestKind, RunLimits, Worker};
use tod_runner_child::ChildRunner;

use crate::peer::{self, Draws, Hook, Part};
use script::{Role, Step};

pub const START: u64 = 1_000_000;
const STALE_AFTER_MS: u64 = 10_000;
/// The scope's spend cap, in billionths.
const CAP: u64 = 1 << 50;
/// The store clock advances by `GAP_MS` after the task parks and before the driver pushes the arrivals that
/// satisfy its waits.
pub const GAP_MS: u64 = 1_000;
pub const PROGRESS_GUARD: Duration = Duration::from_secs(20);
pub const PACE: Duration = Duration::from_millis(1);
pub const TASK_ROLE: &str = "task";
const KILL_ROLE: &str = "task-kill-";
/// A planning wake's effect step follows the wake context, the read of the task and the model call, so its
/// payload draws on three replies in every run.
const EFFECT_AT: usize = 3;

pub fn tracker() -> DestinationId {
    DestinationId::new("tracker").expect("a valid destination")
}

pub fn comment() -> EffectKind {
    EffectKind::new("comment").expect("a valid effect kind")
}

/// Runs with the same seed produce identical effect payloads.
pub fn effect_payload(seed: u64) -> Vec<u8> {
    script::payload(seed, EFFECT_AT)
}

pub fn effect(seed: u64) -> EffectRequest {
    EffectRequest::new(comment(), tracker(), effect_payload(seed))
}

/// The seed alone determines the wake count and every byte the task script appends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shape {
    pub wakes: u8,
    pub model: Vec<u8>,
    pub tool: Vec<u8>,
    pub question: String,
    pub result: Vec<u8>,
    pub answer: Vec<u8>,
}

impl Shape {
    pub fn of(seed: u64) -> Self {
        let mut draws = Draws::new(seed ^ 0x7769_7265_6400_0000);
        let wakes = if draws.next().is_multiple_of(2) { 2 } else { 3 };
        let len = draws.within(1, 96);
        let model = draws.bytes(len);
        let len = draws.within(0, 48);
        let mut tool = vec![tod_core::ports::sandbox::COMMAND_V1];
        tool.extend(draws.bytes(len));
        let words = draws.within(1, 6);
        let question = format!("question {words} of the script");
        let len = draws.within(1, 64);
        let result = draws.bytes(len);
        let len = draws.within(1, 64);
        let answer = draws.bytes(len);
        Self {
            wakes,
            model,
            tool,
            question,
            result,
            answer,
        }
    }
}

/// The task script, which acts from the wake context and its reads alone. It reads the tool's call note of each
/// wait of the context, so a wait whose note is stored is the tool's and every other wait is the question's. A
/// planning wake asks the read, the model call and the effect, then the tool call and the question that no
/// open or completed wait answers, and parks; the wake that finds both answered and no wait open finishes.
pub struct TaskPeer {
    seed: u64,
    shape: Shape,
    context: Option<RunReply>,
    waits: Vec<Wait>,
    tools: Vec<bool>,
    inner: Option<Box<dyn ScriptedPeer>>,
    said: Vec<u8>,
}

impl TaskPeer {
    pub fn new(seed: u64) -> Self {
        Self {
            seed,
            shape: Shape::of(seed),
            context: None,
            waits: Vec::new(),
            tools: Vec::new(),
            inner: None,
            said: Vec::new(),
        }
    }

    /// The request of the tool's call note of the next unread wait.
    fn classify(&self) -> Option<PeerMove> {
        let wait = self.waits.get(self.tools.len())?;
        let note = call_note_id(CallKind::Tool, wait.correlation_id, wait.created_at)
            .expect("a call note id inside the id range");
        Some(PeerMove::Ask(RunRequest::Read(Key::Note(note))))
    }

    fn steps(&self, task: TaskId) -> Vec<Step> {
        let answered = |tool: bool| {
            self.waits.iter().zip(&self.tools).any(|(wait, &is_tool)| {
                is_tool == tool && matches!(wait.state, WaitState::Open | WaitState::Completed)
            })
        };
        let open = self.waits.iter().any(|wait| wait.state == WaitState::Open);
        let (tool, question) = (answered(true), answered(false));
        let mut steps = vec![
            Step::Ask(RunRequest::WakeContext),
            Step::Ask(RunRequest::Read(Key::Task(task))),
        ];
        if tool && question && !open {
            steps.push(Step::Handle(StepEnd::Finish));
            return steps;
        }
        steps.push(Step::Ask(RunRequest::ModelCall(self.shape.model.clone())));
        steps.push(Step::Effect {
            kind: comment(),
            destination: tracker(),
        });
        if !tool {
            let request = ToolRequest::new(self.shape.tool.clone());
            steps.push(Step::Ask(RunRequest::RunTool(request)));
        }
        if !question && (self.shape.wakes == 2 || (tool && !open)) {
            let text = Statement::new(&self.shape.question).expect("a valid statement");
            steps.push(Step::Ask(RunRequest::AskPerson(Question::new(text))));
        }
        steps.push(Step::Handle(StepEnd::Park));
        steps
    }

    /// The role's first step asks the wake context, which the peer already holds, so the role takes that reply.
    fn delegate(&mut self) -> PeerMove {
        let Some(RunReply::WakeContext(context)) = self.context.clone() else {
            return PeerMove::Exit;
        };
        let role = Role::once(self.steps(context.task.id));
        let mut inner = script::peer(role, self.seed);
        let _context = inner.next(None);
        let next = inner.next(self.context.as_ref());
        self.inner = Some(inner);
        next
    }
}

impl ScriptedPeer for TaskPeer {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        if let Some(RunReply::Model(bytes)) = reply {
            self.said.clone_from(bytes);
        }
        if let Some(inner) = &mut self.inner {
            return carrying(inner.next(reply), &self.said);
        }
        match (&self.context, reply) {
            (None, None) => return PeerMove::Ask(RunRequest::WakeContext),
            (None, Some(RunReply::WakeContext(context))) => {
                self.waits = context.waits.clone();
                self.context = reply.cloned();
            }
            (None, Some(_)) => return PeerMove::Exit,
            (Some(_), read) => {
                let tool = matches!(read, Some(RunReply::Record(Record::Note(_))));
                self.tools.push(tool);
            }
        }
        self.classify().unwrap_or_else(|| self.delegate())
    }
}

fn carrying(step: PeerMove, said: &[u8]) -> PeerMove {
    match step {
        PeerMove::Ask(RunRequest::RequestEffect(effect)) => {
            let payload = [&effect.payload[..], said].concat();
            let effect = EffectRequest::new(effect.kind, effect.destination, payload);
            PeerMove::Ask(RunRequest::RequestEffect(effect))
        }
        other => other,
    }
}

/// The world's roles: `task` plays the task script, and `task-kill-<k>` plays it and ends itself with signal 9
/// behind reply `k`, or before its first request where `k` is 0.
pub fn role(role: &str, seed: u64) -> Option<Part> {
    if role == TASK_ROLE {
        return Some(Part::script(TaskPeer::new(seed)));
    }
    let site: u64 = role.strip_prefix(KILL_ROLE)?.parse().ok()?;
    if site == 0 {
        return Some(Part::Host(Box::new(peer::kill9_self)));
    }
    let hook: Hook = Box::new(move |replies, _| {
        if replies == site {
            peer::kill9_self();
        }
    });
    Some(Part::Script(Box::new(TaskPeer::new(seed)), hook))
}

pub fn kill_role(site: u64) -> String {
    format!("{KILL_ROLE}{site}")
}

/// A record store over a worker's handle that counts its applied commits and its indexed reads. `scan` panics,
/// so a kernel verb that scans fails its case.
pub struct Counted {
    inner: InMemoryRecordStore,
    commits: AtomicU64,
    indexed: AtomicU64,
}

impl Counted {
    pub fn over(inner: InMemoryRecordStore) -> Arc<Self> {
        Arc::new(Self {
            inner,
            commits: AtomicU64::new(0),
            indexed: AtomicU64::new(0),
        })
    }

    pub fn commits(&self) -> u64 {
        self.commits.load(Ordering::SeqCst)
    }

    pub fn indexed_reads(&self) -> u64 {
        self.indexed.load(Ordering::SeqCst)
    }

    fn read<T>(&self, answer: T) -> T {
        self.indexed.fetch_add(1, Ordering::SeqCst);
        answer
    }
}

impl RecordStore for Counted {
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
        panic!("a kernel verb scans {kind:?}")
    }

    fn event_by_delivery(&self, delivery: &DeliveryId) -> Result<Option<Versioned>, PortError> {
        self.read(self.inner.event_by_delivery(delivery))
    }

    fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
        self.read(self.inner.pending_event_summary(source))
    }

    fn pending_events_by_correlation(
        &self,
        correlation: CorrelationId,
        after: Option<EventId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.read(
            self.inner
                .pending_events_by_correlation(correlation, after, limit),
        )
    }

    fn open_waits_of_task(
        &self,
        task: TaskId,
        after: Option<CorrelationId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.read(self.inner.open_waits_of_task(task, after, limit))
    }

    fn records_with(
        &self,
        entry: &IndexEntry,
        after: Option<&Key>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.read(self.inner.records_with(entry, after, limit))
    }

    fn records_due(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.read(self.inner.records_due(index, through, after, limit))
    }

    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        let committed = self.inner.commit(transaction);
        if committed.is_ok() {
            self.commits.fetch_add(1, Ordering::SeqCst);
        }
        committed
    }
}

pub struct Returned {
    inner: Arc<dyn ModelAccess>,
    task: Mutex<Option<String>>,
    outputs: Mutex<Vec<(Option<String>, Vec<u8>)>>,
}

impl Returned {
    fn in_run_of(&self, label: &str) {
        let mut task = self.task.lock().unwrap_or_else(PoisonError::into_inner);
        *task = Some(label.to_owned());
    }

    fn outputs(&self, label: &str) -> Vec<Vec<u8>> {
        let outputs = self.outputs.lock().unwrap_or_else(PoisonError::into_inner);
        let of_task = outputs
            .iter()
            .filter(|(task, _)| task.as_deref() == Some(label));
        of_task.map(|(_, output)| output.clone()).collect()
    }
}

impl ModelAccess for Returned {
    fn submit(
        &self,
        correlation: CorrelationId,
        request: &[u8],
    ) -> Result<tod_core::ports::model_access::Submitted, PortError> {
        self.inner.submit(correlation, request)
    }

    fn quote(&self, model: &ModelVersion, prompt_len: u64, max_output: u32) -> Cost {
        self.inner.quote(model, prompt_len, max_output)
    }

    fn call(
        &self,
        correlation: CorrelationId,
        request: &ModelRequest<'_>,
    ) -> Result<ModelAnswer, ModelError> {
        let returned = self.inner.call(correlation, request);
        if let Ok(answer) = &returned {
            let task = self.task.lock().unwrap_or_else(PoisonError::into_inner);
            let mut outputs = self.outputs.lock().unwrap_or_else(PoisonError::into_inner);
            outputs.push((task.clone(), answer.output.clone()));
        }
        returned
    }

    fn forward(
        &self,
        correlation: CorrelationId,
        request: &tod_core::ports::model_access::ProviderRequest<'_>,
    ) -> Result<ModelAnswer, ModelError> {
        let returned = self.inner.forward(correlation, request);
        if let Ok(answer) = &returned {
            let task = self.task.lock().unwrap_or_else(PoisonError::into_inner);
            let mut outputs = self.outputs.lock().unwrap_or_else(PoisonError::into_inner);
            outputs.push((task.clone(), answer.output.clone()));
        }
        returned
    }
}

/// One world of one seed: a scope that reads its own compartment and publishes to `tracker`, one source, the
/// tasks that the goal arrivals of `labels` made, and the in-memory adapters every worker of the world shares.
/// `ports` is the family's first worker; its record store is the observer handle that no kernel runs over.
pub struct World {
    pub seed: u64,
    pub shape: Shape,
    pub ports: InMemoryPorts,
    pub scope: ScopeId,
    pub source: SourceId,
    pub policy: ModelPolicy,
    pub provider: Option<ProviderPolicy>,
    pub tasks: Vec<(String, TaskId)>,
    pub store: Arc<Counted>,
    pub model: Arc<Returned>,
    host: InMemoryPorts,
    delivered: BTreeSet<CorrelationId>,
    /// Each task's store time at its creation and at the pass that saw it `Done`.
    pub times: BTreeMap<String, (u64, Option<u64>)>,
}

impl World {
    pub fn new(seed: u64, labels: &[String]) -> Self {
        let ports = InMemoryPorts::new(seed);
        let at = Timestamp::from_millis(START);
        ports.record_store().set(at);
        ports.clock().set(at);
        let scope = ScopeId::mint(at, 1).expect("a time inside the id range");
        let compartment = CompartmentId::of(scope);
        let authority = Authority::empty()
            .with_read(compartment)
            .with_publish(tracker());
        let budget = Budget::capped_at(Cost::from_billionths(CAP));
        let source = SourceId::new("ci").expect("a valid source");
        let cursor = SourceCursor::new(source.clone(), STALE_AFTER_MS, scope, compartment, at);
        let rows = Transaction::new()
            .put(
                Record::Scope(Scope::new(scope, authority, budget, compartment, at)),
                Expect::Absent,
            )
            .put(Record::SourceCursor(cursor), Expect::Absent);
        assert_eq!(
            ports.record_store().commit(rows),
            Ok(()),
            "the fixture rows"
        );
        let none = ports.ports().blob_store.put(compartment, b"");
        assert_eq!(none, Ok(ContentHash::of(b"")), "the blob of no bytes");
        let setup = ports.worker();
        setup.clock().set(at);
        let worker = WorkerId::mint(at, 2).expect("a time inside the id range");
        let kernel = Kernel::new(setup.ports(), worker);
        let mut tasks = Vec::new();
        let mut times = BTreeMap::new();
        for label in labels {
            let kind = EventKind::new("build").expect("a valid kind");
            let key = DeliveryKey::new(label).expect("a valid key");
            let arrival = Arrival::new(key, kind, vec![], label.clone().into_bytes());
            ports.intake().push(&source, arrival);
            let outcome = kernel
                .intake(&source, 8)
                .expect("the goal arrival's intake");
            let [event] = outcome.stored[..] else {
                panic!("intake stored {:?} for one arrival", outcome.stored);
            };
            let task = kernel.bind(event).expect("a bind").expect("a new task");
            tasks.push((label.clone(), task));
            times.insert(label.clone(), (START, None));
        }
        let host = ports.worker();
        host.clock().set(at);
        let store = Counted::over(ports.record_store().worker());
        let returned = Arc::new(Returned {
            inner: host.ports().model_access,
            task: Mutex::new(None),
            outputs: Mutex::new(Vec::new()),
        });
        let model = ModelVersion::new("model-1").expect("a valid model");
        let rules = InstructionVersion::new("rules-1").expect("a valid version");
        let policy = ModelPolicy::new(model, rules, b"the host's rules".to_vec(), 16);
        Self {
            seed,
            shape: Shape::of(seed),
            ports,
            scope,
            source,
            policy,
            provider: None,
            tasks,
            store,
            model: returned,
            host,
            delivered: BTreeSet::new(),
            times,
        }
    }

    /// The ports of the world's one host: the counting store over a handle of its own.
    pub fn host_ports(&self) -> tod_core::ports::wiring::Ports {
        let mut ports = self.host.ports();
        ports.record_store = self.store.clone();
        ports.model_access = self.model.clone();
        ports
    }

    fn with_policy(&self, worker: Worker) -> Worker {
        let wait_budget = Cost::from_billionths(0);
        match self.provider.clone() {
            Some(provider) => worker.with_provider(provider, wait_budget),
            None => worker.with_model(self.policy.clone(), wait_budget),
        }
    }

    pub fn observer(&self) -> &InMemoryRecordStore {
        self.ports.record_store()
    }

    pub fn now(&self) -> u64 {
        self.observer()
            .now()
            .expect("the store's clock")
            .as_millis()
    }

    pub fn label(&self, task: TaskId) -> &str {
        let found = self.tasks.iter().find(|(_, id)| *id == task);
        &found.expect("a task of the world").0
    }

    pub fn task(&self, task: TaskId) -> Task {
        match self.row(&Key::Task(task)) {
            Some(Record::Task(task)) => task,
            other => panic!("{other:?} under a task key"),
        }
    }

    pub fn row(&self, key: &Key) -> Option<Record> {
        let row = self.observer().get(key).expect("the observer's read");
        row.map(Versioned::into_record)
    }

    /// The lines of a checkpoint entry with each line's id left out: the kind word and the state name, in the
    /// checkpoint's order. Each contiguous run of closed wait lines sorts lexicographically; all other lines
    /// retain their checkpoint positions. Checkpoints that differ only in line ids produce the same text.
    fn checkpoint_lines(&self, entry: &tod_core::records::TraceEntry) -> (String, String) {
        let text = String::from_utf8(self.payload(entry)).expect("text");
        let lines = text.lines().map(|line| {
            let words: Vec<&str> = line.split(' ').collect();
            format!(
                "{} {}",
                words.first().unwrap_or(&""),
                words.last().unwrap_or(&"")
            )
        });
        let mut lines: Vec<String> = lines.collect();
        let ordered = lines.join("; ");
        let closed = |line: &String| line.starts_with("wait ") && line != "wait Open";
        let mut at = 0;
        while at < lines.len() {
            let end = at + lines[at..].iter().take_while(|line| closed(line)).count();
            lines[at..end].sort_unstable();
            at = end.max(at + 1);
        }
        (ordered, lines.join("; "))
    }

    pub fn payload(&self, entry: &tod_core::records::TraceEntry) -> Vec<u8> {
        let tod_core::records::PayloadRef::Stored(hash) = entry.payload_ref else {
            panic!("the trace entry {entry:?} holds its payload outside the blob store");
        };
        let blobs = self.ports.ports().blob_store;
        let bytes = blobs
            .get(entry.compartment, &hash)
            .expect("the blob store reads");
        bytes.expect("the entry's payload stands")
    }

    fn put(&self, record: Record) {
        let store = self.observer();
        let stored = store.get(&record.key()).expect("the observer's read");
        let expect = stored.map_or(Expect::Absent, |row| Expect::Version(row.version()));
        let put = Transaction::new().put(record, expect);
        assert_eq!(store.commit(put), Ok(()), "the fixture's put");
    }

    pub fn fill_frame(&self, task: TaskId) -> (usize, Wait) {
        let stored = |record: &Record| encode(record).expect("a row the store takes").len();
        let row = self.task(task);
        let at = Timestamp::from_millis(START);
        let kind = EffectKind::new("wide").expect("a valid effect kind");
        let id = OperationId::derive(row.compartment, task, row.serves, &kind, &tracker());
        let hash = ContentHash::of(b"wide");
        let mut operation =
            Operation::new(id, task, hash, tracker(), row.scope, row.compartment, at);
        operation.state = OperationState::Confirmed;
        let operation = Record::Operation(operation);
        let mut sum = stored(&Record::Task(row.clone())) + stored(&operation);
        self.put(operation);
        let wait = |n: usize, extra: usize| {
            let id = CorrelationId::mint(Timestamp::from_millis(2), n as u128);
            let deadline = match extra {
                0 => START + 600_000,
                more => 1 << (14 + 7 * more),
            };
            let mut wait = Wait::new(
                id.expect("a time inside the id range"),
                task,
                Trigger::CompletionEvent,
                Timestamp::from_millis(deadline),
                CancelRule::WithTask,
                row.scope,
                row.compartment,
                at,
            );
            wait.state = WaitState::Cancelled;
            wait
        };
        let short = stored(&Record::Wait(wait(0, 0)));
        assert_eq!(stored(&Record::Wait(wait(0, 7))), short + 7);
        let room = MAX_FRAME_BODY_LEN - sum;
        let (count, mut rest) = (room / short, room % short);
        assert!(
            rest < 7 * (count - 1),
            "the padding leaves the last wait short"
        );
        let mut last = None;
        for n in 0..count {
            let extra = rest.min(7);
            rest -= extra;
            let wait = wait(n, extra);
            sum += stored(&Record::Wait(wait.clone()));
            self.put(Record::Wait(wait.clone()));
            last = Some(wait);
        }
        assert_eq!(sum, MAX_FRAME_BODY_LEN, "the stored rows fill the bound");
        (count, last.expect("a stored wait"))
    }

    pub fn lengthen(&self, mut wait: Wait) {
        let stored = |wait: &Wait| encode(&Record::Wait(wait.clone())).expect("a wait").len();
        let short = stored(&wait);
        wait.deadline = Timestamp::from_millis(1 << 21);
        assert_eq!(stored(&wait), short + 1, "one byte more");
        self.put(Record::Wait(wait));
    }

    pub fn keys(&self) -> Vec<Key> {
        let kinds = RecordKind::ALL.into_iter();
        let rows = kinds.flat_map(|kind| self.observer().scan(kind).expect("the observer's scan"));
        rows.map(|row| row.record().key()).collect()
    }

    /// `context_keys` starts with `Key::Task(task)`, then lists keys for the task's same-compartment operations,
    /// same-compartment waits and `Pending` events, each kind in key order.
    pub fn context_keys(&self, task: TaskId) -> Vec<Key> {
        let home = self.task(task).compartment;
        let part = |kind: RecordKind, of_task: &dyn Fn(&Record) -> bool| {
            let rows = self.rows(kind).into_iter().filter(|row| of_task(row));
            let mut keys: Vec<Key> = rows.map(|row| row.key()).collect();
            keys.sort_unstable();
            keys
        };
        let operations = part(
            RecordKind::Operation,
            &|row| matches!(row, Record::Operation(held) if held.task == task && held.compartment == home),
        );
        let waits = part(
            RecordKind::Wait,
            &|row| matches!(row, Record::Wait(held) if held.task == task && held.compartment == home),
        );
        let events = part(RecordKind::Event, &|row| {
            matches!(row, Record::Event(held)
                if held.task == Some(task) && held.status == EventStatus::Pending)
        });
        [vec![Key::Task(task)], operations, waits, events].concat()
    }

    pub fn handled_event(&self, task: TaskId) -> Key {
        let row = self.task(task);
        let at = Timestamp::from_millis(START);
        let id = EventId::mint(at, 0x68_616e_646c).expect("a time inside the id range");
        let key = DeliveryKey::new("handled").expect("a valid key");
        let delivery = DeliveryId::new(self.source.clone(), key);
        let kind = EventKind::new("build").expect("a valid kind");
        let hash = ContentHash::of(b"handled");
        let mut event = Event::new(id, delivery, kind, hash, row.scope, row.compartment, at);
        event.task = Some(task);
        event.status = EventStatus::Handled;
        self.put(Record::Event(event));
        Key::Event(id)
    }

    pub fn mix(&self, task: TaskId) -> (Vec<Key>, Vec<Key>) {
        let row = self.task(task);
        let at = Timestamp::from_millis(START);
        let operation = |n: u32| {
            let kind = EffectKind::new(&format!("mixed-{n}")).expect("a valid effect kind");
            let id = OperationId::derive(row.compartment, task, row.serves, &kind, &tracker());
            let hash = ContentHash::of(kind.as_str().as_bytes());
            let (scope, home) = (row.scope, row.compartment);
            let mut operation = Operation::new(id, task, hash, tracker(), scope, home, at);
            operation.state = OperationState::Confirmed;
            operation
        };
        let (first, second) = (operation(0), operation(1));
        let (confirmed, mut failed) = if first.id < second.id {
            (first, second)
        } else {
            (second, first)
        };
        failed.state = OperationState::Failed;
        let operations = vec![Key::Operation(confirmed.id), Key::Operation(failed.id)];
        self.put(Record::Operation(confirmed));
        self.put(Record::Operation(failed));
        let states = [WaitState::Cancelled, WaitState::Open, WaitState::Cancelled];
        let mut waits = Vec::new();
        for (n, state) in states.into_iter().enumerate() {
            let id = CorrelationId::mint(Timestamp::from_millis(2), n as u128);
            let mut wait = Wait::new(
                id.expect("a time inside the id range"),
                task,
                Trigger::CompletionEvent,
                Timestamp::from_millis(START + 600_000),
                CancelRule::WithTask,
                row.scope,
                row.compartment,
                at,
            );
            wait.state = state;
            waits.push(Key::Wait(wait.correlation_id));
            self.put(Record::Wait(wait));
        }
        (operations, waits)
    }

    pub fn echoes(&self) -> Vec<(String, Vec<u8>, Vec<Vec<u8>>)> {
        let writes = self.ports.destination().writes(&tracker());
        let seeded = effect_payload(self.seed);
        let echo = |(label, id): &(String, TaskId)| {
            let task = self.task(*id);
            let operation =
                OperationId::derive(task.compartment, *id, task.serves, &comment(), &tracker());
            let written = writes.iter().find(|w| w.operation_id() == operation);
            let payload = written.expect("the task's effect is written").payload();
            let said = payload.strip_prefix(&seeded[..]);
            let said = said.expect("the write opens with the seed's payload");
            (label.clone(), said.to_vec(), self.model.outputs(label))
        };
        self.tasks.iter().map(echo).collect()
    }

    pub fn rows(&self, kind: RecordKind) -> Vec<Record> {
        let rows = self.observer().scan(kind).expect("the observer's scan");
        rows.into_iter().map(Versioned::into_record).collect()
    }

    pub fn waits(&self, task: TaskId) -> Vec<Wait> {
        let rows = self.rows(RecordKind::Wait).into_iter();
        let waits = rows.filter_map(|row| match row {
            Record::Wait(wait) if wait.task == task => Some(wait),
            _ => None,
        });
        waits.collect()
    }

    /// The note of `wait`'s call of `kind`, where one is stored.
    pub fn call_note(&self, wait: &Wait, kind: CallKind) -> Option<ContentHash> {
        let id = call_note_id(kind, wait.correlation_id, wait.created_at)?;
        match self.row(&Key::Note(id)) {
            Some(Record::Note(note)) => Some(note.body),
            _ => None,
        }
    }

    pub fn is_tool(&self, wait: &Wait) -> bool {
        self.call_note(wait, CallKind::Tool).is_some()
    }

    pub fn all_done(&self) -> bool {
        let done = |(_, task): &(String, TaskId)| self.task(*task).state == TaskState::Done;
        self.tasks.iter().all(done)
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

impl World {
    /// Pushes the arrival that each open wait of a `Waiting` task needs, once a wait: the tool's result through
    /// the sandbox's `finish`, and the question's answer under the wait's correlation id. The store's clock first
    /// moves `GAP_MS`, then past the lease expiry that each `Waiting` task keeps, so the task is claimable once
    /// the task's waits settle.
    pub fn deliver(&mut self) {
        let mut arrivals = Vec::new();
        for (_, task) in &self.tasks {
            if self.task(*task).state != TaskState::Waiting {
                continue;
            }
            for wait in self.waits(*task) {
                let id = wait.correlation_id;
                if wait.state != WaitState::Open || self.delivered.contains(&id) {
                    continue;
                }
                let arrival = if self.is_tool(&wait) {
                    self.ports.sandbox().finish(id, &self.shape.result)
                } else {
                    let key = format!("answer-{}", hex(&id.to_bytes()));
                    let key = DeliveryKey::new(&key).expect("a valid key");
                    let kind = EventKind::new("answer").expect("a valid kind");
                    Arrival::new(key, kind, vec![], self.shape.answer.clone())
                        .with_correlation_id(id)
                };
                arrivals.push((id, arrival));
            }
        }
        if arrivals.is_empty() {
            return;
        }
        self.observer().advance(GAP_MS);
        for (_, task) in &self.tasks {
            let task = self.task(*task);
            if let (TaskState::Waiting, Some(expiry)) = (task.state, task.lease_expires_at) {
                self.observer()
                    .set(Timestamp::from_millis(expiry.as_millis() + 1));
            }
        }
        for (id, arrival) in arrivals {
            self.ports.intake().push(&self.source, arrival);
            self.delivered.insert(id);
        }
    }

    /// Moves the store's clock 1 ms past the lease expiry of `task`.
    pub fn expire(&self, task: TaskId) {
        let expiry = self.task(task).lease_expires_at.expect("a leased task");
        self.observer()
            .set(Timestamp::from_millis(expiry.as_millis() + 1));
    }

    /// Records the store time of each task newly seen `Done`.
    pub fn mark_done(&mut self) {
        let now = self.now();
        for (label, task) in &self.tasks {
            let done = self.task(*task).state == TaskState::Done;
            let time = self.times.get_mut(label).expect("a timed task");
            if done && time.1.is_none() {
                time.1 = Some(now);
            }
        }
    }

    /// The outcome value of the world, keyed by fixture labels: each task's state and two facts; each
    /// operation by effect kind and destination, with its state and the hash of each write; each event by the
    /// label of its arrival, with its status; each wait's settlement; the jobs and the questions by the hash of
    /// their input; the trace entries by kind, with their count and summed cost.
    pub fn outcome(&self) -> BTreeMap<String, String> {
        let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut put = |key: String, value: String| out.entry(key).or_default().push(value);
        let writes = self.ports.destination().writes(&tracker());
        let submitted = self.ports.sandbox().submitted();
        for (label, id) in &self.tasks {
            let task = self.task(*id);
            let facts = format!(
                "{:?} exposed {} read_private {}",
                task.state, task.exposed, task.read_private
            );
            put(format!("{label} task"), facts);
            let mut kinds = BTreeMap::new();
            for wait in self.waits(*id) {
                let (kind, call) = if self.is_tool(&wait) {
                    ("tool", CallKind::Tool)
                } else {
                    ("question", CallKind::Question)
                };
                kinds.insert(wait.correlation_id, kind);
                put(format!("{label} wait {kind}"), format!("{:?}", wait.state));
                let body = self.call_note(&wait, call).map(|hash| hex(hash.as_bytes()));
                let body = body.unwrap_or_default();
                if kind == "tool" {
                    let answers = submitted
                        .iter()
                        .filter(|s| s.correlation == wait.correlation_id);
                    let answers: Vec<String> = answers.map(|s| format!("{:?}", s.answer)).collect();
                    put(format!("{label} job {body}"), answers.join(" "));
                } else {
                    put(format!("{label} question"), body);
                }
            }
            for row in self.rows(RecordKind::Operation) {
                let Record::Operation(operation) = row else {
                    continue;
                };
                if operation.task != *id {
                    continue;
                }
                let hashes = writes.iter().filter(|w| w.operation_id() == operation.id);
                let hashes: Vec<String> = hashes
                    .map(|w| hex(ContentHash::of(w.payload()).as_bytes()))
                    .collect();
                let expected = OperationId::derive(
                    task.compartment,
                    *id,
                    task.serves,
                    &comment(),
                    &operation.destination,
                );
                let kind = if operation.id == expected {
                    "comment"
                } else {
                    "other"
                };
                let to = operation.destination.as_str();
                let value = format!("{:?} {}", operation.state, hashes.join(" "));
                put(format!("{label} operation {kind} to {to}"), value);
            }
            for row in self.rows(RecordKind::Event) {
                let Record::Event(event) = row else {
                    continue;
                };
                if event.task != Some(*id) {
                    continue;
                }
                let from = match event.correlation_id {
                    None => "goal",
                    Some(id) => match kinds.get(&id) {
                        Some(&"tool") => "tool result",
                        Some(_) => "answer",
                        None => "unmatched",
                    },
                };
                put(
                    format!("{label} event {from}"),
                    format!("{:?}", event.status),
                );
            }
            let mut traces: BTreeMap<String, (u64, u64)> = BTreeMap::new();
            for row in self.rows(RecordKind::TraceEntry) {
                let Record::TraceEntry(entry) = row else {
                    continue;
                };
                if entry.task != *id {
                    continue;
                }
                let sum = traces.entry(format!("{:?}", entry.kind)).or_default();
                sum.0 += 1;
                sum.1 += entry.cost.billionths();
                if entry.kind == tod_core::trace::TraceLabel::Checkpoint.kind() {
                    let (ordered, sorted) = self.checkpoint_lines(&entry);
                    put(format!("{label} checkpoint"), sorted);
                    put(format!("{label} checkpoint in order"), ordered);
                }
                let payload = hex(&self.payload(&entry));
                put(
                    format!("{label} payload {:?}", entry.kind),
                    format!("{:?} {payload}", entry.id),
                );
            }
            for (kind, (count, cost)) in traces {
                put(
                    format!("{label} trace {kind}"),
                    format!("{count} cost {cost}"),
                );
            }
        }
        out.into_iter()
            .map(|(key, mut values)| {
                values.sort();
                (key, values.join(", "))
            })
            .collect()
    }
}

/// The host calls that the `tod-overhead` line names in each arm.
pub const HOST_CALLS: [&str; 6] = [
    "claim",
    "reconcile_task",
    "wake_context",
    "dispatch",
    "renew",
    "take_in",
];

/// The counts of one arm of the comparison, each a function of the seed.
#[derive(Debug, Default)]
pub struct Tally {
    pub requests: BTreeMap<&'static str, u64>,
    pub host: BTreeMap<&'static str, u64>,
    pub sessions: BTreeMap<String, u64>,
}

pub fn kind_name(kind: RequestKind) -> &'static str {
    match kind {
        RequestKind::WakeContext => "wake_context",
        RequestKind::Read => "read",
        RequestKind::CommitStep => "commit_step",
        RequestKind::RegisterWait => "register_wait",
        RequestKind::RequestEffect => "request_effect",
        RequestKind::RunTool => "run_tool",
        RequestKind::AskPerson => "ask_person",
        RequestKind::ModelCall => "model_call",
        RequestKind::JobRead => "job_read",
        RequestKind::RowKeys => "row_keys",
        RequestKind::ProviderCall => "provider_call",
    }
}

pub fn request_kind(request: &RunRequest) -> RequestKind {
    match request {
        RunRequest::WakeContext => RequestKind::WakeContext,
        RunRequest::Read(_) => RequestKind::Read,
        RunRequest::CommitStep(_) => RequestKind::CommitStep,
        RunRequest::RegisterWait(_) => RequestKind::RegisterWait,
        RunRequest::RequestEffect(_) => RequestKind::RequestEffect,
        RunRequest::RunTool(_) => RequestKind::RunTool,
        RunRequest::AskPerson(_) => RequestKind::AskPerson,
        RunRequest::ModelCall(_) => RequestKind::ModelCall,
        RunRequest::JobRead { .. } => RequestKind::JobRead,
        RunRequest::RowKeys { .. } => RequestKind::RowKeys,
        RunRequest::ProviderCall(_) => RequestKind::ProviderCall,
    }
}

impl Tally {
    pub fn request(&mut self, kind: RequestKind) {
        *self.requests.entry(kind_name(kind)).or_default() += 1;
    }

    pub fn host(&mut self, call: &'static str) {
        *self.host.entry(call).or_default() += 1;
    }

    pub fn session(&mut self, label: &str) {
        *self.sessions.entry(label.to_owned()).or_default() += 1;
    }

    /// The arm's object of the `tod-overhead` line.
    pub fn json(&self, world: &World) -> String {
        let map = |counts: &BTreeMap<&'static str, u64>| {
            let fields: Vec<String> = counts.iter().map(|(k, v)| format!("\"{k}\":{v}")).collect();
            format!("{{{}}}", fields.join(","))
        };
        let mut host = self.host.clone();
        for call in HOST_CALLS {
            host.entry(call).or_default();
        }
        let tasks: Vec<String> = world
            .tasks
            .iter()
            .map(|(label, _)| {
                let sessions = self.sessions.get(label).copied().unwrap_or(0);
                let (made, done) = world.times[label];
                let time = done.map_or_else(|| "null".to_owned(), |done| (done - made).to_string());
                format!("{{\"task\":\"{label}\",\"sessions\":{sessions},\"store_ms\":{time}}}")
            })
            .collect();
        format!(
            "{{\"requests\":{},\"host\":{},\"commits\":{},\"indexed_reads\":{},\"model_calls\":{},\"tasks\":[{}]}}",
            map(&self.requests),
            map(&host),
            world.store.commits(),
            world.store.indexed_reads(),
            world.ports.model_access().calls().len(),
            tasks.join(","),
        )
    }
}

/// A world's worker over `ChildRunner`: each run's peer is this test binary under the launch's role.
pub struct Wired {
    pub world: World,
    pub runner: Arc<ChildRunner>,
    pub worker: Worker,
    pub tally: Tally,
    /// The task of the latest claim, found by the fencing token the claim moved.
    pub current: Option<TaskId>,
    tokens: BTreeMap<TaskId, tod_core::records::FencingToken>,
    /// The count of runs the runner accepted.
    pub starts: u64,
    pub holders: Vec<Option<WorkerId>>,
}

/// A world fails its case once its runs pass this many for each wake of each task.
pub const RUNS_PER_WAKE: u64 = 8;

pub fn limits() -> RunLimits {
    let page = PageLimit::new(16).expect("a page inside the bound");
    RunLimits::new(64, 600_000, page)
}

impl Wired {
    pub fn new(world: World, launch: tod_runner_child::Launch) -> Self {
        let ports = world.host_ports();
        Self::over(world, launch, ports, limits())
    }

    /// The worker runs over `ports`, which a case builds from `World::host_ports` with an adapter of its own in
    /// place of one of the world's.
    pub fn over(
        world: World,
        launch: tod_runner_child::Launch,
        ports: tod_core::ports::wiring::Ports,
        limits: RunLimits,
    ) -> Self {
        let runner = Arc::new(ChildRunner::new(launch));
        let sources = vec![world.source.clone()];
        let worker = Worker::new(ports, runner.clone(), sources, limits).expect("a worker");
        let worker = world.with_policy(worker);
        let tokens = world
            .tasks
            .iter()
            .map(|(_, task)| (*task, world.task(*task).fencing_token))
            .collect();
        Self {
            world,
            runner,
            worker,
            tally: Tally::default(),
            current: None,
            tokens,
            starts: 0,
            holders: Vec::new(),
        }
    }

    pub fn renew(&mut self, launch: tod_runner_child::Launch) {
        let runner = Arc::new(ChildRunner::new(launch));
        let sources = vec![self.world.source.clone()];
        let worker = Worker::new(self.world.host_ports(), runner.clone(), sources, limits())
            .expect("a worker");
        let worker = self.world.with_policy(worker);
        drop(std::mem::replace(&mut self.worker, worker));
        drop(std::mem::replace(&mut self.runner, runner));
    }

    /// One pass of the worker, tallied.
    pub fn pass(&mut self) -> PassKind {
        let pass = self.worker.pass();
        if pass.renewed {
            self.tally.host("renew");
        }
        match &pass.did {
            PassKind::Idle => self.tally.host("take_in"),
            PassKind::Claimed => {
                self.tally.host("take_in");
                self.tally.host("claim");
                self.current = self.claimed();
            }
            PassKind::Started => {
                self.starts += 1;
                let holder = self.current.map(|task| self.world.task(task).lease_holder);
                self.holders.push(holder.flatten());
                let bound = RUNS_PER_WAKE
                    * self.world.tasks.len() as u64
                    * u64::from(self.world.shape.wakes);
                assert!(
                    self.starts <= bound,
                    "the world's runs pass {bound}, {RUNS_PER_WAKE} for each wake of each task"
                );
                self.tally.host("reconcile_task");
                self.tally.host("wake_context");
                let label = self.current.map(|task| self.world.label(task).to_owned());
                let label = label.expect("a claimed task");
                self.world.model.in_run_of(&label);
                self.tally.session(&label);
            }
            PassKind::Relayed(turn) => {
                self.tally.request(turn.request);
                if turn.dispatched {
                    self.tally.host("dispatch");
                }
            }
            PassKind::Ended(EndCause::Parked | EndCause::Finished) => {
                self.tally.request(RequestKind::CommitStep);
            }
            PassKind::Quiet | PassKind::Ended(_) => {}
        }
        pass.did
    }

    fn claimed(&mut self) -> Option<TaskId> {
        let mut moved = None;
        for (_, task) in &self.world.tasks {
            let token = self.world.task(*task).fencing_token;
            if self
                .tokens
                .insert(*task, token)
                .is_some_and(|old| old != token)
            {
                moved = Some(*task);
            }
        }
        moved
    }

    /// Steps the worker until `stop` holds for a pass. The loop sleeps `PACE` after each pass that relayed
    /// nothing and fails the case once `PROGRESS_GUARD` passes with no pass other than `Idle` or `Quiet`.
    pub fn drive(&mut self, mut stop: impl FnMut(&mut Self, &PassKind) -> bool) -> PassKind {
        let mut progress = Instant::now();
        loop {
            let did = self.pass();
            if !matches!(did, PassKind::Idle | PassKind::Quiet) {
                progress = Instant::now();
            }
            if stop(self, &did) {
                return did;
            }
            if !matches!(did, PassKind::Relayed(_)) {
                assert!(
                    progress.elapsed() < PROGRESS_GUARD,
                    "no pass made progress within the guard; the last was {did:?}"
                );
                thread::sleep(PACE);
            }
        }
    }

    /// `finish_all` drives the worker until `wired.world.all_done()` returns `true`. The case requires each
    /// unarmed wrapped run to end with `Parked` or `Finished`.
    pub fn finish_all(&mut self) {
        self.drive(|wired, did| {
            match did {
                PassKind::Ended(EndCause::Parked) => {
                    wired.world.deliver();
                }
                PassKind::Ended(EndCause::Finished) => wired.world.mark_done(),
                PassKind::Ended(other) => panic!("an unarmed wrapped run ended {other:?}"),
                _ => {}
            }
            wired.world.all_done()
        });
    }
}

impl Drop for Wired {
    fn drop(&mut self) {
        peer::keep_while_panicking(&self.runner);
    }
}

/// The bare driver makes a wake's host steps itself (`claim`, `reconcile_task`, `wake_context`, the mint of the
/// run's id, `jobs` and `begin_run`), plays the task script in process and answers each request with the kernel
/// call the relay's tables name. It keeps no wait rule and renews no lease.
pub struct Bare {
    pub world: World,
    kernel: Kernel,
    pub tally: Tally,
}

impl Bare {
    pub fn new(world: World) -> Self {
        let ports = world.host_ports();
        let draw = ports.entropy.next_u128();
        let worker = WorkerId::mint(ports.clock.now(), draw).expect("a time inside the id range");
        let kernel = Kernel::new(ports, worker);
        Self {
            world,
            kernel,
            tally: Tally::default(),
        }
    }

    /// Plays every task to `Done`: each round takes in the pushed arrivals, claims the first claimable task and
    /// plays one wake of it.
    pub fn finish_all(&mut self) {
        let bound = 8 * self.world.tasks.len() * usize::from(self.world.shape.wakes);
        for _ in 0..bound {
            if self.world.all_done() {
                return;
            }
            self.take_in();
            let work = self.kernel.next_work(limits().page).expect("next_work");
            let Some(&task) = work.claimable.first() else {
                let rows: Vec<_> = self
                    .world
                    .tasks
                    .iter()
                    .map(|(_, t)| self.world.task(*t))
                    .collect();
                let waits: Vec<_> = self
                    .world
                    .tasks
                    .iter()
                    .map(|(_, t)| self.world.waits(*t))
                    .collect();
                panic!(
                    "no claimable task at {}: {rows:#?} {waits:#?}",
                    self.world.now()
                );
            };
            let lease = self.kernel.claim(task).expect("the claim");
            self.tally.host("claim");
            match self.wake(&lease) {
                StepEnd::Park => {
                    self.world.deliver();
                }
                StepEnd::Finish => self.world.mark_done(),
                StepEnd::Continue => panic!("a wake of the bare driver ended without its step"),
            }
        }
        assert!(
            self.world.all_done(),
            "the bare driver's {bound} rounds end with a task not done"
        );
    }

    /// Stores each pushed arrival's event, binds it and settles the wait its correlation id names.
    fn take_in(&mut self) {
        self.tally.host("take_in");
        let outcome = self.kernel.intake(&self.world.source, 16).expect("intake");
        for event in outcome.stored {
            self.kernel.bind(event).expect("the bind of a taken event");
            let Some(Record::Event(stored)) = self.world.row(&Key::Event(event)) else {
                panic!("a stored event under its key");
            };
            if let Some(id) = stored.correlation_id {
                let settled = self.kernel.settle_wait(id, Settlement::Completion(event));
                settled.expect("the settle of a delivered wait");
            }
        }
    }

    fn wake(&mut self, lease: &Lease) -> StepEnd {
        let task = lease.task;
        self.kernel.reconcile_task(task).expect("reconcile_task");
        self.kernel.wake_context(task).expect("wake_context");
        self.tally.host("reconcile_task");
        self.tally.host("wake_context");
        self.tally.session(self.world.label(task));
        self.world.model.in_run_of(self.world.label(task));
        let ports = self.world.host_ports();
        let mint = || (ports.clock.now(), ports.entropy.next_u128());
        let (at, draw) = mint();
        CorrelationId::mint(at, draw).expect("a time inside the id range");
        let (at, draw) = mint();
        let run = RunId::mint(at, draw).expect("a time inside the id range");
        let jobs = self.kernel.jobs(task).expect("jobs");
        let pairs: Vec<_> = jobs.iter().map(|job| (job.job, job.presence)).collect();
        self.kernel
            .begin_run(lease, run, &pairs)
            .expect("begin_run");
        let mut peer = TaskPeer::new(self.world.seed);
        let mut reply = None;
        loop {
            let PeerMove::Ask(request) = peer.next(reply.as_ref()) else {
                panic!("the task script ends a wake before its last step");
            };
            self.tally.request(request_kind(&request));
            match self.answer(lease, run, request) {
                Ok(next) => reply = Some(next),
                Err(end) => return end,
            }
        }
    }

    /// The reply to `request`, or the end of a step that parked or finished the task.
    fn answer(
        &mut self,
        lease: &Lease,
        run: RunId,
        request: RunRequest,
    ) -> Result<RunReply, StepEnd> {
        let kernel = &self.kernel;
        let task = lease.task;
        let answered = match request {
            RunRequest::WakeContext => kernel.wake_context(task).map(RunReply::WakeContext),
            RunRequest::Read(key) => kernel.read(task, &key).map(RunReply::Record),
            RunRequest::CommitStep(step) => {
                let then = step.then;
                match kernel.commit_step(lease, step) {
                    Ok(()) if then != StepEnd::Continue => return Err(then),
                    other => other.map(|()| RunReply::Stepped),
                }
            }
            RunRequest::RequestEffect(effect) => {
                kernel.request_effect(lease, effect).and_then(|id| {
                    let Some(Record::Operation(operation)) = self.world.row(&Key::Operation(id))
                    else {
                        return Ok(RunReply::Refused(RunRefusal::OutcomeUnknown));
                    };
                    let state = match operation.state {
                        tod_core::records::OperationState::Intended
                        | tod_core::records::OperationState::Dispatched => {
                            self.tally.host("dispatch");
                            kernel.dispatch(lease, id)?
                        }
                        settled => settled,
                    };
                    Ok(RunReply::Effect(id, state))
                })
            }
            RunRequest::RunTool(tool) => kernel.run_tool(lease, tool).map(RunReply::Correlation),
            RunRequest::AskPerson(question) => kernel
                .ask_person(lease, question)
                .map(RunReply::Correlation),
            RunRequest::ModelCall(bytes) => {
                let limit = Cost::from_billionths(u64::MAX);
                let policy = &self.world.policy;
                kernel
                    .model_call(lease, run, policy, &bytes, limit)
                    .map(|outcome| match outcome {
                        ModelOutcome::Answered { output, .. } => RunReply::Model(output),
                        ModelOutcome::Faulted { recovery, .. } => {
                            RunReply::Refused(RunRefusal::Recover(recovery))
                        }
                        ModelOutcome::OverLimit => RunReply::Refused(RunRefusal::Quiet),
                    })
            }
            RunRequest::RegisterWait(_)
            | RunRequest::JobRead { .. }
            | RunRequest::RowKeys { .. }
            | RunRequest::ProviderCall(_) => {
                panic!(
                    "the task script asks no wait registration, no job read, no page of keys and no \
                     provider call"
                )
            }
        };
        Ok(answered.unwrap_or_else(|error| RunReply::Refused(refusal(&error))))
    }
}

/// The relay's map of a kernel error to a refusal, for the errors a bare run can meet.
fn refusal(error: &KernelError) -> RunRefusal {
    match error {
        KernelError::Denied(_) => RunRefusal::Denied,
        KernelError::WrongTask => RunRefusal::WrongTask,
        KernelError::Contended => RunRefusal::Busy,
        KernelError::OutcomeUnknown | KernelError::Unavailable => RunRefusal::OutcomeUnknown,
        _ => RunRefusal::Invalid,
    }
}
