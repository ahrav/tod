use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use job_wire::backend::{AskKind, Fault};
use job_wire::broken::{FLAWS, Flaw};
use job_wire::rig::{self, Event, Figures, Subject};
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{
    Expect, PageLimit, Record, RecordKind, RecordStore, Transaction,
};
use tod_core::ports::runner::{InMemoryRunner, PeerMove, ScriptedPeer};
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::{
    Authority, Budget, CompartmentId, CorrelationId, Cost, DeliveryKey, EventId, EventKind, Scope,
    ScopeId, SourceCursor, SourceId, TaskId, Timestamp, WaitState,
};
use tod_core::run::{RunReply, RunRequest};
use tod_core::verbs::{SANDBOX_TERM_MS, Step, StepEnd, ToolRequest};
use tod_kernel::{PassKind, RunLimits, Worker};

const START: u64 = 1_800_000_000_250;
const TASKS: usize = 3;
const OUTPUT: usize = 5_000;
const PASSES: usize = 20_000;
const COMMAND: &[u8] = b"\x01make check";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Plan {
    Plain,
    Armed(Event),
    EndInstance,
    CutAtCall,
    NoFinish(i64),
    Elsewhere,
    OddArrival,
    DeclineHeld,
    ResultTwice,
    Restart,
    LateSecondCall,
}

const PLANS: [Plan; 16] = [
    Plan::Plain,
    Plan::Armed(Event::LoseSubmitAnswer),
    Plan::Armed(Event::DropSubmit),
    Plan::Armed(Event::DeclineSubmit),
    Plan::Armed(Event::LoseProvisionAnswer),
    Plan::EndInstance,
    Plan::CutAtCall,
    Plan::NoFinish(0),
    Plan::NoFinish(30_000),
    Plan::NoFinish(-30_000),
    Plan::Elsewhere,
    Plan::OddArrival,
    Plan::DeclineHeld,
    Plan::ResultTwice,
    Plan::Restart,
    Plan::LateSecondCall,
];

type Notes = Arc<Mutex<Vec<String>>>;
type Hook = Arc<dyn Fn(u8) + Send + Sync>;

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
    calls: u8,
    heard: Notes,
    asked: Asked,
    pending: Vec<EventId>,
    job: Option<CorrelationId>,
    from: u64,
    reads: u8,
    refusals: u8,
    completed: bool,
    wants: usize,
}

impl Caller {
    fn say(&self, text: &str) {
        let mut heard = self.heard.lock().unwrap_or_else(PoisonError::into_inner);
        heard.push(format!("task {}: {text}", self.place));
    }

    fn ask(&mut self, asked: Asked, request: RunRequest) -> PeerMove {
        self.asked = asked;
        PeerMove::Ask(request)
    }

    fn context(&mut self) -> PeerMove {
        self.ask(Asked::Context, RunRequest::WakeContext)
    }

    fn call(&mut self) -> PeerMove {
        if let Some(hook) = &self.hook {
            hook(self.calls);
        }
        self.calls += 1;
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
            return self.context();
        };
        match reply {
            RunReply::WakeContext(context) => {
                self.pending.clone_from(&context.pending_events);
                let count = |state| {
                    context
                        .waits
                        .iter()
                        .filter(|wait| wait.state == state)
                        .count()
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
                let done = latest.filter(|wait| wait.state == WaitState::Completed);
                if let Some(wait) = done.take(1).find(|_| completed >= self.wants) {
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
                let (rendered, sum) = (bytes.len(), digest(bytes));
                let from = self.from;
                self.say(&format!(
                    "a read from {from} renders {rendered} bytes, digest {sum:016x}, to {next}"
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
            RunReply::Stepped => PeerMove::Exit,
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

#[derive(Debug, Clone, PartialEq, Eq)]
struct Seen {
    runs: Vec<String>,
    heard: Vec<String>,
    tasks: BTreeMap<String, usize>,
    waits: BTreeMap<String, usize>,
    events: BTreeMap<String, usize>,
    notes: usize,
    quiet: Figures,
    end: Figures,
    passes: usize,
}

fn at(millis: u64) -> Timestamp {
    Timestamp::from_millis(millis)
}

fn world(plan: Plan) -> (InMemoryPorts, SourceId, SourceId) {
    let ports = InMemoryPorts::new(7);
    ports.record_store().set(at(START));
    let feed = SourceId::new("feed").expect("a valid source");
    let results = SourceId::new("results").expect("a valid source");
    let mut records = Vec::new();
    let sources = [(1, &feed), (2, &results)];
    let count = if plan == Plan::Elsewhere { 2 } else { 1 };
    for (draw, source) in sources.into_iter().take(count) {
        let scope = ScopeId::mint(at(START), draw).expect("a time inside the id range");
        let home = CompartmentId::of(scope);
        let authority = Authority::empty().with_read(home);
        let budget = Budget::capped_at(Cost::from_billionths(1 << 50));
        records.push(Record::Scope(Scope::new(
            scope,
            authority,
            budget,
            home,
            at(START),
        )));
        let cursor = SourceCursor::new(source.clone(), 1 << 40, scope, home, at(START));
        records.push(Record::SourceCursor(cursor));
    }
    for record in records {
        let put = Transaction::new().put(record, Expect::Absent);
        assert_eq!(ports.record_store().commit(put), Ok(()));
    }
    for n in 0..TASKS {
        let key = DeliveryKey::new(&format!("k-{n}")).expect("a valid key");
        let kind = EventKind::new("feed.a").expect("a valid label");
        let arrival = Arrival::new(key, kind, Vec::new(), format!("event {n}").into_bytes());
        let _ = ports.intake().push(&feed, arrival);
    }
    let results = if plan == Plan::Elsewhere {
        results
    } else {
        feed.clone()
    };
    (ports, feed, results)
}

fn counted(ports: &InMemoryPorts, kind: RecordKind) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    let rows = ports.record_store().scan(kind);
    for row in rows.expect("the store scans a kind") {
        let name = match row.into_record() {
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
            Record::Note(note) => format!("cites {} rows", note.sources.len()),
            _ => "another row".to_owned(),
        };
        *counts.entry(name).or_default() += 1;
    }
    counts
}

fn digest(bytes: &[u8]) -> u64 {
    let step = |hash: u64, byte: &u8| (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, step)
}

fn hook(plan: Plan, subject: &Subject) -> Option<Hook> {
    let controls = Arc::clone(&subject.controls);
    let backend = subject.backend.clone();
    match plan {
        Plan::Armed(event) => Some(Arc::new(move |calls| {
            if calls == 0 {
                controls.arm(event);
            }
        })),
        Plan::CutAtCall => Some(Arc::new(move |calls| {
            if calls == 0 {
                controls.cut(true);
            }
        })),
        Plan::DeclineHeld => Some(Arc::new(move |calls| match (calls, &backend) {
            (0, _) => {
                controls.arm(Event::DeclineSubmit);
            }
            (1, Some(backend)) => backend.arm(AskKind::List, Fault::Decline),
            _ => {}
        })),
        _ => None,
    }
}

fn peers(plan: Plan, subject: &Subject, heard: &Notes) -> InMemoryRunner {
    let runner = InMemoryRunner::default();
    let known: Mutex<Vec<TaskId>> = Mutex::default();
    let fired = AtomicBool::new(false);
    let hook = hook(plan, subject);
    let heard = Arc::clone(heard);
    runner.on_submit(Box::new(move |task| {
        let mut known = known.lock().unwrap_or_else(PoisonError::into_inner);
        let place = known.iter().position(|seen| *seen == task);
        let place = place.unwrap_or_else(|| {
            known.push(task);
            known.len() - 1
        });
        let first = place == 0 && !fired.swap(true, Ordering::SeqCst);
        Box::new(Caller {
            place,
            hook: hook.clone().filter(|_| first),
            calls: 0,
            heard: Arc::clone(&heard),
            asked: Asked::Context,
            pending: Vec::new(),
            job: None,
            from: 0,
            reads: 0,
            refusals: 0,
            completed: false,
            wants: if plan == Plan::LateSecondCall { 2 } else { 1 },
        })
    }));
    runner
}

fn drive(subject: &Subject, plan: Plan) -> Seen {
    let (ports, feed, results) = world(plan);
    let mut controls = Arc::clone(&subject.controls);
    let mut restarted: Option<Subject> = None;
    let skew = match plan {
        Plan::NoFinish(skew) => skew,
        _ => 0,
    };
    let backend_time = |now: u64| now.checked_add_signed(skew).expect("a time in range");
    controls.set_clock(backend_time(START));
    let heard: Notes = Arc::default();
    let runner = Arc::new(peers(plan, subject, &heard));
    let mut wired = ports.ports();
    wired.compute = Arc::clone(&subject.compute);
    wired.sandbox = Arc::clone(&subject.sandbox);
    let page = PageLimit::new(8).expect("a page of 8 rows");
    let limits = RunLimits::new(300, 600_000, page);
    let sources = vec![feed, results.clone()];
    let first = Worker::new(wired, runner.clone(), sources.clone(), limits);
    let mut worker = first.expect("a worker");
    let output: Vec<u8> = (0..OUTPUT).map(|n| b"<ok>\xff\n"[n % 6]).collect();
    let (mut now, mut streak, mut idles, mut passes) = (START, 0_usize, 0_usize, 0_usize);
    let (mut runs, mut current) = (Vec::new(), Vec::new());
    let mut finished: Vec<CorrelationId> = Vec::new();
    let (mut ended, mut quiet) = (false, None);
    let (stop, coarse) = match plan {
        Plan::NoFinish(_) => (500, 10_000),
        Plan::LateSecondCall => (4_000, 1_000),
        _ => (100, 120_000),
    };
    let mut seen_at: Vec<(CorrelationId, u64)> = Vec::new();
    while passes < PASSES && streak < stop {
        passes += 1;
        let did = worker.pass().did;
        let name = match &did {
            PassKind::Relayed(turn) => match &turn.refused {
                None => format!("{:?}", turn.request),
                Some(error) => format!("{:?}!{error:?}", turn.request),
            },
            other => format!("{other:?}"),
        };
        streak = if did == PassKind::Idle { streak + 1 } else { 0 };
        if did != PassKind::Idle {
            current.push(name);
        }
        if matches!(did, PassKind::Ended(_)) {
            runs.push(current.join(" "));
            current.clear();
        }
        if !matches!(did, PassKind::Idle | PassKind::Quiet) {
            continue;
        }
        idles += 1;
        if plan == Plan::Restart && idles == 3 {
            let again = (subject.again)();
            let mut wired = ports.ports();
            wired.compute = Arc::clone(&again.compute);
            wired.sandbox = Arc::clone(&again.sandbox);
            let second = Worker::new(wired, runner.clone(), sources.clone(), limits);
            worker = second.expect("a worker");
            controls = Arc::clone(&again.controls);
            controls.set_clock(backend_time(now));
            restarted = Some(again);
        }
        let holds_results = plan == Plan::Restart && restarted.is_none();
        if streak == 39 && quiet.is_none() {
            quiet = Some(controls.figures());
        }
        for (place, (job, instance)) in controls.submitted().into_iter().enumerate() {
            let never = place == 0 && matches!(plan, Plan::NoFinish(_));
            if !seen_at.iter().any(|(seen, _)| *seen == job) {
                seen_at.push((job, now));
            }
            let first_seen = seen_at.iter().find(|(seen, _)| *seen == job);
            let age = now - first_seen.map_or(now, |(_, seen)| *seen);
            let takes = if place < TASKS {
                SANDBOX_TERM_MS - 2_000
            } else {
                5_000
            };
            let runs_on = plan == Plan::LateSecondCall && age < takes;
            if finished.contains(&job) || never || holds_results || runs_on {
                continue;
            }
            if plan == Plan::EndInstance && !ended {
                controls.end(instance);
                ended = true;
                continue;
            }
            controls.append(job, &output);
            if let Some(arrival) = controls.finish(job, b"done") {
                let arrival = if plan == Plan::OddArrival {
                    let key = DeliveryKey::new(&format!("r-{}", finished.len()));
                    let kind = EventKind::new("job.done").expect("a valid label");
                    let key = key.expect("a valid key");
                    Arrival::new(key, kind, Vec::new(), b"done".to_vec()).with_correlation_id(job)
                } else {
                    arrival
                };
                if plan == Plan::ResultTwice {
                    let _ = ports.intake().push(&results, arrival.clone());
                }
                let _ = ports.intake().push(&results, arrival);
                finished.push(job);
            }
        }
        if plan == Plan::CutAtCall && idles == 10 {
            controls.cut(false);
        }
        now += if streak >= 40 { coarse } else { 1_000 };
        ports.record_store().set(at(now));
        controls.set_clock(backend_time(now));
    }
    if !current.is_empty() {
        runs.push(current.join(" "));
    }
    drop(worker);
    drop(restarted);
    let end = controls.figures();
    let heard = heard.lock().unwrap_or_else(PoisonError::into_inner).clone();
    let notes = counted(&ports, RecordKind::Note);
    Seen {
        runs,
        heard,
        tasks: counted(&ports, RecordKind::Task),
        waits: counted(&ports, RecordKind::Wait),
        events: counted(&ports, RecordKind::Event),
        notes: notes.get("cites 1 rows").copied().unwrap_or(0),
        quiet: quiet.unwrap_or(end),
        end,
        passes,
    }
}

fn differences(base: &Seen, other: &Seen) -> Vec<String> {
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
        fields.push(format!("call notes {}", other.notes));
    }
    if base.quiet != other.quiet {
        fields.push(format!("backend when quiet {:?}", other.quiet));
    }
    if base.end != other.end {
        fields.push(format!("backend at the end {:?}", other.end));
    }
    if base.heard != other.heard {
        let place = (0..).find(|&n| base.heard.get(n) != other.heard.get(n));
        let place = place.expect("two unequal lists differ at a place");
        let line = |seen: &Seen| seen.heard.get(place).cloned().unwrap_or_default();
        let refused = other
            .heard
            .iter()
            .filter(|line| line.contains("refused"))
            .count();
        fields.push(format!(
            "heard {} lines, {refused} refusals, first at {place}: [{}] for [{}]",
            other.heard.len(),
            line(other),
            line(base)
        ));
    }
    if base.runs != other.runs {
        fields.push(format!(
            "runs {} in {} passes",
            other.runs.len(),
            other.passes
        ));
    }
    fields
}

fn row(seen: &Seen) -> String {
    let refused = seen
        .heard
        .iter()
        .filter(|line| line.contains("refused"))
        .count();
    format!(
        "tasks {:?} | waits {:?} | events {:?} | call notes {} | backend when quiet {:?} | at the end {:?} | \
         runs {} | heard {} lines, {refused} refusals | passes {}",
        seen.tasks,
        seen.waits,
        seen.events,
        seen.notes,
        seen.quiet,
        seen.end,
        seen.runs.len(),
        seen.heard.len(),
        seen.passes
    )
}

#[test]
fn the_sound_pair_and_the_in_memory_pair_leave_the_same_rows() {
    let mut unequal = Vec::new();
    for plan in PLANS.into_iter().filter(|plan| *plan != Plan::DeclineHeld) {
        let memory = drive(&rig::memory(), plan);
        let sound = drive(&rig::sound(), plan);
        println!("{plan:?} in-memory: {}", row(&memory));
        println!("{plan:?} sound:     {}", row(&sound));
        if std::env::var_os("JOB_WIRE_TRACE").is_some() {
            for line in sound.runs.iter().chain(&sound.heard) {
                println!("{plan:?} sound trace: {line}");
            }
        }
        let differ = differences(&memory, &sound);
        if !differ.is_empty() {
            println!("{plan:?} DIFFERS: {}", differ.join(" ; "));
            unequal.push(plan);
        }
    }
    assert_eq!(
        unequal,
        [Plan::Restart],
        "the two pairs leave unequal rows under the restart alone, where the in-memory pair loses its jobs"
    );
}

#[test]
fn the_rows_under_each_variant() {
    let mut moved = 0;
    for plan in PLANS {
        let sound = drive(&rig::sound(), plan);
        println!("{plan:?} sound pair: {}", row(&sound));
        for (flaw, _) in FLAWS {
            let differ = differences(&sound, &drive(&rig::broken(flaw), plan));
            if !differ.is_empty() {
                moved += 1;
                println!("{plan:?} {flaw:?}: {}", differ.join(" ; "));
            }
        }
    }
    let pairs = PLANS.len() * FLAWS.len();
    println!(
        "{moved} of {pairs} pairs of a plan and a variant leave other rows than the sound pair"
    );
    assert_eq!((moved, pairs), (86, 592), "the pairs with other rows");
}

#[test]
fn a_lost_answer_reported_unavailable_runs_a_second_job_for_one_call() {
    let plan = Plan::Armed(Event::LoseSubmitAnswer);
    let sound = drive(&rig::sound(), plan);
    let flawed = drive(&rig::broken(Flaw::LostSubmitUnavailable), plan);
    assert_eq!(
        sound.quiet.accepted, TASKS,
        "the sound pair runs one job a task"
    );
    assert_eq!(
        flawed.quiet.accepted,
        TASKS + 1,
        "the first call's job runs twice"
    );
    assert_eq!(
        flawed.waits.get("Cancelled"),
        Some(&1),
        "its first wait is cancelled"
    );
    assert_eq!(
        flawed.tasks.get("Done"),
        Some(&TASKS),
        "every task still ends done"
    );
    let handled = flawed.events.get("Handled bound tool-result");
    assert_eq!(
        handled,
        Some(&(TASKS + 1)),
        "both jobs' results are stored and handled"
    );
}

#[test]
fn a_result_through_another_compartment_completes_no_wait() {
    let seen = drive(&rig::sound(), Plan::Elsewhere);
    assert_eq!(seen.waits.get("Completed"), None, "no wait completes");
    assert_eq!(
        seen.waits.get("TimedOut"),
        Some(&(8 * TASKS)),
        "every wait times out"
    );
    let pending = seen.events.get("Pending unbound tool-result");
    assert_eq!(
        pending,
        Some(&(8 * TASKS)),
        "every result stands pending and unbound"
    );
    let refused = seen.heard.iter().filter(|line| line.contains("refused"));
    assert_eq!(refused.count(), 0, "no run hears a refusal");
}

#[test]
fn a_restart_over_the_kept_backend_cancels_no_call() {
    let kept = drive(&rig::sound(), Plan::Restart);
    assert_eq!(
        kept.waits.get("Cancelled"),
        None,
        "new adapter values find every job"
    );
    assert_eq!(
        kept.waits.get("Completed"),
        Some(&TASKS),
        "each call completes once"
    );
    let lost = drive(&rig::memory(), Plan::Restart);
    let rule = "a new in-memory pair holds no job, so each parked call is cancelled and made again";
    assert_eq!(lost.waits.get("Cancelled"), Some(&TASKS), "{rule}");
    assert_eq!(lost.waits.get("Completed"), Some(&TASKS), "{rule}");
}

#[test]
fn a_call_one_second_before_the_instances_limit_loses_its_job() {
    for seen in [rig::sound(), rig::memory()].map(|subject| drive(&subject, Plan::LateSecondCall)) {
        let cut_short = seen.waits.get("TimedOut with a term of 1000 ms");
        assert_eq!(
            cut_short,
            Some(&TASKS),
            "each second call times out a second later"
        );
        assert_eq!(
            seen.waits.get("Completed"),
            Some(&(2 * TASKS)),
            "two calls a task complete"
        );
        assert_eq!(
            seen.end.accepted,
            3 * TASKS,
            "a third job a task makes up for the lost one"
        );
        assert_eq!(seen.end.issued, 2 * TASKS as u64, "in a second instance");
    }
}
