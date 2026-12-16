//! A host tallies its record store calls and passes. The probe samples the store's write lock.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use rusqlite::config::DbConfig;
use rusqlite::{Connection, ErrorCode, OpenFlags};
use tod::stores;
use tod_core::ports::record_store::CommitError;
use tod_store_sqlite::{SqliteStore, system_clock};

use crate::STORES;

pub const IDLE_MS: &str = "TOD_WHOLE_IDLE_MS";
pub const QUIET_MS: &str = "TOD_WHOLE_QUIET_MS";
pub const STAY_MS: &str = "TOD_WHOLE_STAY_MS";
pub const BUSY_MS: &str = "TOD_WHOLE_BUSY_MS";
pub const BUSY_POLL_US: &str = "TOD_WHOLE_BUSY_POLL_US";
pub const PROBE_STOP: &str = "probe.stop";
pub const BUCKETS: usize = 28;

/// A duration of `d` whole microseconds falls in bucket `min(floor(log2(d + 1)), BUCKETS - 1)`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stat {
    pub n: u64,
    pub ok: u64,
    pub conflict: u64,
    pub fenced: u64,
    pub unavailable: u64,
    pub other: u64,
    pub sum_us: u64,
    pub max_us: u64,
    pub buckets: [u64; BUCKETS],
}

impl Stat {
    pub fn add(&mut self, took: Duration) {
        let micros = u64::try_from(took.as_micros()).unwrap_or(u64::MAX);
        self.n += 1;
        self.sum_us = self.sum_us.saturating_add(micros);
        self.max_us = self.max_us.max(micros);
        let bucket = (micros.saturating_add(1).ilog2() as usize).min(BUCKETS - 1);
        self.buckets[bucket] += 1;
    }

    pub fn merge(&mut self, other: &Self) {
        self.n += other.n;
        self.ok += other.ok;
        self.conflict += other.conflict;
        self.fenced += other.fenced;
        self.unavailable += other.unavailable;
        self.other += other.other;
        self.sum_us += other.sum_us;
        self.max_us = self.max_us.max(other.max_us);
        for (mine, theirs) in self.buckets.iter_mut().zip(other.buckets) {
            *mine += theirs;
        }
    }

    /// For a quantile in bucket `i`, `quantile_us` reports `min(2^(i + 1) - 1, max_us)`.
    pub fn quantile_us(&self, part: f64) -> u64 {
        let wanted = (self.n as f64 * part).ceil() as u64;
        let mut seen = 0;
        for (bucket, count) in self.buckets.iter().enumerate() {
            seen += count;
            if seen >= wanted.max(1) {
                return (1_u64 << (bucket + 1)).saturating_sub(1).min(self.max_us);
            }
        }
        self.max_us
    }

    fn line(&self, class: &str) -> String {
        let buckets: Vec<String> = self.buckets.iter().map(u64::to_string).collect();
        format!(
            "host: tally class={class} n={} ok={} conflict={} fenced={} unavailable={} other={} sum_us={} \
             max_us={} buckets={}",
            self.n,
            self.ok,
            self.conflict,
            self.fenced,
            self.unavailable,
            self.other,
            self.sum_us,
            self.max_us,
            buckets.join(",")
        )
    }
}

impl Stat {
    /// Parses a line that `line` wrote.
    pub fn parse(line: &str) -> Option<(String, Self)> {
        let rest = line.strip_prefix("host: tally ")?;
        let mut fields = BTreeMap::new();
        for field in rest.split(' ') {
            let (name, value) = field.split_once('=')?;
            fields.insert(name, value);
        }
        let number = |name: &str| fields.get(name)?.parse::<u64>().ok();
        let mut buckets = [0; BUCKETS];
        for (slot, text) in buckets.iter_mut().zip(fields.get("buckets")?.split(',')) {
            *slot = text.parse().ok()?;
        }
        let stat = Self {
            n: number("n")?,
            ok: number("ok")?,
            conflict: number("conflict")?,
            fenced: number("fenced")?,
            unavailable: number("unavailable")?,
            other: number("other")?,
            sum_us: number("sum_us")?,
            max_us: number("max_us")?,
            buckets,
        };
        Some(((*fields.get("class")?).to_owned(), stat))
    }
}

/// A commit whose one put is a source cursor has the class `cursor`; any other commit has the kinds of its
/// puts joined by `+`. A read has the class `read`, and a pass `pass:` and its kind.
pub struct Tally {
    started: Instant,
    stats: Mutex<BTreeMap<String, Stat>>,
}

impl Tally {
    pub fn new() -> Self {
        Self {
            started: Instant::now(),
            stats: Mutex::new(BTreeMap::new()),
        }
    }

    fn with(&self, class: &str, took: Duration, count: impl FnOnce(&mut Stat)) {
        let mut stats = self.stats.lock().unwrap_or_else(PoisonError::into_inner);
        let stat = stats.entry(class.to_owned()).or_default();
        stat.add(took);
        count(stat);
    }

    /// Prints each commit that answered `Unavailable` with its duration.
    pub fn commit(&self, class: &str, took: Duration, answer: &Result<(), CommitError>) {
        self.with(class, took, |stat| match answer {
            Ok(()) => stat.ok += 1,
            Err(CommitError::Conflict(_)) => stat.conflict += 1,
            Err(CommitError::Fenced(_)) => stat.fenced += 1,
            Err(CommitError::Unavailable) => stat.unavailable += 1,
            Err(_) => stat.other += 1,
        });
        if matches!(answer, Err(CommitError::Unavailable)) {
            eprintln!(
                "host: unavailable class={class} took_ms={} at_ms={}",
                took.as_millis(),
                self.started.elapsed().as_millis()
            );
        }
    }

    /// `failed` counts the read or pass as unavailable.
    pub fn call(&self, class: &str, took: Duration, failed: bool) {
        self.with(class, took, |stat| {
            if failed {
                stat.unavailable += 1;
            } else {
                stat.ok += 1;
            }
        });
    }

    pub fn print(&self) {
        let stats = self.stats.lock().unwrap_or_else(PoisonError::into_inner);
        for (class, stat) in stats.iter() {
            eprintln!("{}", stat.line(class));
        }
    }
}

fn number(name: &str) -> Option<u64> {
    std::env::var(name).ok()?.parse().ok()
}

/// This process's user and system time in milliseconds: fields 14 and 15 of `/proc/self/stat`, at the
/// kernel's 100 clock ticks a second.
pub fn cpu_ms() -> u64 {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    let fields = stat.rsplit_once(')').map_or("", |(_, rest)| rest);
    let times = fields.split_whitespace().skip(11).take(2);
    let ticks: u64 = times.filter_map(|ticks| ticks.parse::<u64>().ok()).sum();
    ticks * 10
}

/// Opens a connection of this process's own on the root's record store file. The connection leaves the log
/// in place at its close.
pub fn connect(root: &Path) -> Connection {
    let dir = std::fs::canonicalize(root.join(STORES).join(stores::RECORDS))
        .expect("the record store's directory resolves");
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_PRIVATE_CACHE
        | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let connection = Connection::open_with_flags(dir.join(tod_store_sqlite::FILE_NAME), flags)
        .expect("the store file opens");
    connection
        .set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
        .expect("the close checkpoint is turned off");
    connection
}

/// SplitMix64 over `state`.
fn draw(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// The probe asks for the store's write lock with a busy timeout of 0 and gives it back with a rollback,
/// then sleeps a drawn 500 to 1,499 microseconds. It ends once the file `probe.stop` stands in the root and
/// prints `probe: samples=<n> held=<n> other=<n> ms=<n>`: `held` counts the asks the engine answered busy.
pub fn probe(root: &Path) {
    let connection = connect(root);
    connection
        .busy_timeout(Duration::ZERO)
        .expect("the probe's busy timeout is set");
    let stop = root.join(PROBE_STOP);
    let (mut free, mut held, mut other) = (0_u64, 0_u64, 0_u64);
    let mut state = u64::from(std::process::id());
    let started = Instant::now();
    while !stop.exists() {
        match connection.execute_batch("BEGIN IMMEDIATE") {
            Ok(()) => {
                free += 1;
                connection
                    .execute_batch("ROLLBACK")
                    .expect("the probe's transaction ends");
            }
            Err(rusqlite::Error::SqliteFailure(error, _))
                if error.code == ErrorCode::DatabaseBusy =>
            {
                held += 1;
            }
            Err(_) => other += 1,
        }
        std::thread::sleep(Duration::from_micros(500 + draw(&mut state) % 1_000));
    }
    println!(
        "probe: samples={} held={held} other={other} ms={}",
        free + held + other,
        started.elapsed().as_millis()
    );
}

static POLL_US: AtomicU64 = AtomicU64::new(0);
static BUDGET_US: AtomicU64 = AtomicU64::new(0);

/// The busy handler of `TOD_WHOLE_BUSY_POLL_US`: it sleeps `POLL_US` and asks again while the sleeps so far
/// sum to less than `BUDGET_US`.
fn poll(count: i32) -> bool {
    let poll = POLL_US.load(Ordering::Relaxed);
    let slept = poll.saturating_mul(u64::try_from(count).unwrap_or(0));
    if slept >= BUDGET_US.load(Ordering::Relaxed) {
        return false;
    }
    std::thread::sleep(Duration::from_micros(poll));
    true
}

/// Returns `None` where neither `TOD_WHOLE_BUSY_MS` nor `TOD_WHOLE_BUSY_POLL_US` is set. With
/// `TOD_WHOLE_BUSY_POLL_US` the connection asks again for a busy lock each that many microseconds, until its
/// sleeps sum to `TOD_WHOLE_BUSY_MS` milliseconds, 5,000 where unset. With `TOD_WHOLE_BUSY_MS` alone the
/// connection takes the engine's busy timeout of that many milliseconds.
pub fn records_under_rule(root: &Path) -> Option<SqliteStore> {
    let (busy_ms, poll_us) = (number(BUSY_MS), number(BUSY_POLL_US));
    if busy_ms.is_none() && poll_us.is_none() {
        return None;
    }
    let mut connection = connect(root);
    match poll_us {
        Some(poll_us) => {
            POLL_US.store(poll_us.max(1), Ordering::Relaxed);
            BUDGET_US.store(busy_ms.unwrap_or(5_000) * 1_000, Ordering::Relaxed);
            connection
                .busy_handler(Some(poll))
                .expect("the busy handler is set");
        }
        None => connection
            .busy_timeout(Duration::from_millis(busy_ms.unwrap_or(5_000)))
            .expect("the busy timeout is set"),
    }
    let adopted = SqliteStore::from_connection(connection, Arc::new(system_clock));
    Some(adopted.expect("the store adopts the connection"))
}

pub const SYNC_LOAD: &str = "TOD_WHOLE_SYNC_LOAD";
pub const LOAD_STOP: &str = "load.stop";

/// The role `load` shares the volume with the store: `TOD_WHOLE_SYNC_LOAD` threads each append 4 KiB to a file
/// of their own under `dir` and sync it, until the file `load.stop` stands in `dir`. Beside them the role
/// times 200 such appends with their syncs, 2 ms apart, and prints `load: sync p50_us=<n> p90_us=<n> max_us=<n>`.
pub fn load(dir: &Path) {
    use std::io::{Seek, SeekFrom, Write};
    let threads = number(SYNC_LOAD).unwrap_or(0);
    let stop = dir.join(LOAD_STOP);
    let append_and_sync = |file: &mut std::fs::File, block: &[u8]| {
        file.write_all(block).expect("the load file takes a block");
        file.sync_all().expect("the load file syncs");
    };
    std::thread::scope(|scope| {
        for nth in 0..threads {
            let (stop, path) = (&stop, dir.join(format!("load-{nth}")));
            scope.spawn(move || {
                let mut file = std::fs::File::create(&path).expect("a load file");
                let mut blocks = 0_u64;
                while !stop.exists() {
                    append_and_sync(&mut file, &[b'x'; 4096]);
                    blocks += 1;
                    if blocks.is_multiple_of(2_000) {
                        file.set_len(0).expect("the load file is cut");
                        file.seek(SeekFrom::Start(0))
                            .expect("the load file rewinds");
                    }
                }
            });
        }
        std::thread::sleep(Duration::from_millis(500));
        let mut file = std::fs::File::create(dir.join("load-timed")).expect("the timed file");
        let mut took: Vec<u128> = (0..200)
            .map(|_| {
                let started = Instant::now();
                append_and_sync(&mut file, &[b'y'; 4096]);
                let took = started.elapsed().as_micros();
                std::thread::sleep(Duration::from_millis(2));
                took
            })
            .collect();
        took.sort_unstable();
        println!(
            "load: sync p50_us={} p90_us={} max_us={}",
            took[100], took[180], took[199]
        );
    });
}
