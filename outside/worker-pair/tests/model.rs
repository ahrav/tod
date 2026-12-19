use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use model_wire::further::Event;
use model_wire::rig::{self, Subject};
use model_wire::wire::{Outcome, Rule, WireRequest};
use tod_core::port_error::PortError;
use tod_core::ports::intake::Arrival;
use tod_core::ports::model_access::{
    ModelAccess, ModelAnswer, ModelError, ModelRequest, Submitted,
};
use tod_core::ports::record_store::{Expect, Record, RecordKind, Transaction};
use tod_core::ports::runner::{InMemoryRunner, PeerMove, ScriptedPeer};
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::{
    Authority, Budget, CompartmentId, CorrelationId, Cost, DeliveryKey, EventKind, ModelVersion,
    Scope, ScopeId, SourceCursor, SourceId, Timestamp,
};
use tod_core::run::{RunRefusal, RunReply, RunRequest};
use tod_core::verbs::{ModelPolicy, Step, StepEnd};
use worker_pair::rows::{self, Kept, Spent};
use worker_pair::shelf::Shelf;
use worker_pair::{Crew, Gate, Order, START, Site, Trace, Upset, crews, drive, limits, on_disk};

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
const ALL_OVER: [Event; 1] = [Event::Overrun];
const ROOMY: u64 = 1 << 50;
const MEET: Duration = Duration::from_millis(20);
const TEXT: &[u8] = b"Answer in one line.\n";

type Heard = Arc<Mutex<BTreeMap<usize, Vec<String>>>>;

struct Asker {
    place: usize,
    asks: u8,
    asked: u8,
    done: bool,
    heard: Heard,
}

impl Asker {
    fn hears(&self, line: String) {
        let mut heard = self.heard.lock().unwrap_or_else(PoisonError::into_inner);
        heard.entry(self.place).or_default().push(line);
    }

    fn ask(&mut self) -> PeerMove {
        self.asked += 1;
        let mark = if self.asked == 1 { 'e' } else { 'p' };
        let text = format!("question {} <{mark}{}>", self.asked, self.place);
        PeerMove::Ask(RunRequest::ModelCall(text.into_bytes()))
    }
}

impl ScriptedPeer for Asker {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        let Some(reply) = reply else {
            self.hears("a peer starts".to_owned());
            return self.ask();
        };
        match reply {
            RunReply::Model(_) | RunReply::Refused(_) if !self.done => {
                let goes_on = match reply {
                    RunReply::Model(_) => {
                        self.hears("Model".to_owned());
                        true
                    }
                    RunReply::Refused(refusal) => {
                        self.hears(format!("Refused({refusal:?})"));
                        matches!(refusal, RunRefusal::Recover(_))
                    }
                    _ => false,
                };
                if goes_on && self.asked < self.asks {
                    return self.ask();
                }
                self.done = true;
                PeerMove::Ask(RunRequest::WakeContext)
            }
            RunReply::WakeContext(context) => {
                let handled = context.pending_events.clone();
                let step = Step::new(handled, vec![], vec![], StepEnd::Finish);
                PeerMove::Ask(RunRequest::CommitStep(step))
            }
            RunReply::Stepped => {
                self.hears("Stepped".to_owned());
                PeerMove::Exit
            }
            other => {
                self.hears(format!("ends on {other:?}"));
                PeerMove::Exit
            }
        }
    }
}

fn rule(events: &'static [Event], later: Event) -> Rule {
    Arc::new(move |request: &WireRequest| {
        let text = String::from_utf8_lossy(&request.data);
        let at = text.rfind('<')?;
        let digits = text[at + 2..].chars().take_while(char::is_ascii_digit);
        let place: usize = digits.collect::<String>().parse().ok()?;
        let first = text[at + 1..].starts_with('e');
        let event = if first {
            events[place % events.len()]
        } else {
            later
        };
        rig::outcome(event).or(Some(Outcome::Fixed(16)))
    })
}

#[derive(Debug, Clone, Copy)]
struct Play {
    arrivals: usize,
    cap: u64,
    model: &'static str,
    max_output: u32,
    asks: u8,
    events: &'static [Event],
    compared: Compared,
    slow: bool,
    meet: bool,
    later: Event,
}

const PLAIN: Play = Play {
    arrivals: 12,
    cap: ROOMY,
    model: "small",
    max_output: 64,
    asks: 2,
    events: &EVENTS,
    compared: Compared::ButBills,
    slow: false,
    meet: false,
    later: Event::Plain,
};
const OVERRUN: Play = Play {
    arrivals: 12,
    cap: ROOMY,
    model: "large",
    max_output: 8,
    asks: 2,
    events: &OVER,
    compared: Compared::All,
    slow: false,
    meet: false,
    later: Event::Plain,
};
const CAPPED: Play = Play {
    arrivals: 6,
    cap: 1_500_000,
    model: "large",
    max_output: 8,
    asks: 6,
    events: &ALL_OVER,
    compared: Compared::Sums,
    slow: false,
    meet: false,
    later: Event::Plain,
};

const ALIKE: Play = Play {
    slow: false,
    ..SLOW
};
const SLOW: Play = Play {
    arrivals: 12,
    cap: ROOMY,
    model: "large",
    max_output: 8,
    asks: 2,
    events: &ALL_OVER,
    compared: Compared::All,
    slow: true,
    meet: false,
    later: Event::Plain,
};

const DEAR: Play = Play {
    cap: 1_400_000,
    later: Event::Overrun,
    ..CAPPED
};
const DEAR_MET: Play = Play { meet: true, ..DEAR };
const CAPPED_MET: Play = Play {
    meet: true,
    ..CAPPED
};
const OVERRUN_MET: Play = Play {
    meet: true,
    ..OVERRUN
};

struct MetModel {
    inner: Arc<dyn ModelAccess>,
    inside: AtomicUsize,
    most: AtomicUsize,
}

impl ModelAccess for MetModel {
    fn submit(&self, correlation: CorrelationId, request: &[u8]) -> Result<Submitted, PortError> {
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
        let inside = self.inside.fetch_add(1, Ordering::SeqCst) + 1;
        self.most.fetch_max(inside, Ordering::SeqCst);
        let started = Instant::now();
        while self.inside.load(Ordering::SeqCst) < 2 && started.elapsed() < MEET {
            std::thread::sleep(Duration::from_micros(100));
        }
        self.most
            .fetch_max(self.inside.load(Ordering::SeqCst), Ordering::SeqCst);
        let answer = self.inner.call(correlation, request);
        self.inside.fetch_sub(1, Ordering::SeqCst);
        answer
    }
}

struct SlowModel {
    inner: Arc<dyn ModelAccess>,
    gate: Gate,
}

impl ModelAccess for SlowModel {
    fn submit(&self, correlation: CorrelationId, request: &[u8]) -> Result<Submitted, PortError> {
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
        self.gate.pass();
        self.inner.call(correlation, request)
    }
}

struct Stage {
    site: Site,
    scope: ScopeId,
    heard: Heard,
    subject: Subject,
    met: Arc<MetModel>,
}

fn stage(play: &Play, disk: bool) -> Stage {
    let memory = InMemoryPorts::new(7);
    let shelf = Shelf::of(disk, &memory, Path::new(env!("CARGO_TARGET_TMPDIR")));
    let at = Timestamp::from_millis(START);
    shelf.set(START);
    let scope = ScopeId::mint(at, 1).expect("a time inside the id range");
    let compartment = CompartmentId::of(scope);
    let authority = Authority::empty().with_read(compartment);
    let budget = Budget::capped_at(Cost::from_billionths(play.cap));
    let source = SourceId::new("feed").expect("a valid source");
    let cursor = SourceCursor::new(source.clone(), 10_000, scope, compartment, at);
    for record in [
        Record::Scope(Scope::new(scope, authority, budget, compartment, at)),
        Record::SourceCursor(cursor),
    ] {
        let put = Transaction::new().put(record, Expect::Absent);
        assert_eq!(shelf.store().commit(put), Ok(()));
    }
    for place in 0..play.arrivals {
        let key = DeliveryKey::new(&format!("k-{place}")).expect("a valid key");
        let kind = EventKind::new("feed.a").expect("a valid label");
        let arrival = Arrival::new(key, kind, Vec::new(), rows::payload(place));
        let _ = memory.intake().push(&source, arrival);
    }
    let subject = rig::sound();
    subject.provider.rule(rule(play.events, play.later));
    subject.provider.warm(TEXT);
    subject
        .provider
        .takes(Duration::from_millis(count("PAIR_REPLY_MS", 0)));
    let runner = Arc::new(InMemoryRunner::default());
    let heard = Heard::default();
    let (store, notes) = (shelf.store(), Arc::clone(&heard));
    let (arrivals, asks) = (play.arrivals, play.asks);
    runner.on_submit(Box::new(move |task| {
        Box::new(Asker {
            place: rows::place_of(&*store, task, arrivals).unwrap_or(usize::MAX),
            asks,
            asked: 0,
            done: false,
            heard: Arc::clone(&notes),
        })
    }));
    let mut model = Arc::clone(&subject.model);
    if play.slow {
        let seen = Arc::clone(&heard);
        let taken_over = move || {
            let heard = seen.lock().unwrap_or_else(PoisonError::into_inner);
            let starts =
                |lines: &Vec<String>| lines.iter().filter(|line| *line == "a peer starts").count();
            heard.values().any(|lines| starts(lines) > 1)
        };
        let gate = Gate {
            shelf: shelf.clone(),
            fired: AtomicBool::new(false),
            jump_ms: 35_000,
            until: Box::new(taken_over),
            bound: Duration::from_millis(500),
        };
        model = Arc::new(SlowModel { inner: model, gate });
    }
    let met = Arc::new(MetModel {
        inner: Arc::clone(&model),
        inside: AtomicUsize::new(0),
        most: AtomicUsize::new(0),
    });
    if play.meet {
        model = met.clone();
    }
    let policy = ModelPolicy::new(
        rig::model(play.model),
        rig::rules(),
        TEXT.to_vec(),
        play.max_output,
    );
    let site = Site {
        memory,
        shelf,
        runner,
        sources: vec![source],
        limits: limits(300, 600_000),
        model: Some((policy, Cost::from_billionths(0))),
        wire: Arc::new(move |ports| ports.model_access = Arc::clone(&model)),
    };
    Stage {
        site,
        scope,
        heard,
        subject,
        met,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Rows {
    tasks: BTreeMap<String, usize>,
    heard: BTreeMap<usize, Vec<String>>,
    spent: Spent,
    billed: u64,
    requests: usize,
    notes: Vec<String>,
    entries: BTreeMap<String, usize>,
    runner: BTreeMap<String, usize>,
    in_flight: usize,
    kept: Kept,
}

fn played(play: &Play, crew: Crew) -> (Rows, Trace) {
    let stage = stage(play, crew.disk);
    let started = Instant::now();
    let trace = drive(&stage.site, crew, &mut |_| {});
    let kept = rows::kept(&stage.site.shelf, &trace, started);
    let mut ports = stage.site.memory.ports();
    ports.record_store = stage.site.shelf.store();
    let store = &*ports.record_store;
    let tasks = rows::counted(store, RecordKind::Task, |record| match record {
        Record::Task(task) => Some(format!("{:?}", task.state)),
        _ => None,
    });
    let entries = rows::counted(store, RecordKind::TraceEntry, |record| match record {
        Record::TraceEntry(entry) => Some(format!("{:?}", entry.kind)),
        _ => None,
    });
    let heard = stage.heard.lock().unwrap_or_else(PoisonError::into_inner);
    if std::env::var_os("PAIR_REQUESTS").is_some() {
        let provider = &stage.subject.provider;
        for (sent, bill) in provider.requests().iter().zip(provider.billed()) {
            let text = String::from_utf8_lossy(&sent.data).replace('\n', " ");
            let shown: String = text.chars().filter(|c| !c.is_control()).collect();
            println!("{crew:?}\tbill {bill}\tmarks {:?}\t{shown}", sent.marks);
        }
    }
    let rows = Rows {
        tasks,
        heard: heard.clone(),
        spent: rows::spent(store, stage.scope),
        billed: stage.subject.provider.billed().iter().sum(),
        requests: stage.subject.provider.requests().len(),
        notes: rows::note_texts(&ports),
        entries,
        runner: rows::runner_rows(&stage.site.runner, &trace.ledger),
        in_flight: stage.met.most.load(Ordering::SeqCst),
        kept,
    };
    (rows, trace)
}

fn show(name: &str, rows: &Rows, trace: &Trace) {
    println!(
        "{name}\ttasks {:?}\t{:?}\tbilled {} for {} requests\tnotes {:?}",
        rows.tasks, rows.spent, rows.billed, rows.requests, rows.notes
    );
    println!("{name}\tentries {:?}", rows.entries);
    println!(
        "{name}\trunner {:?}\tpasses {}\tclock steps {}\tupsets {}\tcalls in flight {}\t{:?}",
        rows.runner, trace.passes, trace.steps, trace.upsets, rows.in_flight, rows.kept
    );
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Compared {
    All,
    ButBills,
    Sums,
}

fn differences(base: &Rows, other: &Rows, compared: Compared) -> Vec<String> {
    let mut fields = Vec::new();
    if base.tasks != other.tasks {
        fields.push(format!("tasks {:?}", other.tasks));
    }
    if base.notes.len() != other.notes.len() {
        fields.push(format!("notes {:?}", other.notes));
    }
    if (base.spent.holds, base.spent.held) != (other.spent.holds, other.spent.held) {
        fields.push(format!("holds left: {:?}", other.spent));
    }
    if !other.kept.faults.is_empty() || base.kept.unavailable != other.kept.unavailable {
        fields.push(format!("the store: {:?}", other.kept));
    }
    let peers = |rows: &Rows| rows.runner.get("peers started").copied();
    if compared == Compared::Sums {
        if peers(base) != peers(other) {
            fields.push(format!("peers started {:?}", peers(other)));
        }
        return fields;
    }
    if base.heard != other.heard {
        let places = base.heard.keys().chain(other.heard.keys());
        let mut places: Vec<usize> = places
            .filter(|place| base.heard.get(place) != other.heard.get(place))
            .copied()
            .collect();
        places.sort_unstable();
        places.dedup();
        fields.push(format!("heard at places {places:?}"));
    }
    if base.requests != other.requests {
        fields.push(format!("requests {}", other.requests));
    }
    if base.entries != other.entries {
        fields.push(format!("entries {:?}", other.entries));
    }
    if base.runner != other.runner {
        fields.push(format!("runner {:?}", other.runner));
    }
    if compared == Compared::All && base.billed != other.billed {
        fields.push(format!("billed {}", other.billed));
    }
    if compared == Compared::All && base.spent != other.spent {
        fields.push(format!("{:?}", other.spent));
    }
    fields
}

fn count(name: &str, default: u64) -> u64 {
    let set = std::env::var(name).ok().and_then(|text| text.parse().ok());
    set.unwrap_or(default)
}

const PLAYS: [(&str, Play); 4] = [
    ("plain", PLAIN),
    ("overrun", OVERRUN),
    ("capped", CAPPED),
    ("dear", DEAR),
];

fn compare(name: &str, play: &Play, base: Crew, others: &[(String, Crew)]) -> usize {
    let others = &crews(base, others.to_vec());
    let (one, trace) = played(play, base);
    show(&format!("{name} one worker"), &one, &trace);
    for (place, lines) in &one.heard {
        println!("{name} one worker\tplace {place}\t{}", lines.join(", "));
    }
    let mut differing = 0;
    for (label, crew) in others {
        let (two, trace) = played(play, *crew);
        let differ = differences(&one, &two, play.compared);
        assert_eq!(
            two.tasks, one.tasks,
            "{name} {label}: the tasks' end states"
        );
        let held = (two.spent.holds, two.spent.held);
        assert_eq!(held, (0, 0), "{name} {label}: holds left in the spend row");
        let shared = two.runner.get("runs with calls of two workers");
        assert_eq!(
            shared,
            Some(&0),
            "{name} {label}: runs that two workers called"
        );
        if differ.is_empty() {
            println!(
                "{name} {label}\tthe rows of one worker\tpasses {}\tclock steps {}\t{:?}\tbilled {} for {} requests\tcalls in flight {}\tnotes {:?}\t{:?}",
                trace.passes,
                trace.steps,
                two.spent,
                two.billed,
                two.requests,
                two.in_flight,
                two.notes,
                two.kept
            );
            continue;
        }
        differing += 1;
        show(&format!("{name} {label}"), &two, &trace);
        println!("{name} {label}\tDIFFERS: {}", differ.join(" ; "));
        for (place, lines) in &two.heard {
            if one.heard.get(place) != Some(lines) {
                println!("{name} {label}\tplace {place}\t{}", lines.join(", "));
            }
        }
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

#[test]
fn two_workers_in_seeded_orders() {
    let seeds = count("PAIR_SEEDS", 8);
    for (name, play) in PLAYS {
        let crews: Vec<(String, Crew)> = (1..=seeds)
            .map(|seed| {
                (
                    format!("two workers, seed {seed}"),
                    Crew::new(2, Order::Seeded(seed)),
                )
            })
            .collect();
        let differing = compare(name, &play, Crew::new(1, Order::Seeded(0)), &crews);
        assert_eq!(
            differing, 0,
            "{name}: crews that leave other rows than one worker"
        );
    }
}

#[test]
fn two_workers_on_two_threads() {
    let runs = count("PAIR_THREAD_RUNS", 4);
    for (name, play) in PLAYS {
        let crews: Vec<(String, Crew)> = (1..=runs)
            .map(|run| {
                (
                    format!("two threads, run {run}"),
                    Crew::new(2, Order::Threads),
                )
            })
            .collect();
        let differing = compare(name, &play, Crew::new(1, Order::Threads), &crews);
        assert_eq!(
            differing, 0,
            "{name}: crews that leave other rows than one worker"
        );
    }
}

#[test]
fn a_worker_that_makes_no_pass_for_longer_than_a_lease() {
    let seeds = count("PAIR_SEEDS", 8);
    for after in [1, 2, 3] {
        let stall = Upset::Stall {
            worker: 0,
            after,
            for_ms: 35_000,
        };
        let name = format!("alike, a stall behind {after} relayed requests");
        let mut crews: Vec<(String, Crew)> = (1..=seeds)
            .map(|seed| {
                let crew = Crew::new(2, Order::Seeded(seed)).with(stall);
                (format!("two workers, seed {seed}"), crew)
            })
            .collect();
        for run in 1..=count("PAIR_THREAD_RUNS", 4) {
            let crew = Crew::new(2, Order::Threads).with(stall);
            crews.push((format!("two threads, run {run}"), crew));
        }
        compare(
            &name,
            &ALIKE,
            Crew::new(1, Order::Seeded(0)).with(stall),
            &crews,
        );
    }
}

#[test]
fn a_worker_value_replaced_in_the_middle_of_its_run() {
    let seeds = count("PAIR_SEEDS", 8);
    for stop in [true, false] {
        let replace = Upset::Replace {
            worker: 0,
            after: 1,
            stop,
        };
        let name = format!("alike, a new worker value, the old one dropped: {stop}");
        let crews: Vec<(String, Crew)> = (1..=seeds)
            .map(|seed| {
                let crew = Crew::new(2, Order::Seeded(seed)).with(replace);
                (format!("two workers, seed {seed}"), crew)
            })
            .collect();
        compare(
            &name,
            &ALIKE,
            Crew::new(1, Order::Seeded(0)).with(replace),
            &crews,
        );
    }
}

#[test]
fn a_model_call_that_outlasts_its_lease() {
    let runs = count("PAIR_THREAD_RUNS", 4);
    let crews: Vec<(String, Crew)> = (1..=runs)
        .map(|run| {
            (
                format!("two threads, run {run}"),
                Crew::new(2, Order::Threads),
            )
        })
        .collect();
    compare("a slow call", &SLOW, Crew::new(1, Order::Threads), &crews);
}

#[test]
fn two_workers_with_two_turns_in_flight() {
    let runs = count("PAIR_THREAD_RUNS", 4);
    let plays = [
        ("overrun, met", OVERRUN_MET),
        ("capped, met", CAPPED_MET),
        ("dear, met", DEAR_MET),
    ];
    for (name, play) in plays {
        let crews: Vec<(String, Crew)> = (1..=runs)
            .map(|run| {
                (
                    format!("two threads, run {run}"),
                    Crew::new(2, Order::Threads),
                )
            })
            .collect();
        let differing = compare(name, &play, Crew::new(1, Order::Threads), &crews);
        assert_eq!(
            differing, 0,
            "{name}: crews that leave other rows than one worker"
        );
    }
}

const MANY: Play = Play {
    arrivals: 48,
    ..ALIKE
};
const MANY_MET: Play = Play { meet: true, ..MANY };

#[test]
fn many_workers_in_one_scope() {
    let runs = count("PAIR_THREAD_RUNS", 4);
    let workers = count("PAIR_WORKERS", 8) as usize;
    let reply = count("PAIR_REPLY_MS", 0);
    let store = if on_disk() { "SQLite" } else { "memory" };
    let each = std::env::var_os("PAIR_EACH").is_some();
    let wanted = std::env::var("PAIR_PLAY").ok();
    for (name, play) in [("many", MANY), ("many, met", MANY_MET)] {
        if wanted
            .as_deref()
            .is_some_and(|wanted| wanted != "both" && wanted != name)
        {
            continue;
        }
        let label = format!("{name}\t{store}, {workers} workers, a reply takes {reply} ms");
        let (mut busy, mut left, mut held, mut short) = (0, 0, 0, 0);
        let (mut undone, mut faults, mut unavailable, mut log) = (0, 0, 0, 0);
        let (mut opens, mut open_ms) = (0, 0);
        let (mut commits, mut conflicts, mut spend_conflicts) = (0, 0, 0);
        let (mut streaks, mut spend_streaks) = ([0_u64; 8], [0_u64; 8]);
        let mut walls = Vec::new();
        let mut sums: BTreeMap<(u64, u64, usize), usize> = BTreeMap::new();
        for run in 1..=runs {
            let mut crew = Crew::new(workers, Order::Threads).on(on_disk());
            crew.rest = 10;
            crew.late = std::env::var_os("PAIR_OPEN_LATE").is_some();
            let (rows, trace) = played(&play, crew);
            let done = rows.tasks.get("Done").copied().unwrap_or(0);
            let refused = |line: &&String| line.as_str() == "Refused(Busy)";
            let refusals = rows.heard.values().flatten().filter(refused).count();
            busy += refusals;
            undone += play.arrivals - done.min(play.arrivals);
            faults += rows.kept.faults.len();
            unavailable += rows.kept.unavailable;
            log = log.max(rows.kept.log_len);
            opens += rows.kept.busy_opens;
            open_ms = open_ms.max(rows.kept.open_ms);
            walls.push(rows.kept.wall_ms);
            commits += rows.kept.commits;
            conflicts += rows.kept.conflicts;
            spend_conflicts += rows.kept.spend_conflicts;
            for (sum, more) in streaks.iter_mut().zip(&rows.kept.streaks) {
                *sum += more;
            }
            for (sum, more) in spend_streaks.iter_mut().zip(&rows.kept.spend_streaks) {
                *sum += more;
            }
            let sum = (rows.spent.settled, rows.billed, rows.requests);
            *sums.entry(sum).or_default() += 1;
            let odd = done != play.arrivals
                || rows.spent.holds > 0
                || !rows.kept.faults.is_empty()
                || rows.kept.unavailable > 0;
            if rows.spent.holds > 0 {
                left += 1;
                held += rows.spent.held;
                short += rows.billed.saturating_sub(rows.spent.settled);
            }
            if odd || each {
                println!(
                    "{label}, run {run}\ttasks {:?}\t{:?}\tbilled {} for {} requests\tBusy {refusals}\tnotes {:?}\tpasses {}\t{:?}",
                    rows.tasks,
                    rows.spent,
                    rows.billed,
                    rows.requests,
                    rows.notes.len(),
                    trace.passes,
                    rows.kept
                );
            }
        }
        walls.sort_unstable();
        let middle = walls.get(walls.len() / 2).copied().unwrap_or(0);
        println!(
            "{label}: {runs} runs: {undone} tasks not done; {busy} model calls refused as Busy; {left} runs with \
             a hold left, {held} held in all, the made provider's bills {short} above the settled sums of those \
             runs; {faults} handles with a fault; {unavailable} passes that name Unavailable or Unsettled; \
             {opens} opens refused as busy, the longest wait for a handle {open_ms} ms; the \
             log's greatest length {log} bytes; a run's wall time {:?} to {:?} ms, middle {middle}",
            walls.first().copied().unwrap_or(0),
            walls.last().copied().unwrap_or(0)
        );
        for ((settled, billed, requests), times) in &sums {
            println!(
                "{label}: settled {settled}, billed {billed}, {requests} requests: {times} runs"
            );
        }
        println!(
            "{label}: {commits} commits through the workers' handles, {conflicts} answered Conflict, \
             {spend_conflicts} of them on the spend row; runs of 1 to 8 or more conflicts in a row on one \
             handle: {streaks:?}; on the spend row: {spend_streaks:?}"
        );
    }
}
