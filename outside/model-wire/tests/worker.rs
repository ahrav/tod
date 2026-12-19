use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use model_wire::broken::{FLAWS, Flaw, Sentence};
use model_wire::compare::arm_stand_in;
use model_wire::further::Event;
use model_wire::rig::{self, Subject};
use tod_core::ports::intake::Arrival;
use tod_core::ports::model_access::{InMemoryModelAccess, ModelAccess};
use tod_core::ports::record_store::{
    Expect, PageLimit, Record, RecordKind, RecordStore, Transaction,
};
use tod_core::ports::runner::{InMemoryRunner, PeerMove, ScriptedPeer};
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::{
    Authority, Budget, CancelRule, CompartmentId, CorrelationId, Cost, DeliveryKey, EventKind, Key,
    Scope, ScopeId, SourceCursor, SourceId, TaskId, Timestamp, Trigger,
};
use tod_core::run::{RunRefusal, RunReply, RunRequest};
use tod_core::verbs::{ModelPolicy, Step, StepEnd, WaitRequest};
use tod_kernel::{PassKind, RunLimits, Worker};

const START: u64 = 1_800_000_000_000;
const PASSES: usize = 2_000;
const EVENTS: [Event; 12] = [
    Event::Plain,
    Event::Refuses,
    Event::Fills,
    Event::ServedBy("medium"),
    Event::RateLimited,
    Event::Capacity,
    Event::TooLong,
    Event::ServerFailed,
    Event::NoReply,
    Event::Rejected,
    Event::Denied,
    Event::OddStop,
];
const OVER: [Event; 2] = [Event::Overrun, Event::Plain];

type Arm = Arc<dyn Fn(Event) + Send + Sync>;

struct Actor {
    arm: Arm,
    event: Event,
    step: u8,
    heard: Arc<Mutex<Vec<String>>>,
}

impl Actor {
    fn note(&self, reply: &RunReply) {
        let text = match reply {
            RunReply::Model(_) => "Model".to_owned(),
            RunReply::Refused(refusal) => format!("Refused({refusal:?})"),
            _ => "another reply".to_owned(),
        };
        let mut heard = self.heard.lock().unwrap_or_else(PoisonError::into_inner);
        heard.push(format!("{:?}: {text}", self.event));
    }
}

impl ScriptedPeer for Actor {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        match (self.step, reply) {
            (0, None) => {
                (self.arm)(self.event);
                self.step = 1;
                PeerMove::Ask(RunRequest::ModelCall(b"the first question".to_vec()))
            }
            (1 | 2, Some(reply)) => {
                self.note(reply);
                let recover = matches!(reply, RunReply::Refused(RunRefusal::Recover(_)));
                if self.step == 1 && (recover || matches!(reply, RunReply::Model(_))) {
                    (self.arm)(Event::Plain);
                    self.step = 2;
                    return PeerMove::Ask(RunRequest::ModelCall(b"the second question".to_vec()));
                }
                self.step = 3;
                PeerMove::Ask(RunRequest::WakeContext)
            }
            (3, Some(RunReply::WakeContext(context))) => {
                self.step = 4;
                let handled = context.pending_events.clone();
                let step = Step::new(handled, vec![], vec![], StepEnd::Finish);
                PeerMove::Ask(RunRequest::CommitStep(step))
            }
            _ => PeerMove::Exit,
        }
    }
}

fn at() -> Timestamp {
    Timestamp::from_millis(START)
}

struct Waiter {
    arm: Arm,
    wait: WaitRequest,
    step: u8,
    heard: Notes,
}

impl ScriptedPeer for Waiter {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        if let Some(reply) = reply {
            let text = match reply {
                RunReply::Model(_) => "Model".to_owned(),
                RunReply::Refused(refusal) => format!("Refused({refusal:?})"),
                RunReply::Wait(state) => format!("Wait({state:?})"),
                _ => "another reply".to_owned(),
            };
            let mut heard = self.heard.lock().unwrap_or_else(PoisonError::into_inner);
            heard.push(text);
        }
        self.step += 1;
        match self.step {
            1 => PeerMove::Ask(RunRequest::RegisterWait(self.wait.clone())),
            2..=7 => {
                (self.arm)(Event::Overrun);
                let question = format!("question {}", self.step);
                PeerMove::Ask(RunRequest::ModelCall(question.into_bytes()))
            }
            _ => PeerMove::Exit,
        }
    }
}

fn world(arrivals: usize) -> (InMemoryPorts, SourceId, ScopeId) {
    let ports = InMemoryPorts::new(7);
    ports.record_store().set(at());
    let scope = ScopeId::mint(at(), 1).expect("a time inside the id range");
    let compartment = CompartmentId::of(scope);
    let authority = Authority::empty().with_read(compartment);
    let budget = Budget::capped_at(Cost::from_billionths(1 << 50));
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
        let arrival = Arrival::new(key, kind, Vec::new(), format!("event {n}").into_bytes());
        let _ = ports.intake().push(&source, arrival);
    }
    (ports, source, scope)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Seen {
    runs: Vec<String>,
    heard: Vec<String>,
    tasks: BTreeMap<String, usize>,
    settled: u64,
    alerts: usize,
}

fn scenario(model: Arc<dyn ModelAccess>, arm: Arm) -> Seen {
    let text = b"Answer in one line.\n".to_vec();
    let policy = ModelPolicy::new(rig::model("small"), rig::rules(), text, 64);
    scenario_of(model, arm, &EVENTS, policy)
}

type Notes = Arc<Mutex<Vec<String>>>;
type MakePeer = dyn Fn(usize, Notes) -> Box<dyn ScriptedPeer> + Send + Sync;

fn scenario_of(
    model: Arc<dyn ModelAccess>,
    arm: Arm,
    events: &'static [Event],
    policy: ModelPolicy,
) -> Seen {
    let make = move |place: usize, heard: Notes| -> Box<dyn ScriptedPeer> {
        Box::new(Actor {
            arm: Arc::clone(&arm),
            event: events[place % events.len()],
            step: 0,
            heard,
        })
    };
    drive(model, policy, 0, EVENTS.len(), Box::new(make))
}

fn drive(
    model: Arc<dyn ModelAccess>,
    policy: ModelPolicy,
    wait_budget: u64,
    arrivals: usize,
    make: Box<MakePeer>,
) -> Seen {
    let (ports, source, scope) = world(arrivals);
    let mut wired = ports.ports();
    wired.model_access = model;
    let runner = InMemoryRunner::default();
    let heard = Arc::new(Mutex::new(Vec::new()));
    let known: Mutex<Vec<TaskId>> = Mutex::default();
    let notes = Arc::clone(&heard);
    runner.on_submit(Box::new(move |task| {
        let mut known = known.lock().unwrap_or_else(PoisonError::into_inner);
        let place = known.iter().position(|seen| *seen == task);
        let place = place.unwrap_or_else(|| {
            known.push(task);
            known.len() - 1
        });
        make(place, Arc::clone(&notes))
    }));
    let page = PageLimit::new(8).expect("a page of 8 rows");
    let limits = RunLimits::new(300, 5_000, page);
    let worker = Worker::new(wired, Arc::new(runner), vec![source], limits).expect("a worker");
    let mut worker = worker.with_model(policy, Cost::from_billionths(wait_budget));
    let (mut now, mut idle) = (START, 0);
    let (mut runs, mut current) = (Vec::new(), Vec::new());
    for _ in 0..PASSES {
        let did = worker.pass().did;
        let name = match &did {
            PassKind::Relayed(turn) => match &turn.refused {
                None => format!("{:?}", turn.request),
                Some(error) => format!("{:?}!{error:?}", turn.request),
            },
            other => format!("{other:?}"),
        };
        idle = if did == PassKind::Idle { idle + 1 } else { 0 };
        if idle == 20 {
            break;
        }
        if did == PassKind::Quiet {
            now += 1_000;
            ports.record_store().set(Timestamp::from_millis(now));
        }
        if did != PassKind::Idle {
            current.push(name);
        }
        if matches!(did, PassKind::Ended(_)) {
            runs.push(current.join(" "));
            current.clear();
        }
    }
    if !current.is_empty() {
        runs.push(current.join(" "));
    }
    drop(worker);
    let mut tasks = BTreeMap::new();
    let rows = ports.record_store().scan(RecordKind::Task);
    for row in rows.expect("the store scans its tasks") {
        if let Record::Task(task) = row.into_record() {
            *tasks.entry(format!("{:?}", task.state)).or_default() += 1;
        }
    }
    let row = ports
        .record_store()
        .get(&Key::Spend(scope))
        .expect("a read");
    let settled = match row.map(|row| row.into_record()) {
        Some(Record::Spend(spend)) => spend.settled.billionths(),
        _ => 0,
    };
    let heard = heard.lock().unwrap_or_else(PoisonError::into_inner).clone();
    let alerts = ports.record_store().scan(RecordKind::Note);
    let alerts = alerts.expect("the store scans its notes").len();
    Seen {
        runs,
        heard,
        tasks,
        settled,
        alerts,
    }
}

fn over(subject: &Subject) -> Seen {
    let provider = subject.provider.clone();
    scenario(
        subject.model.clone(),
        Arc::new(move |event| rig::arm(&provider, event)),
    )
}

fn show(name: &str, seen: &Seen) {
    for (run, event) in seen.runs.iter().zip(EVENTS.iter().cycle()) {
        println!("{name}\t{event:?}\t{run}");
    }
    println!("{name}\theard {:?}", seen.heard);
    println!("{name}\ttasks {:?}, settled {}", seen.tasks, seen.settled);
}

#[test]
fn the_worker_over_the_wire_adapter_and_the_stand_in() {
    let stand_in = Arc::new(InMemoryModelAccess::new(11));
    let armed = Arc::clone(&stand_in);
    let theirs = scenario(stand_in, Arc::new(move |event| arm_stand_in(&armed, event)));
    let subject = rig::sound();
    let ours = over(&subject);
    show("in-memory", &theirs);
    show("the wire adapter", &ours);
    let both = EVENTS.len() - 1;
    assert_eq!(ours.runs[..both], theirs.runs[..both]);
    let shared = |seen: &Seen| {
        let heard = seen
            .heard
            .iter()
            .filter(|line| !line.starts_with("OddStop"));
        heard.cloned().collect::<Vec<String>>()
    };
    assert_eq!(shared(&ours), shared(&theirs));
    let billed: u64 = subject.provider.billed().iter().sum();
    let requests = subject.provider.requests().len();
    println!("the wire adapter\tthe provider billed {billed} for {requests} requests");
    assert!(billed <= ours.settled);
}

#[test]
fn the_worker_under_a_bill_above_the_quote() {
    let subjects = [
        ("the wire adapter", rig::sound()),
        (
            "PassesABillAboveTheQuote",
            rig::broken(Flaw::PassesABillAboveTheQuote),
        ),
    ];
    for (name, subject) in subjects {
        let provider = subject.provider.clone();
        let arm: Arm = Arc::new(move |event| rig::arm(&provider, event));
        let text = b"Answer in one line.\n".to_vec();
        let policy = ModelPolicy::new(rig::model("large"), rig::rules(), text, 8);
        let seen = scenario_of(subject.model.clone(), arm, &OVER, policy);
        for (run, event) in seen.runs.iter().zip(OVER.iter().cycle()) {
            println!("{name}\t{event:?}\t{run}");
        }
        println!("{name}\theard {:?}", seen.heard);
        let billed: u64 = subject.provider.billed().iter().sum();
        let requests = subject.provider.requests().len();
        println!(
            "{name}\ttasks {:?}, settled {}, billed {billed} for {requests} requests, {} notes",
            seen.tasks, seen.settled, seen.alerts
        );
    }
}

#[test]
fn a_wait_budget_under_bills_above_the_quote() {
    const BUDGET: u64 = 600_000;
    let subjects = [
        ("the wire adapter", rig::sound()),
        (
            "PassesABillAboveTheQuote",
            rig::broken(Flaw::PassesABillAboveTheQuote),
        ),
    ];
    for (name, subject) in subjects {
        let provider = subject.provider.clone();
        let arm: Arm = Arc::new(move |event| rig::arm(&provider, event));
        let text = b"Answer in one line.\n".to_vec();
        let policy = ModelPolicy::new(rig::model("large"), rig::rules(), text, 8);
        let make = move |place: usize, heard: Notes| -> Box<dyn ScriptedPeer> {
            let id = CorrelationId::mint(at(), 100 + place as u128);
            let id = id.expect("a time inside the id range");
            let deadline = Timestamp::from_millis(START + 3_600_000);
            let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
            Box::new(Waiter {
                arm: Arc::clone(&arm),
                wait: WaitRequest::new(id, trigger, deadline, rule),
                step: 0,
                heard,
            })
        };
        let seen = drive(subject.model.clone(), policy, BUDGET, 1, Box::new(make));
        println!("{name}\t{}", seen.runs.join(" | "));
        println!("{name}\theard {:?}", seen.heard);
        let billed: u64 = subject.provider.billed().iter().sum();
        let requests = subject.provider.requests().len();
        println!(
            "{name}\ta wait budget of {BUDGET}: settled {}, billed {billed} for {requests} requests, {} notes",
            seen.settled, seen.alerts
        );
    }
}

#[test]
fn the_worker_over_each_variant() {
    let base = over(&rig::sound());
    let mut changed = Vec::new();
    for (flaw, sentence) in FLAWS {
        let subject = rig::broken(flaw);
        let seen = over(&subject);
        let billed: u64 = subject.provider.billed().iter().sum();
        let requests = subject.provider.requests().len();
        let runs = seen.runs.iter().zip(&base.runs).zip(EVENTS);
        let differ: Vec<_> = runs.filter(|((ours, theirs), _)| ours != theirs).collect();
        let same = differ.is_empty() && seen.heard == base.heard && seen.tasks == base.tasks;
        if !same && sentence != Sentence::Guess {
            changed.push(flaw);
        }
        println!(
            "{sentence:?}\t{flaw:?}\t{} runs differ\ttasks {:?}\tsettled {}\tbilled {billed}\trequests {requests}",
            differ.len(),
            seen.tasks,
            seen.settled
        );
        for ((ours, theirs), event) in differ {
            println!("\t{event:?}: {theirs} -> {ours}");
        }
        let heard = seen.heard.iter().filter(|line| !base.heard.contains(line));
        let heard: Vec<&String> = heard.collect();
        if !heard.is_empty() {
            println!("\theard other than over the sound adapter: {heard:?}");
        }
    }
    let count = changed.len();
    println!(
        "stated variants under which a run, a reply or a task state differs: {count} {changed:?}"
    );
}
