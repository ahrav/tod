use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use job_wire::rig::{self as jobs, Figures};
use model_wire::further::Event;
use model_wire::rig as models;
use model_wire::wire::{Outcome, Rule, WireRequest};
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{Expect, Record, RecordKind, Transaction};
use tod_core::ports::runner::{InMemoryRunner, PeerMove, ScriptedPeer};
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::{
    Authority, Budget, CompartmentId, CorrelationId, Cost, DeliveryKey, EventId, EventKind, Scope,
    ScopeId, SourceCursor, SourceId, Timestamp, WaitState,
};
use tod_core::run::{RunRefusal, RunReply, RunRequest};
use tod_core::verbs::{ModelPolicy, Step, StepEnd, ToolRequest};
use worker_pair::rows::{self, Kept, Spent};
use worker_pair::shelf::Shelf;
use worker_pair::{Crew, Order, START, Site, Trace, Upset, crews as stores, drive, limits};

const TASKS: usize = 8;
const OUTPUT: usize = 5_000;
const COMMAND: &[u8] = b"\x01make check";
const TEXT: &[u8] = b"Answer in one line.\n";
const OVER: [Event; 2] = [Event::Overrun, Event::Plain];

type Heard = Arc<Mutex<BTreeMap<usize, Vec<String>>>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
    Context,
    Plan,
    Tool,
    Read,
    Presence,
    Summary,
    Step,
}

struct Both {
    place: usize,
    heard: Heard,
    asked: Asked,
    pending: Vec<EventId>,
    job: Option<CorrelationId>,
    from: u64,
    reads: u8,
    completed: bool,
}

impl Both {
    fn say(&self, text: &str) {
        let mut heard = self.heard.lock().unwrap_or_else(PoisonError::into_inner);
        heard.entry(self.place).or_default().push(text.to_owned());
    }

    fn ask(&mut self, asked: Asked, request: RunRequest) -> PeerMove {
        self.asked = asked;
        PeerMove::Ask(request)
    }

    fn model(&mut self, asked: Asked, mark: char) -> PeerMove {
        let text = format!("{asked:?} <{mark}{}>", self.place);
        self.ask(asked, RunRequest::ModelCall(text.into_bytes()))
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

    fn tool(&mut self) -> PeerMove {
        let tool = ToolRequest::new(COMMAND.to_vec());
        self.ask(Asked::Tool, RunRequest::RunTool(tool))
    }
}

impl ScriptedPeer for Both {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        let Some(reply) = reply else {
            self.say("a peer starts");
            return self.ask(Asked::Context, RunRequest::WakeContext);
        };
        match reply {
            RunReply::WakeContext(context) => {
                self.pending.clone_from(&context.pending_events);
                let of = |state| context.waits.iter().rev().find(|wait| wait.state == state);
                let (open, done) = (of(WaitState::Open), of(WaitState::Completed));
                self.say(&format!(
                    "context: {} waits, open {}, completed {}",
                    context.waits.len(),
                    open.is_some(),
                    done.is_some()
                ));
                if let Some(wait) = open {
                    self.job = Some(wait.correlation_id);
                    return self.read(0);
                }
                if let Some(wait) = done {
                    self.job = Some(wait.correlation_id);
                    self.completed = true;
                    return self.read(2_048);
                }
                if context.waits.len() >= 4 {
                    self.say("gives up");
                    return self.step(StepEnd::Finish);
                }
                self.model(Asked::Plan, 'e')
            }
            RunReply::Model(_) if self.asked == Asked::Plan => {
                self.say("Plan: Model");
                self.tool()
            }
            RunReply::Model(_) => {
                self.say("Summary: Model");
                self.step(StepEnd::Finish)
            }
            RunReply::Correlation(job) => {
                self.job = Some(*job);
                self.say("the call returns an id");
                self.read(64)
            }
            RunReply::JobLog { bytes, next } => {
                self.say(&format!("a read renders {} bytes to {next}", bytes.len()));
                self.reads += 1;
                if !self.completed {
                    return self.step(StepEnd::Park);
                }
                if *next > self.from && self.reads < 8 {
                    self.from = *next;
                    return self.read(2_048);
                }
                self.model(Asked::Summary, 'p')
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
                let recover = matches!(refusal, RunRefusal::Recover(_));
                match self.asked {
                    Asked::Plan if recover => self.tool(),
                    Asked::Summary if recover => self.step(StepEnd::Finish),
                    Asked::Read | Asked::Presence if !self.completed => self.step(StepEnd::Park),
                    _ => PeerMove::Exit,
                }
            }
            _ => PeerMove::Exit,
        }
    }
}

fn rule() -> Rule {
    Arc::new(move |request: &WireRequest| {
        let text = String::from_utf8_lossy(&request.data);
        let at = text.rfind('<')?;
        let digits = text[at + 2..].chars().take_while(char::is_ascii_digit);
        let place: usize = digits.collect::<String>().parse().ok()?;
        let event = if text[at + 1..].starts_with('e') {
            OVER[place % OVER.len()]
        } else {
            Event::Plain
        };
        models::outcome(event).or(Some(Outcome::Fixed(16)))
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Rows {
    tasks: BTreeMap<String, usize>,
    waits: BTreeMap<String, usize>,
    events: BTreeMap<String, usize>,
    notes: BTreeMap<String, usize>,
    spent: Spent,
    billed: u64,
    requests: usize,
    backend: Figures,
    heard: Vec<Vec<String>>,
    runner: BTreeMap<String, usize>,
    kept: Kept,
}

fn named(record: &Record) -> Option<String> {
    Some(match record {
        Record::Task(task) => format!("{:?}", task.state),
        Record::Wait(wait) => format!("{:?}", wait.state),
        Record::Event(event) => format!("{:?} {}", event.status, event.kind.as_str()),
        _ => return None,
    })
}

fn played(crew: Crew) -> (Rows, Trace) {
    let memory = InMemoryPorts::new(7);
    let shelf = Shelf::of(crew.disk, &memory, Path::new(env!("CARGO_TARGET_TMPDIR")));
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
    let (model, pair) = (models::sound(), jobs::sound());
    model.provider.rule(rule());
    model.provider.warm(TEXT);
    pair.controls.set_clock(START);
    let runner = Arc::new(InMemoryRunner::default());
    let heard = Heard::default();
    let (store, notes) = (shelf.store(), Arc::clone(&heard));
    runner.on_submit(Box::new(move |task| {
        Box::new(Both {
            place: rows::place_of(&*store, task, TASKS).unwrap_or(usize::MAX),
            heard: Arc::clone(&notes),
            asked: Asked::Context,
            pending: Vec::new(),
            job: None,
            from: 0,
            reads: 0,
            completed: false,
        })
    }));
    let policy = ModelPolicy::new(models::model("large"), models::rules(), TEXT.to_vec(), 8);
    let (access, compute, sandbox) = (
        Arc::clone(&model.model),
        Arc::clone(&pair.compute),
        Arc::clone(&pair.sandbox),
    );
    let site = Site {
        memory,
        shelf,
        runner,
        sources: vec![feed.clone()],
        limits: limits(300, 600_000),
        model: Some((policy, Cost::from_billionths(0))),
        wire: Arc::new(move |ports| {
            ports.model_access = Arc::clone(&access);
            ports.compute = Arc::clone(&compute);
            ports.sandbox = Arc::clone(&sandbox);
        }),
    };
    let output: Vec<u8> = (0..OUTPUT).map(|n| b"<ok>\xff\n"[n % 6]).collect();
    let controls = Arc::clone(&pair.controls);
    let intake = site.memory.intake();
    let mut finished: Vec<CorrelationId> = Vec::new();
    let mut tick = |now: u64| {
        controls.set_clock(now);
        for (job, _) in controls.submitted() {
            if finished.contains(&job) {
                continue;
            }
            controls.append(job, &output);
            if let Some(arrival) = controls.finish(job, b"done") {
                let _ = intake.push(&feed, arrival);
                finished.push(job);
            }
        }
    };
    let started = Instant::now();
    let trace = drive(&site, crew, &mut tick);
    let kept = rows::kept(&site.shelf, &trace, started);
    let mut ports = site.memory.ports();
    ports.record_store = site.shelf.store();
    let store = &*ports.record_store;
    let heard = heard.lock().unwrap_or_else(PoisonError::into_inner);
    let mut heard: Vec<Vec<String>> = heard.values().cloned().collect();
    heard.sort();
    let mut notes = BTreeMap::new();
    for text in rows::note_texts(&ports) {
        *notes.entry(text).or_default() += 1;
    }
    let rows = Rows {
        tasks: rows::counted(store, RecordKind::Task, named),
        waits: rows::counted(store, RecordKind::Wait, named),
        events: rows::counted(store, RecordKind::Event, named),
        notes,
        spent: rows::spent(store, scope),
        billed: model.provider.billed().iter().sum(),
        requests: model.provider.requests().len(),
        backend: pair.controls.figures(),
        heard,
        runner: rows::runner_rows(&site.runner, &trace.ledger),
        kept,
    };
    (rows, trace)
}

fn line(rows: &Rows, trace: &Trace) -> String {
    format!(
        "tasks {:?} | waits {:?} | events {:?} | notes {:?} | {:?} | billed {} for {} requests | backend \
         {:?} | runner {:?} | passes {} | clock steps {} | upsets {} | {:?}",
        rows.tasks,
        rows.waits,
        rows.events,
        rows.notes,
        rows.spent,
        rows.billed,
        rows.requests,
        rows.backend,
        rows.runner,
        trace.passes,
        trace.steps,
        trace.upsets,
        rows.kept
    )
}

fn count(name: &str, default: u64) -> u64 {
    let set = std::env::var(name).ok().and_then(|text| text.parse().ok());
    set.unwrap_or(default)
}

fn compare(name: &str, base: Crew, others: &[(String, Crew)]) -> usize {
    let others = &stores(base, others.to_vec());
    let (one, trace) = played(base);
    println!("{name} one worker\t{}", line(&one, &trace));
    for lines in &one.heard {
        println!("{name} one worker\ta task heard [{}]", lines.join(", "));
    }
    let mut differing = 0;
    for (label, crew) in others {
        let (two, trace) = played(*crew);
        assert_eq!(
            two.tasks, one.tasks,
            "{name} {label}: the tasks' end states"
        );
        let held = (two.spent.holds, two.spent.held);
        assert_eq!(held, (0, 0), "{name} {label}: holds left in the spend row");
        let jobs = (two.backend.accepted, one.backend.accepted);
        assert_eq!(jobs.0, jobs.1, "{name} {label}: jobs the backend accepted");
        let shared = two.runner.get("runs with calls of two workers");
        assert_eq!(
            shared,
            Some(&0),
            "{name} {label}: runs that two workers called"
        );
        let store = Kept {
            unavailable: two.kept.unavailable,
            faults: two.kept.faults.clone(),
            ..one.kept.clone()
        };
        let rest = Rows {
            kept: store,
            ..two.clone()
        };
        if one == rest {
            println!(
                "{name} {label}\tthe rows of one worker\tpasses {}\tclock steps {}\t{:?}",
                trace.passes, trace.steps, two.kept
            );
            continue;
        }
        differing += 1;
        println!("{name} {label}\t{}", line(&two, &trace));
        for lines in two.heard.iter().filter(|lines| !one.heard.contains(lines)) {
            println!("{name} {label}\ta task heard [{}]", lines.join(", "));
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
        let label = format!("two workers, {:?}", order(n));
        (label, Crew::new(2, order(n)).with(upset))
    };
    (1..=count).map(crew).collect()
}

#[test]
fn two_workers_in_seeded_orders() {
    let others = crews(count("PAIR_SEEDS", 8), Order::Seeded, Upset::None);
    let differing = compare("both", Crew::new(1, Order::Seeded(0)), &others);
    assert_eq!(differing, 0, "crews that leave other rows than one worker");
}

#[test]
fn two_workers_on_two_threads() {
    let others = crews(
        count("PAIR_THREAD_RUNS", 4),
        |_| Order::Threads,
        Upset::None,
    );
    let differing = compare("both", Crew::new(1, Order::Threads), &others);
    assert_eq!(differing, 0, "crews that leave other rows than one worker");
}

#[test]
fn a_worker_that_makes_no_pass_for_longer_than_a_lease() {
    for after in 1..=5 {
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
        let name = format!("both, a stall behind {after} relayed requests");
        compare(&name, Crew::new(1, Order::Seeded(0)).with(stall), &others);
    }
}
