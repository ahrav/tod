use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use job_wire::rig::{self, Controls, Event, Figures};
use tod_core::port_error::PortError;
use tod_core::ports::compute::{Compute, Instance, LiveInstance};
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{Expect, Record, RecordKind, Transaction};
use tod_core::ports::runner::{InMemoryRunner, PeerMove, ScriptedPeer};
use tod_core::ports::sandbox::{
    JobLog, Presence, Recovery, ResourceHandle, ResourceKind, Sandbox, Submitted,
};
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::{
    Authority, Budget, CompartmentId, CorrelationId, Cost, DeliveryKey, EventId, EventKind, Scope,
    ScopeId, SourceCursor, SourceId, TaskId, Timestamp, WaitState,
};
use tod_core::run::{RunReply, RunRequest};
use tod_core::verbs::{SANDBOX_TERM_MS, Step, StepEnd, ToolRequest};
use worker_pair::rows::{self, Kept};
use worker_pair::shelf::Shelf;
use worker_pair::{Crew, Gate, Order, START, Site, Trace, Upset, crews as stores, drive, limits};

const TASKS: usize = 6;
const OUTPUT: usize = 5_000;
const COMMAND: &[u8] = b"\x01make check";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Plan {
    Plain,
    Armed(Event),
    EndInstance,
    CutAtCall,
    ResultTwice,
    SlowSubmit,
    SlowProvision,
}

const PLANS: [Plan; 8] = [
    Plan::Plain,
    Plan::Armed(Event::LoseSubmitAnswer),
    Plan::Armed(Event::DropSubmit),
    Plan::Armed(Event::DeclineSubmit),
    Plan::Armed(Event::LoseProvisionAnswer),
    Plan::EndInstance,
    Plan::CutAtCall,
    Plan::ResultTwice,
];

type Heard = Arc<Mutex<BTreeMap<usize, Vec<String>>>>;
type Hook = Arc<dyn Fn() + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
    Context,
    Tool,
    Read,
    Presence,
    Step,
}

struct Caller {
    place: usize,
    hook: Option<Hook>,
    heard: Heard,
    asked: Asked,
    pending: Vec<EventId>,
    job: Option<CorrelationId>,
    from: u64,
    reads: u8,
    refusals: u8,
    completed: bool,
}

impl Caller {
    fn say(&self, text: &str) {
        let mut heard = self.heard.lock().unwrap_or_else(PoisonError::into_inner);
        heard.entry(self.place).or_default().push(text.to_owned());
    }

    fn ask(&mut self, asked: Asked, request: RunRequest) -> PeerMove {
        self.asked = asked;
        PeerMove::Ask(request)
    }

    fn context(&mut self) -> PeerMove {
        self.ask(Asked::Context, RunRequest::WakeContext)
    }

    fn call(&mut self) -> PeerMove {
        if let Some(hook) = self.hook.take() {
            hook();
        }
        let tool = ToolRequest::new(COMMAND.to_vec());
        self.ask(Asked::Tool, RunRequest::RunTool(tool))
    }

    fn read(&mut self, max: u32) -> PeerMove {
        let job = self.job.expect("a job to read");
        let from = self.from;
        let asked = if max == 0 {
            Asked::Presence
        } else {
            Asked::Read
        };
        self.ask(asked, RunRequest::JobRead { job, from, max })
    }

    fn step(&mut self, then: StepEnd) -> PeerMove {
        let step = Step::new(self.pending.clone(), vec![], vec![], then);
        self.ask(Asked::Step, RunRequest::CommitStep(step))
    }
}

impl ScriptedPeer for Caller {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        let Some(reply) = reply else {
            self.say("a peer starts");
            return self.context();
        };
        match reply {
            RunReply::WakeContext(context) => {
                self.pending.clone_from(&context.pending_events);
                let count = |state| {
                    let waits = context.waits.iter();
                    waits.filter(|wait| wait.state == state).count()
                };
                let states = [
                    WaitState::Open,
                    WaitState::Completed,
                    WaitState::Cancelled,
                    WaitState::TimedOut,
                ];
                let [open, completed, cancelled, timed_out] = states.map(count);
                let pending = self.pending.len();
                self.say(&format!(
                    "context: {open} open, {completed} completed, {cancelled} cancelled, {timed_out} timed \
                     out, {pending} pending"
                ));
                let first = |state| context.waits.iter().find(|wait| wait.state == state);
                if let Some(wait) = first(WaitState::Open) {
                    self.job = Some(wait.correlation_id);
                    return self.read(0);
                }
                let latest = context.waits.iter().rev();
                let mut done = latest.filter(|wait| wait.state == WaitState::Completed);
                if let Some(wait) = done.next() {
                    self.job = Some(wait.correlation_id);
                    self.completed = true;
                    return self.read(2_048);
                }
                if context.waits.len() >= 8 {
                    self.say("gives up");
                    return self.step(StepEnd::Finish);
                }
                self.call()
            }
            RunReply::Correlation(job) => {
                self.job = Some(*job);
                self.say("the call returns an id");
                self.read(64)
            }
            RunReply::JobLog { bytes, next } => {
                let (rendered, from) = (bytes.len(), self.from);
                self.say(&format!(
                    "a read from {from} renders {rendered} bytes to {next}"
                ));
                self.reads += 1;
                if !self.completed {
                    return self.step(StepEnd::Park);
                }
                if *next > self.from && self.reads < 8 {
                    self.from = *next;
                    return self.read(2_048);
                }
                self.step(StepEnd::Finish)
            }
            RunReply::Presence(presence) => {
                self.say(&format!("the job reads {presence:?}"));
                self.step(StepEnd::Park)
            }
            RunReply::Stepped => {
                self.say("Stepped");
                PeerMove::Exit
            }
            RunReply::Refused(refusal) => {
                self.say(&format!("{:?} is refused as {refusal:?}", self.asked));
                self.refusals += 1;
                match self.asked {
                    _ if self.refusals > 3 => PeerMove::Exit,
                    Asked::Tool if self.refusals > 1 => PeerMove::Exit,
                    Asked::Tool => self.call(),
                    Asked::Read if self.completed => self.step(StepEnd::Finish),
                    Asked::Read | Asked::Presence => self.step(StepEnd::Park),
                    Asked::Step | Asked::Context => self.context(),
                }
            }
            _ => PeerMove::Exit,
        }
    }
}

struct Slow {
    compute: Arc<dyn Compute>,
    sandbox: Arc<dyn Sandbox>,
    plan: Plan,
    gate: Gate,
}

impl Compute for Slow {
    fn provision(&self, owner: TaskId, until: Timestamp) -> Result<Instance, PortError> {
        if self.plan == Plan::SlowProvision {
            self.gate.pass();
        }
        self.compute.provision(owner, until)
    }

    fn held(&self, owner: TaskId) -> Result<Vec<LiveInstance>, PortError> {
        self.compute.held(owner)
    }

    fn release(&self, instance: Instance) -> Result<(), PortError> {
        self.compute.release(instance)
    }
}

impl Sandbox for Slow {
    fn submit(
        &self,
        sandbox: Instance,
        correlation: CorrelationId,
        command: &[u8],
    ) -> Result<Submitted, PortError> {
        if self.plan == Plan::SlowSubmit {
            self.gate.pass();
        }
        self.sandbox.submit(sandbox, correlation, command)
    }

    fn log(&self, job: CorrelationId, from: u64, max: usize) -> Result<JobLog, PortError> {
        self.sandbox.log(job, from, max)
    }

    fn recovery(&self, kind: ResourceKind) -> Recovery {
        self.sandbox.recovery(kind)
    }

    fn probe(&self, handle: ResourceHandle) -> Presence {
        self.sandbox.probe(handle)
    }
}

struct Stage {
    site: Site,
    heard: Heard,
    subject: rig::Subject,
    feed: SourceId,
}

fn hook(plan: Plan, controls: &Arc<dyn Controls>) -> Option<Hook> {
    let controls = Arc::clone(controls);
    match plan {
        Plan::Armed(event) => Some(Arc::new(move || {
            controls.arm(event);
        })),
        _ => None,
    }
}

fn stage(plan: Plan, disk: bool) -> Stage {
    let memory = InMemoryPorts::new(7);
    let shelf = Shelf::of(disk, &memory, Path::new(env!("CARGO_TARGET_TMPDIR")));
    let at = Timestamp::from_millis(START);
    shelf.set(START);
    let feed = SourceId::new("feed").expect("a valid source");
    let scope = ScopeId::mint(at, 1).expect("a time inside the id range");
    let home = CompartmentId::of(scope);
    let authority = Authority::empty().with_read(home);
    let budget = Budget::capped_at(Cost::from_billionths(1 << 50));
    let cursor = SourceCursor::new(feed.clone(), 1 << 40, scope, home, at);
    for record in [
        Record::Scope(Scope::new(scope, authority, budget, home, at)),
        Record::SourceCursor(cursor),
    ] {
        let put = Transaction::new().put(record, Expect::Absent);
        assert_eq!(shelf.store().commit(put), Ok(()));
    }
    for place in 0..TASKS {
        let key = DeliveryKey::new(&format!("k-{place}")).expect("a valid key");
        let kind = EventKind::new("feed.a").expect("a valid label");
        let arrival = Arrival::new(key, kind, Vec::new(), rows::payload(place));
        let _ = memory.intake().push(&feed, arrival);
    }
    let subject = rig::sound();
    subject.controls.set_clock(START);
    if plan == Plan::CutAtCall {
        subject.controls.cut(true);
    }
    let runner = Arc::new(InMemoryRunner::default());
    let heard = Heard::default();
    let hook = hook(plan, &subject.controls);
    let fired = AtomicBool::new(false);
    let (store, notes) = (shelf.store(), Arc::clone(&heard));
    runner.on_submit(Box::new(move |task| {
        let place = rows::place_of(&*store, task, TASKS).unwrap_or(usize::MAX);
        let first = !fired.swap(true, Ordering::SeqCst);
        Box::new(Caller {
            place,
            hook: hook.clone().filter(|_| first),
            heard: Arc::clone(&notes),
            asked: Asked::Context,
            pending: Vec::new(),
            job: None,
            from: 0,
            reads: 0,
            refusals: 0,
            completed: false,
        })
    }));
    let seen = Arc::clone(&heard);
    let taken_over = move || {
        let heard = seen.lock().unwrap_or_else(PoisonError::into_inner);
        let starts =
            |lines: &Vec<String>| lines.iter().filter(|line| *line == "a peer starts").count();
        heard.values().any(|lines| starts(lines) > 1)
    };
    let slow = Arc::new(Slow {
        compute: Arc::clone(&subject.compute),
        sandbox: Arc::clone(&subject.sandbox),
        plan,
        gate: Gate {
            shelf: shelf.clone(),
            fired: AtomicBool::new(false),
            jump_ms: 35_000,
            until: Box::new(taken_over),
            bound: Duration::from_millis(500),
        },
    });
    let site = Site {
        memory,
        shelf,
        runner,
        sources: vec![feed.clone()],
        limits: limits(300, 600_000),
        model: None,
        wire: Arc::new(move |ports| {
            ports.compute = slow.clone();
            ports.sandbox = slow.clone();
        }),
    };
    Stage {
        site,
        heard,
        subject,
        feed,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Rows {
    tasks: BTreeMap<String, usize>,
    waits: BTreeMap<String, usize>,
    events: BTreeMap<String, usize>,
    notes: usize,
    backend: Figures,
    heard: Vec<Vec<String>>,
    runner: BTreeMap<String, usize>,
    kept: Kept,
}

fn named(record: &Record) -> Option<String> {
    Some(match record {
        Record::Task(task) => format!("{:?}", task.state),
        Record::Wait(wait) => {
            let term = wait.deadline.as_millis() - wait.created_at.as_millis();
            if term == SANDBOX_TERM_MS {
                format!("{:?}", wait.state)
            } else {
                format!("{:?} with a term of {term} ms", wait.state)
            }
        }
        Record::Event(event) => {
            let bound = if event.task.is_some() {
                "bound"
            } else {
                "unbound"
            };
            format!("{:?} {bound} {}", event.status, event.kind.as_str())
        }
        _ => return None,
    })
}

fn played(plan: Plan, crew: Crew) -> (Rows, Trace) {
    let stage = stage(plan, crew.disk);
    let output: Vec<u8> = (0..OUTPUT).map(|n| b"<ok>\xff\n"[n % 6]).collect();
    let controls = Arc::clone(&stage.subject.controls);
    let intake = stage.site.memory.intake();
    let mut finished: Vec<CorrelationId> = Vec::new();
    let (mut ended, mut ticks) = (false, 0_usize);
    let mut tick = |now: u64| {
        ticks += 1;
        controls.set_clock(now);
        for (job, instance) in controls.submitted() {
            if finished.contains(&job) {
                continue;
            }
            if plan == Plan::EndInstance && !ended {
                controls.end(instance);
                ended = true;
                continue;
            }
            controls.append(job, &output);
            if let Some(arrival) = controls.finish(job, b"done") {
                if plan == Plan::ResultTwice {
                    let _ = intake.push(&stage.feed, arrival.clone());
                }
                let _ = intake.push(&stage.feed, arrival);
                finished.push(job);
            }
        }
        if plan == Plan::CutAtCall && ticks == 10 {
            controls.cut(false);
        }
    };
    let started = Instant::now();
    let trace = drive(&stage.site, crew, &mut tick);
    let kept = rows::kept(&stage.site.shelf, &trace, started);
    let mut ports = stage.site.memory.ports();
    ports.record_store = stage.site.shelf.store();
    let store = &*ports.record_store;
    let heard = stage.heard.lock().unwrap_or_else(PoisonError::into_inner);
    let mut heard: Vec<Vec<String>> = heard.values().cloned().collect();
    heard.sort();
    let rows = Rows {
        tasks: rows::counted(store, RecordKind::Task, named),
        waits: rows::counted(store, RecordKind::Wait, named),
        events: rows::counted(store, RecordKind::Event, named),
        notes: rows::note_texts(&ports).len(),
        backend: stage.subject.controls.figures(),
        heard,
        runner: rows::runner_rows(&stage.site.runner, &trace.ledger),
        kept,
    };
    (rows, trace)
}

fn line(rows: &Rows, trace: &Trace) -> String {
    format!(
        "tasks {:?} | waits {:?} | events {:?} | notes {} | backend {:?} | runner {:?} | passes {} | clock \
         steps {} | upsets {} | {:?}",
        rows.tasks,
        rows.waits,
        rows.events,
        rows.notes,
        rows.backend,
        rows.runner,
        trace.passes,
        trace.steps,
        trace.upsets,
        rows.kept
    )
}

fn differences(base: &Rows, other: &Rows) -> Vec<String> {
    let mut fields = Vec::new();
    if base.tasks != other.tasks {
        fields.push(format!("tasks {:?}", other.tasks));
    }
    if base.waits != other.waits {
        fields.push(format!("waits {:?}", other.waits));
    }
    if base.events != other.events {
        fields.push(format!("events {:?}", other.events));
    }
    if base.notes != other.notes {
        fields.push(format!("notes {}", other.notes));
    }
    if base.backend != other.backend {
        fields.push(format!("backend {:?}", other.backend));
    }
    if base.runner != other.runner {
        fields.push(format!("runner {:?}", other.runner));
    }
    if !other.kept.faults.is_empty() || base.kept.unavailable != other.kept.unavailable {
        fields.push(format!("the store: {:?}", other.kept));
    }
    if base.heard != other.heard {
        let unseen = other
            .heard
            .iter()
            .filter(|lines| !base.heard.contains(lines));
        let unseen: Vec<String> = unseen.map(|lines| lines.join(", ")).collect();
        fields.push(format!("a task heard [{}]", unseen.join("] and [")));
    }
    fields
}

fn count(name: &str, default: u64) -> u64 {
    let set = std::env::var(name).ok().and_then(|text| text.parse().ok());
    set.unwrap_or(default)
}

fn compare(name: &str, plan: Plan, base: Crew, others: &[(String, Crew)]) -> usize {
    let others = &stores(base, others.to_vec());
    let (one, trace) = played(plan, base);
    println!("{name} one worker\t{}", line(&one, &trace));
    for lines in &one.heard {
        println!("{name} one worker\ta task heard [{}]", lines.join(", "));
    }
    let mut differing = 0;
    for (label, crew) in others {
        let (two, trace) = played(plan, *crew);
        let differ = differences(&one, &two);
        assert_eq!(
            two.tasks, one.tasks,
            "{name} {label}: the tasks' end states"
        );
        let jobs = (two.backend.accepted, one.backend.accepted);
        assert_eq!(jobs.0, jobs.1, "{name} {label}: jobs the backend accepted");
        let shared = two.runner.get("runs with calls of two workers");
        assert_eq!(
            shared,
            Some(&0),
            "{name} {label}: runs that two workers called"
        );
        if differ.is_empty() {
            println!(
                "{name} {label}\tthe rows of one worker\tpasses {}\tclock steps {}\t{:?}",
                trace.passes, trace.steps, two.kept
            );
            continue;
        }
        differing += 1;
        println!("{name} {label}\t{}", line(&two, &trace));
        println!("{name} {label}\tDIFFERS: {}", differ.join(" ; "));
        if std::env::var_os("PAIR_TRACE").is_some() {
            for (worker, runs) in trace.runs.iter().enumerate() {
                for run in runs {
                    println!("{name} {label}\tworker {worker}\t{run}");
                }
            }
        }
    }
    println!(
        "{name}: {differing} of {} crews leave other rows than one worker",
        others.len()
    );
    differing
}

fn crews(count: u64, order: impl Fn(u64) -> Order, upset: Upset) -> Vec<(String, Crew)> {
    let crew = |n| {
        (
            format!("two workers, {:?}", order(n)),
            Crew::new(2, order(n)).with(upset),
        )
    };
    (1..=count).map(crew).collect()
}

#[test]
fn two_workers_in_seeded_orders() {
    let others = crews(count("PAIR_SEEDS", 8), Order::Seeded, Upset::None);
    for plan in PLANS {
        let differing = compare(
            &format!("{plan:?}"),
            plan,
            Crew::new(1, Order::Seeded(0)),
            &others,
        );
        assert_eq!(differing, 0, "{plan:?}: crews that leave other rows");
    }
}

#[test]
fn two_workers_on_two_threads() {
    let others = crews(
        count("PAIR_THREAD_RUNS", 4),
        |_| Order::Threads,
        Upset::None,
    );
    for plan in PLANS {
        let differing = compare(
            &format!("{plan:?}"),
            plan,
            Crew::new(1, Order::Threads),
            &others,
        );
        assert_eq!(differing, 0, "{plan:?}: crews that leave other rows");
    }
}

#[test]
fn a_worker_that_makes_no_pass_for_longer_than_a_lease() {
    for after in 1..=4 {
        let stall = Upset::Stall {
            worker: 0,
            after,
            for_ms: 35_000,
        };
        let mut others = crews(count("PAIR_SEEDS", 8), Order::Seeded, stall);
        others.extend(crews(
            count("PAIR_THREAD_RUNS", 4),
            |_| Order::Threads,
            stall,
        ));
        let name = format!("Plain, a stall behind {after} relayed requests");
        compare(
            &name,
            Plan::Plain,
            Crew::new(1, Order::Seeded(0)).with(stall),
            &others,
        );
    }
}

#[test]
fn a_worker_value_replaced_in_the_middle_of_its_run() {
    for (after, stop) in [(2, true), (2, false), (3, true), (3, false)] {
        let replace = Upset::Replace {
            worker: 0,
            after,
            stop,
        };
        let others = crews(count("PAIR_SEEDS", 8), Order::Seeded, replace);
        let name = format!(
            "Plain, a new worker value behind {after} requests, the old one dropped: {stop}"
        );
        compare(
            &name,
            Plan::Plain,
            Crew::new(1, Order::Seeded(0)).with(replace),
            &others,
        );
    }
}

#[test]
fn a_port_call_that_outlasts_its_lease() {
    let others = crews(
        count("PAIR_THREAD_RUNS", 4),
        |_| Order::Threads,
        Upset::None,
    );
    for plan in [Plan::SlowSubmit, Plan::SlowProvision] {
        compare(
            &format!("{plan:?}"),
            plan,
            Crew::new(1, Order::Threads),
            &others,
        );
    }
}
