use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use retrieval_wire::cases::{ANA, BEN};
use retrieval_wire::gate::kernel::at;
use retrieval_wire::gate::shelf::Store;
use retrieval_wire::host::{BASE, Ports};
use retrieval_wire::live::{Hands, Lay, Set, hands, set};
use tod_core::ports::clock::InMemoryClock;
use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::ports::record_store::PageLimit;
use tod_core::ports::record_store::{CommitError, Expect, Record, RecordStore, Transaction};
use tod_core::ports::runner::{InMemoryRunner, Runner};
use tod_core::records::{Key as RowKey, SourceCursor, SourceId, Timestamp};
use tod_core::verbs::Lease;
use tod_kernel::{PassKind, RunLimits, Worker};
use tod_store_sqlite::FILE_NAME;

#[path = "locked/crew.rs"]
mod crew;
#[path = "locked/crowd.rs"]
mod crowd;
#[path = "locked/inside.rs"]
mod inside;
#[path = "locked/later.rs"]
mod later;

const EDGES: [u64; 11] = [
    2_500, 3_000, 4_000, 6_000, 10_000, 20_000, 50_000, 100_000, 500_000, 1_000_000, 5_000_000,
];

fn micros(since: Instant) -> u64 {
    u64::try_from(since.elapsed().as_micros()).unwrap_or(u64::MAX)
}

fn kind(answer: &Result<(), CommitError>) -> &'static str {
    match answer {
        Ok(()) => "Ok",
        Err(CommitError::Conflict(_)) => "Conflict",
        Err(CommitError::Fenced(_)) => "Fenced",
        Err(CommitError::Invalid) => "Invalid",
        Err(CommitError::Unavailable) => "Unavailable",
        Err(_) => "another error",
    }
}

/// `put` returns the microseconds of the commit alone and its answer.
fn put(store: &Arc<dyn RecordStore>, lease: &Lease) -> (u64, &'static str) {
    let key = RowKey::Task(lease.task);
    let row = store.get(&key).expect("the store reads");
    let row = row.expect("the task stands");
    let version = row.version();
    let Record::Task(mut task) = row.into_record() else {
        panic!("a task key holds a task");
    };
    task.exposed = !task.exposed;
    let put = Transaction::new()
        .fence(lease.task, lease.token)
        .put(Record::Task(task), Expect::Version(version));
    let began = Instant::now();
    let answer = store.commit(put);
    (micros(began), kind(&answer))
}

#[derive(Default)]
struct Waits {
    all: Vec<u64>,
    kinds: BTreeMap<&'static str, u64>,
    worst: BTreeMap<&'static str, u64>,
}

impl Waits {
    fn merge(&mut self, other: Self) {
        self.all.extend(other.all);
        for (kind, count) in other.kinds {
            *self.kinds.entry(kind).or_default() += count;
        }
        for (kind, worst) in other.worst {
            let held = self.worst.entry(kind).or_default();
            *held = (*held).max(worst);
        }
    }

    fn take(&mut self, (wait, kind): (u64, &'static str)) {
        self.all.push(wait);
        *self.kinds.entry(kind).or_default() += 1;
        let worst = self.worst.entry(kind).or_default();
        *worst = (*worst).max(wait);
    }

    fn line(&mut self) -> String {
        self.all.sort_unstable();
        let at = |part: usize| {
            let index = (self.all.len().saturating_sub(1)) * part / 1_000;
            self.all.get(index).copied().unwrap_or(0)
        };
        let mut buckets = [0_u64; 12];
        for wait in &self.all {
            let slot = EDGES.iter().position(|edge| wait < edge).unwrap_or(11);
            buckets[slot] += 1;
        }
        let buckets: Vec<String> = buckets.iter().map(u64::to_string).collect();
        let kinds: Vec<String> = self
            .kinds
            .iter()
            .map(|(kind, count)| format!("{kind} {count} (longest {})", self.worst[kind]))
            .collect();
        format!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            self.all.len(),
            at(0),
            at(500),
            at(990),
            at(1_000),
            self.kinds.get("Unavailable").copied().unwrap_or(0),
            kinds.join(", "),
            buckets.join("\t")
        )
    }
}

const LAY: Lay = Lay {
    kept: 1,
    home: true,
    down: false,
    ruled: true,
    fresh: false,
    pause_micros: 0,
};

const BUCKETS: &str = "under 2.5 ms\tunder 3 ms\tunder 4 ms\tunder 6 ms\tunder 10 ms\tunder 20 ms\tunder 50 ms\tunder 100 ms\tunder 500 ms\tunder 1 s\tunder 5 s\t5 s and more";

fn second_lease(made: &Set) -> (Lease, PathBuf) {
    let backed = made.gate.backed().expect("a gate over the kernel");
    let world = backed.world();
    let dir = world.shelf.dir().expect("a store on disk").to_path_buf();
    (world.leases[BEN].clone(), dir)
}

fn held(root: PathBuf, ports: &Ports) {
    println!(
        "held\tthe write lock is held for, microseconds\tcommits\tthe commit, microseconds: least\tmedian\t99 in 100\tmost\tended Unavailable\tanswers, by kind\t{BUCKETS}"
    );
    let cells = [
        (0, 40),
        (500, 40),
        (1_000, 40),
        (2_000, 40),
        (5_000, 40),
        (10_000, 30),
        (20_000, 30),
        (50_000, 20),
        (100_000, 20),
        (200_000, 10),
        (500_000, 10),
        (1_000_000, 6),
        (2_000_000, 4),
        (4_000_000, 3),
        (4_800_000, 3),
        (4_950_000, 3),
        (5_050_000, 3),
        (5_500_000, 3),
        (7_000_000, 2),
    ];
    let made = set(LAY, &Store::Sqlite(root), ports);
    let store = hands(&made.gate).store;
    let (lease, dir) = second_lease(&made);
    let mut lock = rusqlite::Connection::open(dir.join(FILE_NAME)).expect("the store file opens");
    for (hold, count) in cells {
        let mut waits = Waits::default();
        for _ in 0..count {
            let taken = Arc::new(AtomicBool::new(false));
            let seen = Arc::clone(&taken);
            let holder = std::thread::spawn(move || {
                lock.execute_batch("BEGIN IMMEDIATE")
                    .expect("the write lock is free");
                seen.store(true, Ordering::SeqCst);
                std::thread::sleep(Duration::from_micros(hold));
                lock.execute_batch("ROLLBACK")
                    .expect("the transaction ends");
                lock
            });
            while !taken.load(Ordering::SeqCst) {
                std::hint::spin_loop();
            }
            waits.take(put(&store, &lease));
            lock = holder.join().expect("the holding thread ends");
        }
        println!("held\t{hold}\t{}", waits.line());
    }
}

fn renewal(answer: &Result<Lease, tod_kernel::KernelError>) -> &'static str {
    match answer {
        Ok(_) => "Ok",
        Err(tod_kernel::KernelError::Contended) => "Contended",
        Err(tod_kernel::KernelError::Unavailable) => "Unavailable",
        Err(tod_kernel::KernelError::LeaseLost) => "LeaseLost",
        Err(_) => "another error",
    }
}

fn beside(root: PathBuf, scale: u64, ports: &Ports) {
    println!(
        "beside\tthe holder renews every, microseconds\tseconds\tcommits of the second worker\tthe commit, microseconds: least\tmedian\t99 in 100\tmost\tended Unavailable\tanswers, by kind\t{BUCKETS}\trenewals\tthe renewal, microseconds: least\tmedian\t99 in 100\tmost\trenewals ended Unavailable\tthe renewals' answers, by kind"
    );
    let cells: [(Option<u64>, u64); 12] = [
        (None, 10),
        (Some(0), 40),
        (Some(200), 20),
        (Some(1_000), 20),
        (Some(2_000), 20),
        (Some(5_000), 20),
        (Some(10_000), 20),
        (Some(20_000), 20),
        (Some(50_000), 20),
        (Some(200_000), 20),
        (Some(1_000_000), 20),
        (Some(10_000_000), 65),
    ];
    for (period, seconds) in cells {
        let seconds = (seconds * scale / 10).max(2);
        let line = cell(&root, period, 0, seconds, ports, false);
        let period = period.map_or("no renewal".to_owned(), |period| period.to_string());
        println!("beside\t{period}\t{seconds}\t{line}");
    }
}

fn paced(root: PathBuf, seconds: u64, ports: &Ports) {
    println!(
        "paced\tthe second worker pauses between two commits, microseconds\tthe holder renews every, microseconds\tseconds\tcommits of the second worker\tthe commit, microseconds: least\tmedian\t99 in 100\tmost\tended Unavailable\tanswers, by kind\t{BUCKETS}\trenewals\tthe renewal, microseconds: least\tmedian\t99 in 100\tmost\trenewals ended Unavailable\tthe renewals' answers, by kind"
    );
    for pace in [0, 20, 50, 100, 200, 500, 1_000, 2_000, 5_000, 10_000] {
        let line = cell(&root, Some(100_000), pace, seconds, ports, false);
        println!("paced\t{pace}\t100000\t{seconds}\t{line}");
    }
}

fn unpaced(root: PathBuf, seconds: u64, ports: &Ports) {
    let line = cell(&root, Some(100_000), 0, seconds, ports, false);
    println!("paced\t0\t100000\t{seconds}\t{line}");
}

fn worked(root: PathBuf, seconds: u64, ports: &Ports) {
    println!(
        "worker\tthe worker pauses between two passes, microseconds\tthe holder renews every, microseconds\tseconds\tpasses of the worker\tthe pass, microseconds: least\tmedian\t99 in 100\tmost\tended Unavailable\tpasses, by kind\t{BUCKETS}\trenewals\tthe renewal, microseconds: least\tmedian\t99 in 100\tmost\trenewals ended Unavailable\tthe renewals' answers, by kind"
    );
    for pace in [0, 200, 1_000, 5_000, 20_000] {
        let line = cell(&root, Some(100_000), pace, seconds, ports, true);
        println!("worker\t{pace}\t100000\t{seconds}\t{line}");
    }
    let line = cell(&root, Some(10_000_000), 0, 28, ports, true);
    println!("worker\t0\t10000000\t28\t{line}");
}

fn worker_of(made: &Set) -> Worker {
    worker_on(made, "feed")
}

fn cursor_on(made: &Set, name: &str) -> SourceId {
    let backed = made.gate.backed().expect("a gate over the kernel");
    let world = backed.world();
    let feed = SourceId::new(name).expect("a valid source");
    let cursor = SourceCursor::new(
        feed.clone(),
        10_000,
        world.scopes[ANA],
        world.home(ANA),
        at(),
    );
    world.put(Record::SourceCursor(cursor));
    feed
}

fn worker_on(made: &Set, name: &str) -> Worker {
    let feed = cursor_on(made, name);
    let backed = made.gate.backed().expect("a gate over the kernel");
    let ports = backed.world().shelf.ports();
    let runner: Arc<dyn Runner> = Arc::new(InMemoryRunner::default());
    let page = PageLimit::new(8).expect("a page of 8 rows");
    let limits = RunLimits::new(8, 60_000, page);
    Worker::new(ports, runner, vec![feed], limits).expect("a worker")
}

fn passed(worker: &mut Worker) -> (u64, &'static str) {
    let began = Instant::now();
    let kind = match worker.pass().did {
        PassKind::Idle => "Idle",
        PassKind::Claimed => "Claimed",
        PassKind::Started => "Started",
        PassKind::Quiet => "Quiet",
        PassKind::Relayed(_) => "Relayed",
        PassKind::Ended(_) => "Ended",
    };
    (micros(began), kind)
}

fn cell(
    root: &Path,
    period: Option<u64>,
    pace: u64,
    seconds: u64,
    ports: &Ports,
    by_worker: bool,
) -> String {
    let made = set(LAY, &Store::Sqlite(root.to_path_buf()), ports);
    let Hands {
        holder,
        lease,
        store,
        clock,
        ..
    } = hands(&made.gate);
    let (second, _) = second_lease(&made);
    let mut worker = by_worker.then(|| worker_of(&made));
    let stop = Arc::new(AtomicBool::new(false));
    let renewer = period.map(|period| {
        let stop = Arc::clone(&stop);
        std::thread::spawn(move || {
            let mut waits = Waits::default();
            while !stop.load(Ordering::SeqCst) {
                let began = Instant::now();
                let answer = renewal(&holder.renew(&lease));
                waits.take((micros(began), answer));
                let due = Instant::now() + Duration::from_micros(period);
                while Instant::now() < due && !stop.load(Ordering::SeqCst) {
                    let left = due.saturating_duration_since(Instant::now());
                    std::thread::sleep(left.min(Duration::from_millis(20)));
                }
            }
            waits
        })
    });
    let began = Instant::now();
    let mut waits = Waits::default();
    while began.elapsed() < Duration::from_secs(seconds) || waits.all.len() < 12 {
        waits.take(match worker.as_mut() {
            Some(worker) => {
                clock.advance(1);
                passed(worker)
            }
            None => put(&store, &second),
        });
        let due = Instant::now() + Duration::from_micros(pace);
        while Instant::now() < due {
            std::hint::spin_loop();
        }
    }
    stop.store(true, Ordering::SeqCst);
    let mut renewals = renewer.map(|thread| thread.join().expect("the renewing thread ends"));
    let renewals = renewals
        .as_mut()
        .map_or("0\t0\t0\t0\t0\t0\tnone".to_owned(), |waits| {
            let line = waits.line();
            let cells: Vec<&str> = line.split('\t').take(7).collect();
            cells.join("\t")
        });
    format!("{}\t{renewals}", waits.line())
}

fn main() {
    let ports = Ports {
        clock: Arc::new(InMemoryClock::ticking(Timestamp::from_millis(BASE))),
        entropy: Arc::new(InMemoryEntropy::new(7)),
    };
    let mut args = std::env::args().skip(1);
    let number =
        |text: Option<String>, or: u64| text.and_then(|text| text.parse().ok()).unwrap_or(or);
    let all: Vec<String> = std::env::args().skip(1).collect();
    if let [mode, role, dir, numbers @ ..] = all.as_slice()
        && mode == "crew-child"
        && numbers.len() == 7
    {
        let mut parsed = [0_u64; 7];
        for (slot, text) in parsed.iter_mut().zip(numbers) {
            *slot = text.parse().unwrap_or(0);
        }
        crew::child(role, Path::new(dir), parsed, &ports);
        return;
    }
    if let [mode, root, calls, more @ ..] = all.as_slice()
        && mode == "clock"
    {
        println!("{}", inside::CLOCK_HEAD);
        let calls = calls.parse().unwrap_or(1_000);
        let label = more.first().map_or("-", String::as_str);
        let verb = more.get(1).map_or("tool", String::as_str);
        let kind = inside::KINDS.iter().position(|kind| *kind == verb);
        let far = more.get(2).is_some_and(|word| word == "far");
        let kind = kind.unwrap_or(2) as u64;
        let line = inside::clock(Path::new(root), calls, label, kind, far, &ports);
        println!("{line}");
        return;
    }
    if let [mode, root, turns, more @ ..] = all.as_slice()
        && mode == "rebuild"
    {
        let turns = turns.parse().unwrap_or(300);
        let word = |at: usize, or: u64| {
            more.get(at)
                .and_then(|text| text.parse().ok())
                .unwrap_or(or)
        };
        let (past, claim) = (word(0, 1_300), word(1, 1_300));
        let (follow, early) = (word(2, 0), word(3, 0));
        println!("{}", later::REBUILT_HEAD);
        let line = later::rebuilt(Path::new(root), [turns, past, claim, follow, early], &ports);
        println!("{line}");
        return;
    }
    if let [mode, root, place, seconds, more @ ..] = all.as_slice()
        && mode == "later"
    {
        let value = |name: &str| more.iter().find_map(|word| word.strip_prefix(name));
        let one = |name: &str, or: u64| {
            let parsed = value(name).and_then(|text| text.parse().ok());
            parsed.unwrap_or(or)
        };
        let jump = value("jump=").and_then(|text| text.split_once(','));
        let jump = jump.map_or((0, 0), |(at, by)| {
            (at.parse().unwrap_or(0), by.parse().unwrap_or(0))
        });
        let place = inside::PLACES.iter().position(|name| name == place);
        let lay = later::Lay {
            place: place.unwrap_or(5) as u64,
            seconds: seconds.parse().unwrap_or(60),
            lag_micros: one("lag=", 0),
            ahead_millis: one("ahead=", 0),
            behind_millis: one("behind=", 0),
            job_millis: one("job=", 1_000),
            calls: one("calls=", 1),
            jump,
            held_job: usize::try_from(one("hold=", 0)).unwrap_or(0),
        };
        println!("{}", later::HEAD);
        println!("{}", later::later(Path::new(root), &lay, &ports));
        return;
    }
    if let [mode, root, writers, verb, place, seconds, more @ ..] = all.as_slice()
        && mode == "inside"
    {
        let index = |names: &[&str], value: &str| {
            let found = names.iter().position(|name| *name == value);
            found.unwrap_or(0) as u64
        };
        let pair = |name: &str| {
            let word = more.iter().find_map(|word| word.strip_prefix(name));
            let (old, next) = word?.split_once(',')?;
            Some((old.parse().unwrap_or(0), next.parse().unwrap_or(0)))
        };
        let lay = inside::Lay {
            writers: writers.parse().unwrap_or(0),
            kind: index(&inside::KINDS, verb),
            place: index(&inside::PLACES, place),
            seconds: seconds.parse().unwrap_or(120),
            shared: pair("shared="),
            backend: pair("backend="),
        };
        println!("{}", inside::HEAD);
        println!("{}", inside::inside(Path::new(root), &lay, &ports));
        return;
    }
    if let [mode, root, writers, seeker, pause, seconds, more @ ..] = all.as_slice()
        && mode == "crew"
    {
        let mut lay = crew::Lay {
            writers: writers.parse().unwrap_or(1),
            seeker: seeker.parse().ok(),
            pause: pause.parse().unwrap_or(5_000_000),
            seconds: seconds.parse().unwrap_or(150),
            asks: 0,
            kind: 0,
            stall: (0, 0),
            seekers: 1,
            lock: (0, 0),
        };
        for word in more {
            let (name, value) = word.split_once('=').unwrap_or(("asks", word.as_str()));
            let mut numbers = value.split(',').map(|text| text.parse().unwrap_or(0));
            let mut next = || numbers.next().unwrap_or(0);
            match name {
                "asks" => lay.asks = next(),
                "kind" => {
                    lay.kind = ["wake", "step", "model"]
                        .iter()
                        .position(|kind| *kind == value)
                        .unwrap_or(0) as u64
                }
                "stall" => lay.stall = (next(), next()),
                "lock" => lay.lock = (next(), next()),
                "seekers" => lay.seekers = usize::try_from(next()).unwrap_or(1),
                _ => {}
            }
        }
        println!("{}", crew::HEAD);
        println!("{}", crew::crew(Path::new(root), &lay, &ports));
        return;
    }
    if let [mode, root, writers, writes, pace, period, seconds] = all.as_slice()
        && mode == "crowd"
    {
        let lay = crowd::Lay {
            writers: writers.parse().unwrap_or(1),
            by_worker: writes == "passes",
            seeker: writes == "puts+seeker",
            pace: pace.parse().unwrap_or(0),
            period: period.parse().unwrap_or(10_000_000),
            seconds: seconds.parse().unwrap_or(20),
        };
        println!("{}", crowd::HEAD);
        println!("{}", crowd::crowd(Path::new(root), &lay, &ports));
        return;
    }
    match (args.next().as_deref(), args.next(), args.next()) {
        (Some("held"), Some(root), _) => held(PathBuf::from(root), &ports),
        (Some("beside"), Some(root), scale) => {
            beside(PathBuf::from(root), number(scale, 10), &ports)
        }
        (Some("worker"), Some(root), seconds) => {
            worked(PathBuf::from(root), number(seconds, 20), &ports);
        }
        (Some("unpaced"), Some(root), seconds) => {
            unpaced(PathBuf::from(root), number(seconds, 20), &ports);
        }
        (Some("paced"), Some(root), seconds) => {
            paced(PathBuf::from(root), number(seconds, 20), &ports)
        }
        _ => eprintln!(
            "locked held <directory> | locked beside <directory> [tenths of the cells' seconds] | locked paced <directory> [seconds a cell] | locked unpaced <directory> [seconds] | locked worker <directory> [seconds a cell] | locked crowd <directory> <writers> <puts|passes|puts+seeker> <pause, microseconds> <period, microseconds> <seconds> | locked crew <directory> <writers> <the seeker's pause, microseconds, or none> <the holder's pause, microseconds> <seconds> [asks=<milliseconds between two requests of the holder's run>] [kind=wake|step|model] [stall=<the run's age, milliseconds>,<the length, milliseconds>] [seekers=<count>] [lock=<milliseconds behind the run's start at which a further connection takes the write lock>,<milliseconds it holds the lock>] | locked inside <directory> <writers> <model|effect|tool> <read|send|reply|commit|held|provision> <the longest stall, seconds> [shared=<the old holder's lag behind the taking, microseconds>,<the next holder's lag behind its claim, microseconds>] [backend=<the old holder's lag behind the taking, microseconds>,<0 for a next holder whose run hangs, or n for one tool call n - 1 milliseconds behind the next holder's run's start>] | locked clock <directory> <calls> [label] [model|effect|tool] [far] | locked later <directory> <read|send|reply|commit|held|provision> <the longest stall, seconds> [lag=<the old holder's lag behind the taking, microseconds>] [ahead=<milliseconds a Start waits before the backend takes it>] [behind=<milliseconds a Start's reply waits>] [job=<milliseconds from a job's acceptance to its finish>] [calls=<tool calls of the next holder's runs>] [jump=<milliseconds into the play>,<milliseconds every clock steps forward>] [hold=<the place, from 1, of the job that finishes one second behind the jump>] | locked rebuild <directory> <turns of the run ahead of the call> [microseconds from the lease's term to the other worker's first try] [microseconds its claim is taken to last] [1 for a model call of the other worker's own half a second behind its claim] [1 for a worker that asks its claim every 200 microseconds from the play's start]"
        ),
    }
}
