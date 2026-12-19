use std::collections::BTreeMap;
use std::ffi::OsString;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use job_wire::backend::Backend;
use job_wire::rig::{self as jobs, Controls, Figures};
use model_wire::rig as models;
use model_wire::wire::{Outcome, Provider, Rule, WireRequest};
use tod::serve::Stops;
use tod::serve::args;
use tod::serve::health::HealthFile;
use tod::serve::run::{self, Board, Faults, GateCounts, Stepper, Wait, Woke};
use tod::serve::stop::Stop;
use tod_core::ports::compute::Compute;
use tod_core::ports::intake::Arrival;
use tod_core::ports::model_access::ModelAccess;
use tod_core::ports::record_store::{Record, RecordKind, RecordStore};
use tod_core::ports::runner::{InMemoryRunner, RunEvent, Runner};
use tod_core::ports::sandbox::Sandbox;
use tod_core::records::{CorrelationId, Cost, DeliveryKey, DestinationId, EventKind, Key};
use tod_core::verbs::ModelPolicy;
use tod_kernel::{PassKind, Worker};

pub mod play;
pub mod site;

use play::{Heard, OUTPUT, Parts, Script, TEXT};
use site::{Site, Stores};

pub const REST: usize = 12;
pub const PASSES: usize = 4_000;

pub struct Made {
    pub provider: Provider,
    pub controls: Arc<dyn Controls>,
    pub backend: Option<Arc<Backend>>,
    pub runner: Arc<InMemoryRunner>,
    pub heard: Heard,
    pub end_instances: bool,
    pub bare_result: bool,
    pub pause_behind: Option<(&'static str, usize)>,
    pub stop_behind: Option<&'static str>,
    pub rest: usize,
    parts: Parts,
    model: Arc<dyn ModelAccess>,
    compute: Arc<dyn Compute>,
    sandbox: Arc<dyn Sandbox>,
}

fn rule() -> Rule {
    Arc::new(|_: &WireRequest| Some(Outcome::Fixed(16)))
}

fn runner(parts: Parts, sink: &DestinationId, heard: &Heard) -> Arc<InMemoryRunner> {
    let runner = Arc::new(InMemoryRunner::default());
    let (sink, said) = (sink.clone(), Arc::clone(heard));
    runner.on_submit(Box::new(move |_| {
        Box::new(Script::new(parts, sink.clone(), Arc::clone(&said)))
    }));
    runner
}

impl Made {
    pub fn again(&mut self, site: &mut Site) {
        site.ports.model_access = Arc::clone(&self.model);
        site.ports.compute = Arc::clone(&self.compute);
        site.ports.sandbox = Arc::clone(&self.sandbox);
        self.runner = runner(self.parts, &site.sink, &self.heard);
        self.stop_behind = None;
    }
}

pub fn wire(site: &mut Site, parts: Parts, adapters: bool) -> Made {
    let (model, pair) = (models::sound(), jobs::sound());
    model.provider.rule(rule());
    model.provider.warm(TEXT);
    pair.controls.set_clock(site::START);
    if adapters {
        site.ports.model_access = Arc::clone(&model.model);
        site.ports.compute = Arc::clone(&pair.compute);
        site.ports.sandbox = Arc::clone(&pair.sandbox);
    }
    let heard = Heard::default();
    Made {
        provider: model.provider,
        controls: pair.controls,
        backend: pair.backend,
        runner: runner(parts, &site.sink, &heard),
        heard,
        end_instances: false,
        bare_result: false,
        pause_behind: None,
        stop_behind: None,
        rest: REST,
        parts,
        model: model.model,
        compute: pair.compute,
        sandbox: pair.sandbox,
    }
}

#[must_use]
pub fn arrival(place: usize) -> Arrival {
    let key = DeliveryKey::new(&format!("k-{place}")).expect("a valid key");
    let kind = EventKind::new("feed.a").expect("a valid label");
    Arrival::new(key, kind, Vec::new(), format!("event {place}").into_bytes())
}

pub struct Ticker {
    site: Arc<Site>,
    controls: Arc<dyn Controls>,
    finished: Vec<CorrelationId>,
    now: u64,
    end_instances: bool,
    bare_result: bool,
}

impl Ticker {
    #[must_use]
    pub fn new(site: Arc<Site>, made: &Made) -> Self {
        Self {
            site,
            controls: Arc::clone(&made.controls),
            finished: Vec::new(),
            now: site::START,
            end_instances: made.end_instances,
            bare_result: made.bare_result,
        }
    }

    pub fn tick(&mut self) {
        self.now = self.site.now().max(self.now) + 1_000;
        self.site.set_clock(self.now);
        self.controls.set_clock(self.now);
        let output: Vec<u8> = (0..OUTPUT).map(|n| b"<ok>\xff\n"[n % 6]).collect();
        for (job, instance) in self.controls.submitted() {
            if self.finished.contains(&job) {
                continue;
            }
            self.controls.append(job, &output);
            if self.bare_result && !self.finished.is_empty() {
                continue;
            }
            if let Some(arrival) = self.controls.finish(job, b"done") {
                self.site.push(if self.bare_result {
                    let key = DeliveryKey::new(&job.to_string()).expect("a valid key");
                    let kind = EventKind::new("feed.result").expect("a valid label");
                    Arrival::new(key, kind, Vec::new(), arrival.payload().to_vec())
                } else {
                    arrival
                });
                self.finished.push(job);
            }
            if self.end_instances {
                self.controls.end(instance);
            }
        }
    }
}

pub fn name(did: &PassKind) -> Option<String> {
    Some(match did {
        PassKind::Idle | PassKind::Quiet => return None,
        PassKind::Relayed(turn) => match &turn.refused {
            None => format!("{:?}", turn.request),
            Some(error) => format!("{:?}!{error:?}", turn.request),
        },
        other => format!("{other:?}"),
    })
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Drive {
    pub passes: Vec<String>,
    pub idle: usize,
    pub faults: bool,
    pub status: Option<u8>,
    pub wall_ms: u64,
}

pub fn own_loop(site: &Arc<Site>, made: &Made, policy: Option<ModelPolicy>) -> Drive {
    let runner: Arc<dyn Runner> = made.runner.clone();
    let sources = vec![site.source.clone()];
    let worker = Worker::new(site.ports.clone(), runner, sources, run::LIMITS);
    let worker = worker.expect("a worker");
    let mut worker = match policy {
        Some(policy) => worker.with_model(policy, Cost::from_billionths(0)),
        None => worker,
    };
    let mut ticker = Ticker::new(Arc::clone(site), made);
    let mut drive = Drive::default();
    let (mut rest, mut met, started) = (0, 0, Instant::now());
    for _ in 0..PASSES {
        match name(&worker.pass().did) {
            Some(name) => {
                rest = 0;
                let at = made.pause_behind.filter(|(pass, _)| *pass == name);
                let stop = made.stop_behind.is_some_and(|pass| pass == name);
                drive.passes.push(name);
                if stop {
                    break;
                }
                met += usize::from(at.is_some());
                if at.is_some_and(|(_, nth)| nth == met) {
                    let paused = tod::operator::pause(&site.ports).is_ok();
                    drive.passes.push(format!("(a pause lands: {paused})"));
                }
            }
            None => {
                rest += 1;
                drive.idle += 1;
                ticker.tick();
            }
        }
        drive.faults |= site.faults();
        if rest >= made.rest || drive.faults {
            break;
        }
    }
    drive.wall_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    drive
}

pub fn service_loop(site: &Arc<Site>, made: &Made) -> Drive {
    let Stores::Disk(disk) = &site.stores else {
        panic!("the service's loop takes the stores of a root");
    };
    let words = "--mode shadow --port 0 --destination private --region made";
    let words = words.split(' ').map(OsString::from);
    let parsed = args::parse(words).expect("a line of serve");
    let passes: Arc<Mutex<Vec<String>>> = Arc::default();
    let seen = Arc::clone(&passes);
    let (ports, pause) = (site.ports.clone(), made.pause_behind);
    let stops: Stops = Arc::new(move |stop| {
        if let Stop::Stepped(run::Stepped::Passed(pass)) = stop
            && let Some(name) = name(&pass.did)
        {
            let mut seen = seen.lock().unwrap_or_else(PoisonError::into_inner);
            let at = pause.filter(|(pass, _)| *pass == name);
            seen.push(name);
            let met = seen
                .iter()
                .filter(|line| at.is_some_and(|(pass, _)| *line == pass));
            if at.is_some_and(|(_, nth)| nth == met.count()) {
                let paused = tod::operator::pause(&ports).is_ok();
                seen.push(format!("(a pause lands: {paused})"));
            }
        }
    });
    let clock = Arc::clone(&site.ports.clock);
    let region = parsed.region().clone();
    let mut health = HealthFile::new(&disk.layout, region, clock, stops.clone());
    let runner: Arc<dyn Runner> = made.runner.clone();
    let stepper = Stepper::new(site.ports.clone(), runner).expect("a stepper");
    let mut ticker = Ticker::new(Arc::clone(site), made);
    let counted = Arc::clone(&passes);
    let mut rest = (0_usize, 0_usize);
    let wait: Wait = Box::new(move |_| {
        ticker.tick();
        let named = counted.lock().unwrap_or_else(PoisonError::into_inner).len();
        rest = if named == rest.1 {
            (rest.0 + 1, named)
        } else {
            (1, named)
        };
        if rest.0 >= REST {
            Woke::Done
        } else {
            Woke::Again
        }
    });
    let started = Instant::now();
    let faults = Faults::of(&disk.opened, &disk.opened.spool);
    let spool = Arc::clone(&disk.opened.spool);
    let board = Board::new(&stepper, &health, spool, Box::new(GateCounts::default));
    let status = run::run(stepper, &faults, wait, &stops, &mut health, &board);
    let passes = passes
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    Drive {
        passes,
        idle: 0,
        faults: site.faults(),
        status: Some(status),
        wall_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rows {
    pub tasks: BTreeMap<String, usize>,
    pub waits: BTreeMap<String, usize>,
    pub events: BTreeMap<String, usize>,
    pub operations: BTreeMap<String, usize>,
    pub trace: BTreeMap<String, usize>,
    pub notes: usize,
    pub spend: String,
    pub billed: u64,
    pub requests: usize,
    pub backend: Figures,
    pub heard: Vec<String>,
    pub writes: Vec<String>,
    pub runner: BTreeMap<String, usize>,
}

pub fn counted(
    store: &dyn RecordStore,
    kind: RecordKind,
    name: impl Fn(&Record) -> Option<String>,
) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    let rows = store.scan(kind).expect("the store scans a kind");
    for name in rows.into_iter().filter_map(|row| name(&row.into_record())) {
        *counts.entry(name).or_default() += 1;
    }
    counts
}

pub fn named(record: &Record) -> Option<String> {
    Some(match record {
        Record::Task(task) => format!("{:?}", task.state),
        Record::Wait(wait) => format!("{:?}", wait.state),
        Record::Event(event) => format!("{:?} {}", event.status, event.kind.as_str()),
        Record::Operation(operation) => {
            let receipt = if operation.receipt.is_some() {
                "a receipt"
            } else {
                "no receipt"
            };
            format!("{:?} with {receipt}", operation.state)
        }
        Record::TraceEntry(entry) => format!("{:?}", entry.kind),
        _ => return None,
    })
}

#[must_use]
pub fn rows(site: &Site, made: &Made) -> Rows {
    let store = &*site.ports.record_store;
    let of = |kind| counted(store, kind, named);
    let spend = store.get(&Key::Spend(site.scope)).expect("a read");
    let spend = match spend.map(tod_core::ports::record_store::Versioned::into_record) {
        Some(Record::Spend(spend)) => {
            let held: u64 = spend
                .holds
                .iter()
                .map(|hold| hold.amount.billionths())
                .sum();
            let settled = spend.settled.billionths();
            format!("settled {settled}, {} holds of {held}", spend.holds.len())
        }
        _ => "no spend row".to_owned(),
    };
    let mut runner = BTreeMap::new();
    for run in made.runner.runs() {
        for event in made.runner.log(run) {
            let name = match event {
                RunEvent::Asked(_) => "requests handed over".to_owned(),
                RunEvent::Answered(..) => "answers accepted".to_owned(),
                RunEvent::Stopped => "stop calls logged".to_owned(),
                RunEvent::Ended(cause) => format!("ended {cause:?}"),
            };
            *runner.entry(name).or_default() += 1;
        }
    }
    let heard = made.heard.lock().unwrap_or_else(PoisonError::into_inner);
    Rows {
        tasks: of(RecordKind::Task),
        waits: of(RecordKind::Wait),
        events: of(RecordKind::Event),
        operations: of(RecordKind::Operation),
        trace: of(RecordKind::TraceEntry),
        notes: store.scan(RecordKind::Note).map_or(0, |rows| rows.len()),
        spend,
        billed: made.provider.billed().iter().sum(),
        requests: made.provider.requests().len(),
        backend: made.controls.figures(),
        heard: heard.clone(),
        writes: site.writes(),
        runner,
    }
}
