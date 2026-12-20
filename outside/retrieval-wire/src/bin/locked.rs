use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use retrieval_wire::cases::BEN;
use retrieval_wire::gate::shelf::Store;
use retrieval_wire::host::{BASE, Ports};
use retrieval_wire::live::{Hands, Lay, Set, hands, set};
use tod_core::ports::clock::InMemoryClock;
use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::ports::record_store::{CommitError, Expect, Record, RecordStore, Transaction};
use tod_core::records::{Key as RowKey, Timestamp};
use tod_core::verbs::Lease;
use tod_store_sqlite::FILE_NAME;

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

fn renewal(answer: Result<Lease, tod_kernel::KernelError>) -> &'static str {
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
        let made = set(LAY, &Store::Sqlite(root.clone()), ports);
        let Hands {
            holder,
            lease,
            store,
            ..
        } = hands(&made.gate);
        let (second, _) = second_lease(&made);
        let stop = Arc::new(AtomicBool::new(false));
        let renewer = period.map(|period| {
            let stop = Arc::clone(&stop);
            std::thread::spawn(move || {
                let mut waits = Waits::default();
                while !stop.load(Ordering::SeqCst) {
                    let began = Instant::now();
                    let answer = renewal(holder.renew(&lease));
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
            waits.take(put(&store, &second));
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
        let period = period.map_or("no renewal".to_owned(), |period| period.to_string());
        println!("beside\t{period}\t{seconds}\t{}\t{renewals}", waits.line());
    }
}

fn main() {
    let ports = Ports {
        clock: Arc::new(InMemoryClock::ticking(Timestamp::from_millis(BASE))),
        entropy: Arc::new(InMemoryEntropy::new(7)),
    };
    let mut args = std::env::args().skip(1);
    match (args.next().as_deref(), args.next(), args.next()) {
        (Some("held"), Some(root), _) => held(PathBuf::from(root), &ports),
        (Some("beside"), Some(root), scale) => {
            let scale = scale.and_then(|text| text.parse().ok()).unwrap_or(10);
            beside(PathBuf::from(root), scale, &ports);
        }
        _ => eprintln!(
            "locked held <directory> | locked beside <directory> [tenths of the cells' seconds]"
        ),
    }
}
