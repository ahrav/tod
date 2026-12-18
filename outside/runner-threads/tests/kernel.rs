use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use runner_threads::broken::{BrokenRunner, Fault};
use runner_threads::{MakePeer, ThreadRunner, peers};
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::entropy::Entropy;
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{
    Expect, PageLimit, Record, RecordKind, RecordStore, Transaction,
};
use tod_core::ports::runner::{InMemoryRunner, PeerMove, RunPoll, Runner, ScriptedPeer, Submitted};
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::{
    Authority, Budget, CompartmentId, CorrelationId, Cost, DeliveryKey, EventKind, Scope, ScopeId,
    SourceCursor, SourceId, TaskId, Timestamp,
};
use tod_core::run::{RunReply, RunRequest};
use tod_core::verbs::{Step, StepEnd};
use tod_kernel::{PassKind, RunLimits, Worker};

const ARRIVALS: usize = 12;
const PASSES: usize = 2_000;
const TURNS: u32 = 300;
const TALKS: u32 = 400;
const DEADLINE_MS: u64 = 5_000;
const START: u64 = 1_800_000_000_000;
const REST: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy)]
enum Role {
    Finisher,
    Quitter,
    Hanger,
    Talker,
}

const ROLES: [Role; 4] = [Role::Finisher, Role::Quitter, Role::Hanger, Role::Talker];

struct Actor {
    role: Role,
    replies: u32,
}

impl ScriptedPeer for Actor {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        let Some(reply) = reply else {
            return PeerMove::Ask(RunRequest::WakeContext);
        };
        self.replies += 1;
        match (self.role, reply) {
            (Role::Finisher, RunReply::WakeContext(context)) if self.replies == 1 => {
                let handled = context.pending_events.clone();
                let step = Step::new(handled, vec![], vec![], StepEnd::Finish);
                PeerMove::Ask(RunRequest::CommitStep(step))
            }
            (Role::Talker, _) if self.replies < TALKS => PeerMove::Ask(RunRequest::WakeContext),
            (Role::Hanger, _) => PeerMove::Hang,
            _ => PeerMove::Exit,
        }
    }
}

#[derive(Default)]
struct Cast {
    made: AtomicUsize,
    ended: Arc<AtomicUsize>,
    tasks: Mutex<Vec<TaskId>>,
}

struct Counted {
    inner: Actor,
    ended: Arc<AtomicUsize>,
}

impl ScriptedPeer for Counted {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        self.inner.next(reply)
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        self.ended.fetch_add(1, Ordering::SeqCst);
    }
}

impl Cast {
    fn actor(&self, task: TaskId) -> Box<dyn ScriptedPeer> {
        self.made.fetch_add(1, Ordering::SeqCst);
        let mut tasks = self.tasks.lock().unwrap_or_else(PoisonError::into_inner);
        let known = tasks.iter().position(|known| *known == task);
        let place = known.unwrap_or_else(|| {
            tasks.push(task);
            tasks.len() - 1
        });
        let inner = Actor {
            role: ROLES[place % ROLES.len()],
            replies: 0,
        };
        let ended = Arc::clone(&self.ended);
        Box::new(Counted { inner, ended })
    }
}

struct LosesEveryThirdAnswer {
    inner: Arc<dyn Runner>,
    accepted: AtomicUsize,
    calls: Mutex<Vec<&'static str>>,
}

impl LosesEveryThirdAnswer {
    fn over(inner: Arc<dyn Runner>) -> Arc<Self> {
        Arc::new(Self {
            inner,
            accepted: AtomicUsize::new(0),
            calls: Mutex::default(),
        })
    }

    fn note(&self, call: &'static str) {
        let mut calls = self.calls.lock().unwrap_or_else(PoisonError::into_inner);
        calls.push(call);
    }

    fn count(&self, call: &str) -> usize {
        let calls = self.calls.lock().unwrap_or_else(PoisonError::into_inner);
        calls.iter().filter(|made| **made == call).count()
    }
}

impl Runner for LosesEveryThirdAnswer {
    fn submit(&self, correlation: CorrelationId, task: TaskId) -> Result<Submitted, PortError> {
        let answer = self.inner.submit(correlation, task);
        self.note(match &answer {
            Ok(Submitted::New) => "submit New",
            Ok(Submitted::Duplicate) => "submit Duplicate",
            Err(_) => "submit Err",
        });
        let third =
            answer == Ok(Submitted::New) && self.accepted.fetch_add(1, Ordering::SeqCst) % 3 == 2;
        if third {
            let detail = "the answer of an accepted submit was lost";
            return Err(PortError::new(PortErrorKind::OutcomeUnknown, detail));
        }
        answer
    }

    fn poll(&self, run: CorrelationId, task: TaskId) -> Result<RunPoll, PortError> {
        let answer = self.inner.poll(run, task);
        self.note(match &answer {
            Ok(RunPoll::Idle) => "poll Idle",
            Ok(RunPoll::Asked { .. }) => "poll Asked",
            Ok(RunPoll::Ended(_)) => "poll Ended",
            Err(_) => "poll Err",
        });
        answer
    }

    fn answer(
        &self,
        run: CorrelationId,
        task: TaskId,
        seq: u64,
        reply: RunReply,
    ) -> Result<(), PortError> {
        let answer = self.inner.answer(run, task, seq, reply);
        self.note(if answer.is_ok() {
            "answer Ok"
        } else {
            "answer Err"
        });
        answer
    }

    fn stop(&self, run: CorrelationId, task: TaskId) -> Result<(), PortError> {
        let answer = self.inner.stop(run, task);
        self.note(if answer.is_ok() {
            "stop Ok"
        } else {
            "stop Err"
        });
        answer
    }
}

fn at() -> Timestamp {
    Timestamp::from_millis(START)
}

fn world(arrivals: usize) -> (InMemoryPorts, SourceId) {
    let ports = InMemoryPorts::new(7);
    ports.record_store().set(at());
    let scope = ScopeId::mint(at(), 1).expect("a time inside the id range");
    let compartment = CompartmentId::of(scope);
    let authority = Authority::empty().with_read(compartment);
    let budget = Budget::capped_at(Cost::from_billionths(1));
    let source = SourceId::new("feed").expect("a valid source");
    let cursor = SourceCursor::new(source.clone(), 10_000, scope, compartment, at());
    for record in [
        Record::Scope(Scope::new(scope, authority, budget, compartment, at())),
        Record::SourceCursor(cursor),
    ] {
        let put = Transaction::new().put(record, Expect::Absent);
        assert_eq!(ports.record_store().commit(put), Ok(()));
    }
    for n in 0..arrivals {
        let key = DeliveryKey::new(&format!("k-{n}")).expect("a valid key");
        let kind = EventKind::new("feed.a").expect("a valid label");
        let payload = format!("event {n}").into_bytes();
        let arrival = Arrival::new(key, kind, Vec::new(), payload);
        let _ = ports.intake().push(&source, arrival);
    }
    (ports, source)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Seen {
    passes: BTreeMap<String, usize>,
    tasks: BTreeMap<String, usize>,
    calls: BTreeMap<&'static str, usize>,
    peers_made: usize,
    peers_ended: usize,
}

const CALLS: [&str; 11] = [
    "submit New",
    "submit Duplicate",
    "submit Err",
    "poll Idle",
    "poll Asked",
    "poll Ended",
    "poll Err",
    "answer Ok",
    "answer Err",
    "stop Ok",
    "stop Err",
];

fn scenario(runner: Arc<dyn Runner>, cast: &Cast, rest: &dyn Fn()) -> Seen {
    let (ports, source) = world(ARRIVALS);
    let page = PageLimit::new(8).expect("a page of 8 rows");
    let limits = RunLimits::new(TURNS, DEADLINE_MS, page);
    let logged = LosesEveryThirdAnswer::over(runner);
    let wired: Arc<dyn Runner> = logged.clone();
    let mut worker = Worker::new(ports.ports(), wired, vec![source], limits).expect("a worker");
    let (mut now, mut idle) = (START, 0);
    let mut passes = BTreeMap::new();
    for _ in 0..PASSES {
        rest();
        let did = worker.pass().did;
        let name = match &did {
            PassKind::Relayed(turn) => format!("Relayed {:?}", turn.request),
            other => format!("{other:?}"),
        };
        *passes.entry(name).or_default() += 1;
        idle = if did == PassKind::Idle { idle + 1 } else { 0 };
        if idle == 20 {
            break;
        }
        if did == PassKind::Quiet {
            now += 1_000;
            ports.record_store().set(Timestamp::from_millis(now));
        }
    }
    drop(worker);
    rest();
    std::thread::sleep(Duration::from_millis(50));
    let mut tasks = BTreeMap::new();
    let rows = ports.record_store().scan(RecordKind::Task);
    for row in rows.expect("the store scans its tasks") {
        if let Record::Task(task) = row.into_record() {
            *tasks.entry(format!("{:?}", task.state)).or_default() += 1;
        }
    }
    let calls = CALLS.iter().map(|call| (*call, logged.count(call)));
    Seen {
        passes,
        tasks,
        calls: calls.filter(|(_, count)| *count > 0).collect(),
        peers_made: cast.made.load(Ordering::SeqCst),
        peers_ended: cast.ended.load(Ordering::SeqCst),
    }
}

fn over_the_in_memory_runner() -> Seen {
    let cast = Arc::new(Cast::default());
    let runner = InMemoryRunner::default();
    let actors = Arc::clone(&cast);
    runner.on_submit(Box::new(move |task| actors.actor(task)));
    scenario(Arc::new(runner), &cast, &|| {})
}

fn threads(cast: &Arc<Cast>) -> Box<MakePeer> {
    let actors = Arc::clone(cast);
    Box::new(move |task| peers::scripted(actors.actor(task)))
}

fn over_the_thread_runner() -> Seen {
    let cast = Arc::new(Cast::default());
    let runner = Arc::new(ThreadRunner::new(threads(&cast)));
    let resting = Arc::clone(&runner);
    scenario(runner, &cast, &|| {
        assert!(resting.rest(REST), "the peers rest")
    })
}

fn over_a_variant(fault: Fault) -> Seen {
    let cast = Arc::new(Cast::default());
    let runner = Arc::new(BrokenRunner::new(fault, threads(&cast)));
    let resting = Arc::clone(&runner);
    scenario(runner, &cast, &|| {
        assert!(resting.rest(REST), "the peers rest")
    })
}

fn show(seen: &Seen) {
    println!("    passes {:?}", seen.passes);
    println!("    tasks {:?}", seen.tasks);
    println!("    runner calls {:?}", seen.calls);
    let (made, ended) = (seen.peers_made, seen.peers_ended);
    println!("    peers made {made}, peers ended {ended}");
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Pass,
    Record,
    Replay(usize),
}

struct Tape {
    inner: Arc<dyn Entropy>,
    state: Mutex<(Mode, Vec<u128>)>,
}

impl Tape {
    fn set(&self, mode: Mode) {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).0 = mode;
    }

    fn recorded(&self) -> usize {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.1.len()
    }
}

impl Entropy for Tape {
    fn next_u128(&self) -> u128 {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let (mode, tape) = &mut *state;
        match mode {
            Mode::Pass => self.inner.next_u128(),
            Mode::Record => {
                let draw = self.inner.next_u128();
                tape.push(draw);
                draw
            }
            Mode::Replay(at) => {
                let draw = tape[*at % tape.len()];
                *at += 1;
                draw
            }
        }
    }
}

fn quitter() -> Box<dyn ScriptedPeer> {
    Box::new(Actor {
        role: Role::Quitter,
        replies: 0,
    })
}

struct Swappable(Mutex<Arc<dyn Runner>>);

impl Swappable {
    fn now(&self) -> Arc<dyn Runner> {
        Arc::clone(&self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

impl Runner for Swappable {
    fn submit(&self, correlation: CorrelationId, task: TaskId) -> Result<Submitted, PortError> {
        self.now().submit(correlation, task)
    }

    fn poll(&self, run: CorrelationId, task: TaskId) -> Result<RunPoll, PortError> {
        self.now().poll(run, task)
    }

    fn answer(
        &self,
        run: CorrelationId,
        task: TaskId,
        seq: u64,
        reply: RunReply,
    ) -> Result<(), PortError> {
        self.now().answer(run, task, seq, reply)
    }

    fn stop(&self, run: CorrelationId, task: TaskId) -> Result<(), PortError> {
        self.now().stop(run, task)
    }
}

fn repeated_wake(
    runner: Arc<dyn Runner>,
    second: Option<Arc<dyn Runner>>,
    rest: &dyn Fn(),
) -> Vec<String> {
    let (ports, source) = world(1);
    let tape = Arc::new(Tape {
        inner: Arc::clone(&ports.ports().entropy),
        state: Mutex::new((Mode::Pass, Vec::new())),
    });
    let wired = || {
        let mut wired = ports.ports();
        wired.entropy = tape.clone();
        wired
    };
    let page = PageLimit::new(8).expect("a page of 8 rows");
    let limits = RunLimits::new(TURNS, DEADLINE_MS, page);
    let values = Arc::new(Swappable(Mutex::new(runner)));
    let logged = LosesEveryThirdAnswer::over(values.clone());
    let port: Arc<dyn Runner> = logged.clone();
    let sources = vec![source];
    let mut worker = Worker::new(wired(), port.clone(), sources.clone(), limits).expect("a worker");
    let entries = || {
        let rows = ports.record_store().scan(RecordKind::TraceEntry);
        rows.map_or(0, |rows| rows.len())
    };
    let mut story = Vec::new();
    let stages = [
        (0, Mode::Pass, 1),
        (0, Mode::Record, 1),
        (0, Mode::Pass, 2),
        (31_000, Mode::Pass, 1),
        (31_000, Mode::Replay(0), 1),
        (31_000, Mode::Pass, 1),
        (62_001, Mode::Pass, 4),
    ];
    for (stage, (later, mode, passes)) in stages.into_iter().enumerate() {
        ports
            .record_store()
            .set(Timestamp::from_millis(START + later));
        tape.set(mode);
        if let (3, Some(second)) = (stage, &second) {
            drop(worker);
            *values.0.lock().unwrap_or_else(PoisonError::into_inner) = Arc::clone(second);
            worker = Worker::new(wired(), port.clone(), sources.clone(), limits)
                .expect("a second worker");
            story.push("a new worker over a second runner value".to_owned());
        }
        for _ in 0..passes {
            rest();
            let did = worker.pass().did;
            let did = match did {
                PassKind::Relayed(turn) => format!("Relayed {:?}", turn.request),
                other => format!("{other:?}"),
            };
            story.push(format!(
                "+{later} ms {mode:?}: {did}, {} trace entries",
                entries()
            ));
        }
    }
    let calls = CALLS.iter().map(|call| (*call, logged.count(call)));
    let calls: Vec<_> = calls.filter(|(_, count)| *count > 0).collect();
    story.push(format!(
        "runner calls {calls:?}; draws recorded {}",
        tape.recorded()
    ));
    story
}

#[test]
fn a_second_wake_that_mints_the_first_wakes_ids() {
    let reference = InMemoryRunner::default();
    reference.on_submit(Box::new(|_| quitter()));
    let theirs = repeated_wake(Arc::new(reference), None, &|| {});
    let value = || Arc::new(ThreadRunner::new(Box::new(|_| peers::scripted(quitter()))));
    let (first, second) = (value(), value());
    let rest = || assert!(first.rest(REST) && second.rest(REST), "the peers rest");
    let mine = repeated_wake(first.clone(), None, &rest);
    println!("  one runner value");
    for line in &mine {
        println!("    {line}");
    }
    assert_eq!(mine, theirs, "the passes and the calls over both runners");
    let (first, second) = (value(), value());
    let rest = || assert!(first.rest(REST) && second.rest(REST), "the peers rest");
    let restarted = repeated_wake(first.clone(), Some(second.clone()), &rest);
    println!("  a second runner value behind the first run");
    for line in &restarted {
        println!("    {line}");
    }
}

#[test]
fn the_worker_records_the_same_over_both_runners() {
    let reference = over_the_in_memory_runner();
    println!("  the in-memory runner");
    show(&reference);
    let mine = over_the_thread_runner();
    println!("  the thread runner");
    show(&mine);
    assert_eq!(
        mine, reference,
        "the worker's passes, the tasks, the calls and the peers"
    );
}

#[test]
fn the_worker_over_each_variant() {
    let reference = over_the_in_memory_runner();
    let mut differing = Vec::new();
    for (fault, _, what) in Fault::ALL {
        let seen = over_a_variant(*fault);
        if seen == reference {
            println!("  {fault:?}: as over the in-memory runner");
        } else {
            println!("  {fault:?}: {what}");
            show(&seen);
            differing.push(*fault);
        }
    }
    let all = Fault::ALL.len();
    println!(
        "the worker's record differs under {} of {all} variants: {differing:?}",
        differing.len()
    );
}
