use std::sync::OnceLock;
use std::sync::{Arc, Mutex, PoisonError};

use tod::triage::route::{Routed, Source};
use tod_core::ports::destination::Write;
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{
    Expect, PageLimit, Record, RecordKind, RecordStore, Transaction,
};
use tod_core::ports::runner::{InMemoryRunner, PeerMove, ScriptedPeer};
use tod_core::ports::wiring::{InMemoryPorts, Ports};
use tod_core::records::{
    Authority, Budget, CompartmentId, Cost, DeliveryId, DeliveryKey, DestinationId, Event,
    InstructionVersion, ModelVersion, Scope, ScopeId, SourceCursor, SourceId, Task, TaskId,
    Timestamp, WorkerId,
};
use tod_core::run::RunReply;
use tod_core::verbs::ProviderPolicy;
use tod_kernel::{Kernel, PassKind, RunLimits, Worker};

use crate::hosting::Script;
use crate::peer::{Looped, Sessions};

use crate::jobs::{Jobs, Submit, Submits};
use crate::peer::Ended;
use tod_core::ports::record_store::{InMemoryRecordStore, IndexEntry};
use tod_core::records::{CorrelationId, Wait};

const START: Timestamp = Timestamp::from_millis(1_000_000);
const STALE_AFTER_MS: u64 = 10_000;
const CAP: Cost = Cost::from_billionths(1 << 50);
const PAGE: PageLimit = PageLimit::new(64).expect("64 lies inside the page bound");
const LIMITS: RunLimits = RunLimits::new(200, 600_000, PAGE);
const PASS_BOUND: usize = 1_000;

pub struct Home {
    pub source: SourceId,
    pub compartment: CompartmentId,
}

pub struct World {
    pub triage: Home,
    pub held: Home,
    ports: InMemoryPorts,
    kernel: Kernel,
    worker: Worker,
    runner: Arc<InMemoryRunner>,
    run_tasks: Arc<Mutex<Vec<TaskId>>>,
    sessions: OnceLock<Arc<Sessions>>,
    submits: Submits,
    hired: Option<(Arc<InMemoryPorts>, Arc<Jobs>)>,
    pub at: String,
}

pub const DRIVE_BOUND: usize = PASS_BOUND;

struct Exits;

impl ScriptedPeer for Exits {
    fn next(&mut self, _: Option<&RunReply>) -> PeerMove {
        PeerMove::Exit
    }
}

pub fn private_destination() -> DestinationId {
    DestinationId::new("triage-reports").unwrap()
}

impl World {
    pub fn new(seed: u64) -> Self {
        let ports = InMemoryPorts::new(seed);
        ports.record_store().set(START);
        ports.clock().set(START);
        let publish = Authority::empty().with_publish(private_destination());
        let triage = home(&ports, "triage", publish);
        let held = home(&ports, "intake", Authority::empty());
        let run_tasks = Arc::new(Mutex::new(Vec::new()));
        let runner = Arc::new(InMemoryRunner::default());
        let submitted = run_tasks.clone();
        runner.on_submit(Box::new(move |task| {
            let mut tasks = submitted.lock().unwrap_or_else(PoisonError::into_inner);
            tasks.push(task);
            Box::new(Exits)
        }));
        let hosts = runner.clone();
        let worker = worker(ports.ports(), runner, &triage.source);
        let own = ports.worker().ports();
        let id = WorkerId::mint(START, own.entropy.next_u128()).unwrap();
        Self {
            triage,
            held,
            kernel: Kernel::new(own, id),
            ports,
            worker,
            runner: hosts,
            run_tasks,
            sessions: OnceLock::new(),
            submits: Submits::default(),
            hired: None,
            at: String::new(),
        }
    }

    pub fn host(&self, script: Option<Script>) {
        let sessions = self.sessions.get_or_init(|| Arc::new(Sessions::new()));
        let (ports, sessions) = (self.ports(), sessions.clone());
        let submitted = self.run_tasks.clone();
        self.runner.on_submit(Box::new(move |task| {
            let mut tasks = submitted.lock().unwrap_or_else(PoisonError::into_inner);
            tasks.push(task);
            let to = private_destination();
            Box::new(Looped::new(&sessions, &ports, to, task, script.clone()))
        }));
    }

    pub fn ports(&self) -> Ports {
        self.ports.worker().ports()
    }

    pub fn operations(&self) -> Vec<tod_core::records::Operation> {
        let rows = self.ports.record_store().scan(RecordKind::Operation);
        let rows = rows
            .unwrap()
            .into_iter()
            .map(|row| match row.into_record() {
                Record::Operation(operation) => operation,
                other => panic!("{other:?} under an operation key"),
            });
        rows.collect()
    }

    pub fn writes(&self) -> Vec<Write> {
        self.ports.destination().writes(&private_destination())
    }

    pub fn posted(&self) -> Vec<Vec<u8>> {
        let forwards = self.ports.model_access().forwards();
        forwards.into_iter().map(|sent| sent.body).collect()
    }

    pub fn push(&self, routed: Routed) {
        let home = match routed.source {
            Source::Triage => &self.triage,
            Source::Held => &self.held,
        };
        self.push_to(home, routed.arrival);
    }

    pub fn push_to(&self, home: &Home, arrival: Arrival) {
        self.ports.intake().push(&home.source, arrival);
    }

    pub fn take_in_held(&self) {
        let taken = self.kernel.intake(&self.held.source, PAGE.get());
        taken.expect("the held source is registered");
    }

    pub fn step_to_idle(&mut self) {
        let idle = (0..PASS_BOUND).any(|_| self.worker.pass().did == PassKind::Idle);
        assert!(idle, "the worker is idle within {PASS_BOUND} passes");
    }

    pub fn event(&self, home: &Home, key: &DeliveryKey) -> Option<Event> {
        let delivery = DeliveryId::new(home.source.clone(), key.clone());
        let row = self.ports.record_store().event_by_delivery(&delivery);
        row.unwrap().map(|row| match row.into_record() {
            Record::Event(event) => event,
            other => panic!("{other:?} under a delivery"),
        })
    }

    pub fn tasks(&self) -> Vec<Task> {
        let rows = self.ports.record_store().scan(RecordKind::Task).unwrap();
        let tasks = rows.into_iter().map(|row| match row.into_record() {
            Record::Task(task) => task,
            other => panic!("{other:?} under a task key"),
        });
        tasks.collect()
    }

    pub fn run_tasks(&self) -> Vec<TaskId> {
        let tasks = self.run_tasks.lock();
        tasks.unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// The world's worker is dropped and a fresh one takes its place, on a store handle of its own and with the
    /// submits of its sandbox logged.
    pub fn hire(&mut self) {
        let hand = Arc::new(self.ports.worker());
        hand.clock().set(self.now());
        let jobs = Arc::new(Jobs::new(&hand, &self.submits));
        let mut ports = hand.ports();
        ports.sandbox = jobs.clone();
        self.worker = worker(ports, self.runner.clone(), &self.triage.source);
        self.hired = Some((hand, jobs));
    }

    fn hired(&self) -> &(Arc<InMemoryPorts>, Arc<Jobs>) {
        self.hired.as_ref().expect("a hired worker")
    }

    pub fn store(&self) -> &InMemoryRecordStore {
        self.hired().0.record_store()
    }

    pub fn jobs(&self) -> &Jobs {
        &self.hired().1
    }

    pub fn submits(&self) -> Vec<Submit> {
        let submits = self.submits.lock();
        submits.unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// A session asks for a replay where the store holds no wait of its task, and else writes the document of
    /// `script`. The peer's loop of each later run ends as `ends` names it, or in any way for `None`.
    pub fn host_replays(&self, script: &Script, ends: Option<Ended>) {
        let sessions = self.sessions.get_or_init(|| Arc::new(Sessions::new()));
        let (ports, sessions) = (self.ports.ports(), sessions.clone());
        let (script, submitted) = (script.clone(), self.run_tasks.clone());
        let at = self.at.clone();
        self.runner.on_submit(Box::new(move |task| {
            let mut tasks = submitted.lock().unwrap_or_else(PoisonError::into_inner);
            tasks.push(task);
            let to = private_destination();
            let mut script = script.clone();
            if waits(&*ports.record_store, task).is_empty() {
                script.document = r#"{"act":"replay"}"#.into();
            }
            Box::new(Looped::new(&sessions, &ports, to, task, Some(script)).ending(ends, &at))
        }));
    }

    /// The next write reaches no destination, and its sender reads a lost response.
    pub fn drop_next_send(&self) {
        self.ports.destination().drop_next_request();
    }

    pub fn now(&self) -> Timestamp {
        self.ports.record_store().now().unwrap()
    }

    pub fn set_clock(&self, at: Timestamp) {
        self.ports.record_store().set(at);
    }

    pub fn finish(&self, job: CorrelationId, line: &str) -> DeliveryKey {
        let result = self.ports.sandbox().finish(job, line.as_bytes());
        let key = result.key().clone();
        self.push_to(&self.triage, result);
        key
    }

    pub fn step(&mut self) -> PassKind {
        self.worker.pass().did
    }

    /// The passes up to the first one that `last` names, that pass among them.
    pub fn step_until(&mut self, last: impl Fn(&PassKind) -> bool) -> Vec<PassKind> {
        let mut passes = Vec::new();
        while !passes.last().is_some_and(&last) {
            let within = passes.len() < PASS_BOUND;
            assert!(within, "{}: no such pass in {PASS_BOUND}", self.at);
            passes.push(self.step());
        }
        passes
    }

    pub fn waits(&self, task: TaskId) -> Vec<(Wait, u64)> {
        waits(self.ports.record_store(), task)
    }

    pub fn task(&self, id: TaskId) -> Option<Task> {
        self.tasks().into_iter().find(|row| row.id == id)
    }

    pub fn stored(&self, key: &str) -> Option<Event> {
        let key = DeliveryKey::new(key).expect("a key");
        self.event(&self.triage, &key)
    }

    pub fn deliver(&self, envelope: &str) {
        let routed = tod::triage::route::route(envelope.as_bytes());
        self.push(routed.expect("a route"));
    }

    /// When `task` has a recorded lease expiry, `past_the_lease` sets the clock to one millisecond after expiry and
    /// returns `true`. Otherwise, it preserves the clock and returns `false`.
    pub fn past_the_lease(&self, task: TaskId) -> bool {
        let expiry = self.task(task).and_then(|row| row.lease_expires_at);
        if let Some(expiry) = expiry {
            self.set_clock(Timestamp::from_millis(expiry.as_millis() + 1));
        }
        expiry.is_some()
    }
}

/// The waits of `task` in key order, each with the version of its row.
pub fn waits(records: &dyn RecordStore, task: TaskId) -> Vec<(Wait, u64)> {
    let rows = records.records_with(&IndexEntry::WaitTask(task), None, PAGE);
    let waits = rows.unwrap().into_iter().map(|row| {
        let version = row.version();
        match row.into_record() {
            Record::Wait(wait) => (wait, version),
            other => panic!("{other:?} under a wait key"),
        }
    });
    waits.collect()
}

fn worker(ports: Ports, runner: Arc<InMemoryRunner>, source: &SourceId) -> Worker {
    let policy = ProviderPolicy::new(
        ModelVersion::new("model-1").unwrap(),
        InstructionVersion::new("triage-1").unwrap(),
        64,
    );
    Worker::new(ports, runner, vec![source.clone()], LIMITS)
        .unwrap()
        .with_provider(policy, Cost::from_billionths(0))
}

fn home(ports: &InMemoryPorts, name: &str, authority: Authority) -> Home {
    let scope = ScopeId::mint(START, ports.ports().entropy.next_u128()).unwrap();
    let compartment = CompartmentId::of(scope);
    let source = SourceId::new(name).unwrap();
    let authority = authority.with_read(compartment);
    let row = Scope::new(scope, authority, Budget::capped_at(CAP), compartment, START);
    let cursor = SourceCursor::new(source.clone(), STALE_AFTER_MS, scope, compartment, START);
    let transaction = Transaction::new()
        .put(Record::Scope(row), Expect::Absent)
        .put(Record::SourceCursor(cursor), Expect::Absent);
    ports.record_store().commit(transaction).unwrap();
    Home {
        source,
        compartment,
    }
}

#[path = "../../../tod-kernel/tests/support/script.rs"]
mod script;

#[cfg(all(feature = "intake-spool", feature = "destination-file"))]
#[test]
fn the_worker_runs_under_the_service_s_run_limits() {
    assert_eq!(LIMITS, tod::serve::run::LIMITS);
}

#[test]
fn each_scope_stores_its_grants_and_spend_cap() {
    use tod_core::records::Key;

    let world = World::new(0);
    for (home, publish) in [(&world.triage, true), (&world.held, false)] {
        let key = Key::Scope(home.compartment.scope());
        let row = world.ports.record_store().get(&key).unwrap().unwrap();
        let Record::Scope(scope) = row.into_record() else {
            panic!("expected scope at {key:?}");
        };
        let mut grants = Authority::empty().with_read(home.compartment);
        if publish {
            grants = grants.with_publish(DestinationId::new("triage-reports").unwrap());
        }
        assert_eq!(scope.authority, grants);
        assert_eq!(scope.budget.cap().billionths(), 1 << 50);
    }
}

#[test]
fn the_worker_quotes_64_output_bytes_and_refuses_one_billionth_under_a_wait() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tod_core::port_error::PortError;
    use tod_core::ports::model_access::{
        ModelAccess, ModelAnswer, ModelError, ModelRequest, ProviderRequest, Submitted,
    };
    use tod_core::ports::runner::RunEvent;
    use tod_core::records::{CorrelationId, WaitState};
    use tod_core::run::{RunRefusal, RunRequest};

    #[derive(Default)]
    struct OneBillionth(AtomicUsize);

    impl ModelAccess for OneBillionth {
        fn quote(&self, model: &ModelVersion, _: u64, max_output: u32) -> Cost {
            assert_eq!((model.as_str(), max_output), ("model-1", 64));
            self.0.fetch_add(1, Ordering::Relaxed);
            Cost::from_billionths(1)
        }

        fn forward(
            &self,
            _: CorrelationId,
            _: &ProviderRequest,
        ) -> Result<ModelAnswer, ModelError> {
            panic!("the wait budget cannot cover one billionth")
        }

        fn call(&self, _: CorrelationId, _: &ModelRequest) -> Result<ModelAnswer, ModelError> {
            panic!("expected a provider request")
        }

        fn submit(&self, _: CorrelationId, _: &[u8]) -> Result<Submitted, PortError> {
            panic!("expected a provider request")
        }
    }

    let mut world = World::new(0);
    let mut ports = world.ports.worker().ports();
    let model = Arc::new(OneBillionth::default());
    ports.model_access = model.clone();
    let runner = Arc::new(InMemoryRunner::default());
    runner.on_submit(Box::new(|_| {
        let steps = vec![
            script::Step::Wait {
                deadline: Timestamp::from_millis(START.as_millis() + 10_000),
                in_step: false,
            },
            script::Step::Ask(RunRequest::ProviderCall(b"{}".to_vec())),
        ];
        script::peer(script::Role::once(steps), 0)
    }));
    world.worker = worker(ports, runner.clone(), &world.triage.source);
    world.push(
        tod::triage::route::route(br#"{"v":1,"feed":"dst","id":"probe","body":null}"#).unwrap(),
    );
    world.step_to_idle();
    let runs = runner.runs();
    let [run] = runs[..] else {
        panic!("expected one run: {runs:?}")
    };
    let log = runner.log(run);
    assert!(log.contains(&RunEvent::Answered(1, RunReply::Wait(WaitState::Open))));
    assert!(log.contains(&RunEvent::Answered(2, RunReply::Refused(RunRefusal::Quiet))));
    assert_eq!(model.0.load(Ordering::Relaxed), 1);
}
