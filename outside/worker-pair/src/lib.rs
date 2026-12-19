use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use tod_core::ports::record_store::PageLimit;
use tod_core::ports::runner::{InMemoryRunner, Runner};
use tod_core::ports::wiring::{InMemoryPorts, Ports};
use tod_core::records::{Cost, SourceId};
use tod_core::verbs::ModelPolicy;
use tod_kernel::{PassKind, RunLimits, Worker};

pub mod rows;
pub mod shelf;
pub mod tally;
pub mod watch;

use shelf::Shelf;
use watch::{Ledger, Watch};

pub const START: u64 = 1_800_000_000_000;

pub type Wire = Arc<dyn Fn(&mut Ports) + Send + Sync>;

pub struct Site {
    pub memory: InMemoryPorts,
    pub shelf: Shelf,
    pub runner: Arc<InMemoryRunner>,
    pub sources: Vec<SourceId>,
    pub limits: RunLimits,
    pub model: Option<(ModelPolicy, Cost)>,
    pub wire: Wire,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    Seeded(u64),
    Threads,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Upset {
    None,
    Stall {
        worker: usize,
        after: usize,
        for_ms: u64,
    },
    Replace {
        worker: usize,
        after: usize,
        stop: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Crew {
    pub workers: usize,
    pub order: Order,
    pub upset: Upset,
    pub rest: usize,
    pub coarse: u64,
    pub passes: usize,
    pub disk: bool,
    pub late: bool,
}

impl Crew {
    #[must_use]
    pub const fn new(workers: usize, order: Order) -> Self {
        Self {
            workers,
            order,
            upset: Upset::None,
            rest: 100,
            coarse: 120_000,
            passes: 200_000,
            disk: false,
            late: false,
        }
    }

    #[must_use]
    pub const fn with(mut self, upset: Upset) -> Self {
        self.upset = upset;
        self
    }

    #[must_use]
    pub const fn on(mut self, disk: bool) -> Self {
        self.disk = disk;
        self
    }
}

#[must_use]
pub fn on_disk() -> bool {
    std::env::var("PAIR_STORE").is_ok_and(|name| name == "sqlite")
}

#[must_use]
pub fn crews(one: Crew, others: Vec<(String, Crew)>) -> Vec<(String, Crew)> {
    if !on_disk() {
        return others;
    }
    let mut all = vec![("SQLite, one worker".to_owned(), one.on(true))];
    let moved = others.into_iter();
    all.extend(moved.map(|(label, crew)| (format!("SQLite, {label}"), crew.on(true))));
    all
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Trace {
    pub runs: Vec<Vec<String>>,
    pub passes: usize,
    pub steps: usize,
    pub now: u64,
    pub ledger: Ledger,
    pub upsets: usize,
    pub unavailable: usize,
    pub by_worker: Vec<usize>,
}

#[must_use]
pub fn limits(turns: u32, deadline_ms: u64) -> RunLimits {
    let page = PageLimit::new(8).expect("a page of 8 rows");
    RunLimits::new(turns, deadline_ms, page)
}

fn name(did: &PassKind) -> String {
    match did {
        PassKind::Relayed(turn) => match &turn.refused {
            None => format!("{:?}", turn.request),
            Some(error) => format!("{:?}!{error:?}", turn.request),
        },
        other => format!("{other:?}"),
    }
}

type Shared = Arc<Mutex<Ledger>>;

fn hire(site: &Site, index: usize, fresh: bool, ledger: &Shared) -> Worker {
    let mut ports = if index == 0 && !fresh {
        site.memory.ports()
    } else {
        site.memory.worker().ports()
    };
    site.shelf.hand(&mut ports);
    (site.wire)(&mut ports);
    let runner: Arc<dyn Runner> = Arc::new(Watch {
        worker: index,
        inner: Arc::clone(&site.runner),
        ledger: Arc::clone(ledger),
    });
    let worker = Worker::new(ports, runner, site.sources.clone(), site.limits);
    let worker = worker.expect("a worker");
    match &site.model {
        Some((policy, budget)) => worker.with_model(policy.clone(), *budget),
        None => worker,
    }
}

struct Hand {
    worker: Option<Worker>,
    relayed: usize,
    streak: usize,
    stuck: bool,
    idle: bool,
    asleep_until: Option<u64>,
    upset: bool,
    unavailable: usize,
    passes: usize,
    runs: Vec<String>,
    current: Vec<String>,
}

impl Hand {
    fn new(worker: Worker) -> Self {
        Self {
            worker: Some(worker),
            relayed: 0,
            streak: 0,
            stuck: false,
            idle: false,
            asleep_until: None,
            upset: false,
            unavailable: 0,
            passes: 0,
            runs: Vec::new(),
            current: Vec::new(),
        }
    }

    fn awake(&self, now: u64) -> bool {
        self.asleep_until.is_none_or(|until| now >= until)
    }

    fn step(&mut self, site: &Site, crew: Crew, index: usize, now: u64, ledger: &Shared) {
        let Some(worker) = self.worker.as_mut() else {
            return;
        };
        let did = worker.pass().did;
        self.passes += 1;
        self.idle = did == PassKind::Idle;
        self.stuck = matches!(did, PassKind::Idle | PassKind::Quiet);
        if !self.idle {
            self.streak = 0;
            let name = name(&did);
            if name.contains("Unavailable") || name.contains("Unsettled") {
                self.unavailable += 1;
            }
            self.current.push(name);
        }
        if matches!(did, PassKind::Relayed(_)) {
            self.relayed += 1;
        }
        if matches!(did, PassKind::Ended(_)) {
            self.runs.push(self.current.join(" "));
            self.current.clear();
        }
        if self.upset {
            return;
        }
        match crew.upset {
            Upset::Stall {
                worker,
                after,
                for_ms,
            } if worker == index && self.relayed >= after => {
                self.asleep_until = Some(now + for_ms);
                self.current.push(format!("(no pass for {for_ms} ms)"));
            }
            Upset::Replace {
                worker,
                after,
                stop,
            } if worker == index && self.relayed >= after => {
                let old = self.worker.replace(hire(site, index, true, ledger));
                if !stop {
                    std::mem::forget(old);
                }
                self.current.push("(a new worker value)".to_owned());
                self.runs.push(self.current.join(" "));
                self.current.clear();
            }
            _ => return,
        }
        self.upset = true;
    }

    fn lines(mut self) -> Vec<String> {
        if !self.current.is_empty() {
            self.runs.push(self.current.join(" "));
        }
        drop(self.worker.take());
        self.runs
    }
}

struct Draws(u64);

impl Draws {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mixed = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^ (mixed >> 31)
    }
}

fn store_now(site: &Site) -> u64 {
    site.shelf.now().max(START)
}

pub struct Gate {
    pub shelf: Shelf,
    pub fired: AtomicBool,
    pub jump_ms: u64,
    pub until: Box<dyn Fn() -> bool + Send + Sync>,
    pub bound: Duration,
}

impl Gate {
    pub fn pass(&self) {
        if self.fired.swap(true, Ordering::SeqCst) {
            return;
        }
        self.shelf.advance(self.jump_ms);
        let started = Instant::now();
        while !(self.until)() && started.elapsed() < self.bound {
            std::thread::sleep(Duration::from_micros(200));
        }
    }
}

pub type Tick<'a> = dyn FnMut(u64) + Send + 'a;

pub fn drive(site: &Site, crew: Crew, tick: &mut Tick<'_>) -> Trace {
    match crew.order {
        Order::Seeded(seed) => seeded(site, crew, seed, tick),
        Order::Threads => threaded(site, crew, tick),
    }
}

fn seeded(site: &Site, crew: Crew, seed: u64, tick: &mut Tick<'_>) -> Trace {
    let ledger = Shared::default();
    let hire = |index| Hand::new(hire(site, index, false, &ledger));
    let mut hands: Vec<Hand> = (0..crew.workers).map(hire).collect();
    let mut draws = Draws(seed);
    let weight = [1, 1, 3, 7][(draws.next() % 4) as usize];
    let favoured = (draws.next() % crew.workers as u64) as usize;
    let (mut now, mut passes, mut steps) = (START, 0, 0);
    while passes < crew.passes {
        if hands
            .iter()
            .all(|hand| hand.streak >= crew.rest && hand.awake(now))
        {
            break;
        }
        let awake: Vec<usize> = (0..hands.len())
            .filter(|&index| hands[index].awake(now))
            .collect();
        if awake.iter().all(|&index| hands[index].stuck) {
            for &index in &awake {
                let hand = &mut hands[index];
                hand.streak += usize::from(hand.idle);
                hand.stuck = false;
            }
            let quiet = hands.iter().all(|hand| hand.streak >= 40);
            now = store_now(site).max(now) + if quiet { crew.coarse } else { 1_000 };
            site.shelf.set(now);
            tick(now);
            steps += 1;
            continue;
        }
        let others: Vec<usize> = awake.iter().copied().filter(|&at| at != favoured).collect();
        let favour = awake.contains(&favoured) && draws.next() % (weight + 1) < weight;
        let pick = if favour || others.is_empty() {
            *awake
                .iter()
                .find(|&&at| at == favoured)
                .unwrap_or(&awake[0])
        } else {
            others[(draws.next() % others.len() as u64) as usize]
        };
        hands[pick].step(site, crew, pick, now, &ledger);
        passes += 1;
    }
    let upsets = hands.iter().filter(|hand| hand.upset).count();
    let unavailable = hands.iter().map(|hand| hand.unavailable).sum();
    let by_worker = hands.iter().map(|hand| hand.passes).collect();
    let runs = hands.into_iter().map(Hand::lines).collect();
    let ledger = ledger
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    Trace {
        runs,
        passes,
        steps,
        now,
        ledger,
        upsets,
        unavailable,
        by_worker,
    }
}

#[derive(Default)]
struct Flags {
    stuck_in: AtomicU64,
    idle: AtomicBool,
    asleep: AtomicBool,
    upset: AtomicBool,
}

fn threaded(site: &Site, crew: Crew, tick: &mut Tick<'_>) -> Trace {
    const BOUND: Duration = Duration::from_secs(180);
    let ledger = Shared::default();
    let clock = AtomicU64::new(START);
    let round = AtomicU64::new(1);
    let done = AtomicBool::new(false);
    let passes = AtomicUsize::new(0);
    let unavailable = AtomicUsize::new(0);
    let flags: Vec<Flags> = (0..crew.workers).map(|_| Flags::default()).collect();
    let lines: Mutex<Vec<(usize, usize, Vec<String>)>> = Mutex::default();
    let nap = std::env::var("PAIR_NAP_US")
        .ok()
        .and_then(|text| text.parse().ok());
    let nap = Duration::from_micros(nap.unwrap_or(if crew.disk { 2_000 } else { 100 }));
    let started = Instant::now();
    let (mut now, mut steps) = (START, 0);
    let mut early: Vec<Option<Hand>> = (0..crew.workers)
        .map(|index| (!crew.late).then(|| Hand::new(hire(site, index, false, &ledger))))
        .collect();
    std::thread::scope(|scope| {
        for (index, mine) in flags.iter().enumerate() {
            let (ledger, clock, done, passes, lines) = (&ledger, &clock, &done, &passes, &lines);
            let unavailable = &unavailable;
            let round = &round;
            let early = early[index].take();
            scope.spawn(move || {
                let mut hand = early.unwrap_or_else(|| Hand::new(hire(site, index, false, ledger)));
                while !done.load(Ordering::SeqCst) {
                    let began_in = round.load(Ordering::SeqCst);
                    let now = clock.load(Ordering::SeqCst);
                    mine.asleep.store(!hand.awake(now), Ordering::SeqCst);
                    if !hand.awake(now) {
                        std::thread::sleep(Duration::from_micros(100));
                        continue;
                    }
                    hand.step(site, crew, index, now, ledger);
                    passes.fetch_add(1, Ordering::SeqCst);
                    mine.idle.store(hand.idle, Ordering::SeqCst);
                    mine.upset.store(hand.upset, Ordering::SeqCst);
                    mine.asleep.store(!hand.awake(now), Ordering::SeqCst);
                    if hand.stuck {
                        mine.stuck_in.store(began_in, Ordering::SeqCst);
                        std::thread::sleep(nap);
                    } else {
                        mine.stuck_in.store(0, Ordering::SeqCst);
                    }
                }
                unavailable.fetch_add(hand.unavailable, Ordering::SeqCst);
                let mut lines = lines.lock().unwrap_or_else(PoisonError::into_inner);
                lines.push((index, hand.passes, hand.lines()));
            });
        }
        let mut streaks = vec![0_usize; crew.workers];
        while passes.load(Ordering::SeqCst) < crew.passes && started.elapsed() < BOUND {
            let asleep = |mine: &Flags| mine.asleep.load(Ordering::SeqCst);
            let current = round.load(Ordering::SeqCst);
            if !flags
                .iter()
                .all(|mine| asleep(mine) || mine.stuck_in.load(Ordering::SeqCst) == current)
            {
                std::thread::yield_now();
                continue;
            }
            for (streak, mine) in streaks.iter_mut().zip(&flags) {
                if asleep(mine) {
                    continue;
                }
                let idle = mine.idle.load(Ordering::SeqCst);
                *streak = if idle { *streak + 1 } else { 0 };
            }
            if streaks.iter().all(|&streak| streak >= crew.rest) && !flags.iter().any(asleep) {
                break;
            }
            let quiet = streaks.iter().all(|&streak| streak >= 40);
            now = store_now(site).max(now) + if quiet { crew.coarse } else { 1_000 };
            site.shelf.set(now);
            clock.store(now, Ordering::SeqCst);
            tick(now);
            round.fetch_add(1, Ordering::SeqCst);
            steps += 1;
        }
        done.store(true, Ordering::SeqCst);
    });
    let mut lines = lines.into_inner().unwrap_or_else(PoisonError::into_inner);
    lines.sort();
    let upsets = flags
        .iter()
        .filter(|mine| mine.upset.load(Ordering::SeqCst));
    Trace {
        by_worker: lines.iter().map(|(_, passes, _)| *passes).collect(),
        runs: lines.into_iter().map(|(_, _, runs)| runs).collect(),
        passes: passes.load(Ordering::SeqCst),
        steps,
        now,
        ledger: ledger
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone(),
        upsets: upsets.count(),
        unavailable: unavailable.load(Ordering::SeqCst),
    }
}
