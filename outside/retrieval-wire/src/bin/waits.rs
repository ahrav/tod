//! `waits` measures a record store commit that waits behind a held write lock.
//!
//! `waits <directory> <waiters> <hold milliseconds> <rounds> open` creates a store, opens one `SqliteStore`
//! handle per waiter with `SqliteStore::open`, and in each round holds the write lock on a separate
//! `rusqlite::Connection` with `BEGIN IMMEDIATE` for the hold time while every waiter runs one `commit`.
//! `waits ... adopt <timeout milliseconds> <commits before the rounds>` gives each waiter a handle from
//! `SqliteStore::from_connection` on a connection whose `busy_timeout` is set to the given value. A trailing `own`
//! sets `PRAGMA wal_autocheckpoint = 0` on that connection before adoption.
//! Each printed row holds the round, the waiter, the commit's wall time, the thread's CPU time from
//! `/proc/thread-self/schedstat`, its voluntary context switches from `/proc/thread-self/status` and the
//! commit's answer.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Barrier};
use std::time::{Duration, Instant};

use rusqlite::{Connection, OpenFlags};
use tod_core::ports::record_store::{CommitError, Expect, Record, RecordStore, Transaction};
use tod_core::records::{CompartmentId, ScopeId, Serves, Task, TaskId, Timestamp};
use tod_store_sqlite::{FILE_NAME, HostClock, SqliteStore};

const START: u64 = 1_800_000_000_000;

fn clock() -> HostClock {
    Arc::new(|| Timestamp::from_millis(START))
}

fn micros(began: Instant) -> u64 {
    u64::try_from(began.elapsed().as_micros()).unwrap_or(u64::MAX)
}

fn on_cpu() -> u64 {
    let text = std::fs::read_to_string("/proc/thread-self/schedstat").unwrap_or_default();
    let first = text.split_whitespace().next();
    first.and_then(|cell| cell.parse().ok()).unwrap_or(0)
}

fn switches() -> u64 {
    let text = std::fs::read_to_string("/proc/thread-self/status").unwrap_or_default();
    let line = text
        .lines()
        .find_map(|line| line.strip_prefix("voluntary_ctxt_switches:"));
    line.and_then(|cell| cell.trim().parse().ok()).unwrap_or(0)
}

fn raw(main: &Path) -> Connection {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    Connection::open_with_flags(main, flags).expect("the store file opens")
}

fn put(store: &SqliteStore, place: u128) -> Result<(), CommitError> {
    let start = Timestamp::from_millis(START);
    let scope = ScopeId::mint(start, 1).expect("the start lies inside the id range");
    let task = TaskId::mint(start, place).expect("the start lies inside the id range");
    let row = Task::new(task, Serves::Goal, scope, CompartmentId::of(scope), start);
    store.commit(Transaction::new().put(Record::Task(row), Expect::Absent))
}

fn answer(found: &Result<(), CommitError>) -> &'static str {
    match found {
        Ok(()) => "Ok",
        Err(CommitError::Unavailable) => "Unavailable",
        Err(_) => "another error",
    }
}

struct Cell {
    wall: u64,
    cpu: u64,
    switches: u64,
    answer: &'static str,
}

fn round(
    stores: &[Arc<SqliteStore>],
    holder: &Connection,
    hold: Duration,
    base: u128,
) -> Vec<Cell> {
    holder
        .execute_batch("BEGIN IMMEDIATE")
        .expect("the holder takes the write lock");
    let gate = Arc::new(Barrier::new(stores.len() + 1));
    let threads: Vec<_> = stores
        .iter()
        .enumerate()
        .map(|(at, store)| {
            let (store, gate) = (Arc::clone(store), Arc::clone(&gate));
            std::thread::spawn(move || {
                gate.wait();
                let (cpu, turned, began) = (on_cpu(), switches(), Instant::now());
                let found = put(&store, base + at as u128);
                Cell {
                    wall: micros(began),
                    cpu: (on_cpu() - cpu) / 1_000,
                    switches: switches() - turned,
                    answer: answer(&found),
                }
            })
        })
        .collect();
    gate.wait();
    std::thread::sleep(hold);
    holder
        .execute_batch("ROLLBACK")
        .expect("the holder frees the write lock");
    let join = |thread: std::thread::JoinHandle<Cell>| thread.join().expect("a waiter ends");
    threads.into_iter().map(join).collect()
}

fn handle(main: &Path, dir: &Path, adopt: Option<u64>, own: bool) -> SqliteStore {
    match adopt {
        None => SqliteStore::open(dir, clock()).expect("the store opens"),
        Some(millis) => {
            let connection = raw(main);
            connection
                .busy_timeout(Duration::from_millis(millis))
                .expect("the caller's busy timeout");
            if own {
                connection
                    .execute_batch("PRAGMA wal_autocheckpoint = 0")
                    .expect("the automatic checkpoint is turned off");
            }
            SqliteStore::from_connection(connection, clock()).expect("the connection is adopted")
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let number = |at: usize| args.get(at).and_then(|text| text.parse::<u64>().ok());
    let (Some(waiters), Some(hold), Some(rounds)) = (number(1), number(2), number(3)) else {
        eprintln!(
            "waits <directory> <waiters> <hold milliseconds> <rounds> open\nwaits <directory> <waiters> <hold milliseconds> <rounds> adopt <timeout milliseconds> <commits before the rounds> [own]"
        );
        std::process::exit(2);
    };
    let adopt = (args.get(4).map(String::as_str) == Some("adopt")).then(|| number(5).unwrap_or(0));
    let before = number(6).unwrap_or(0);
    let own = args.get(7).map(String::as_str) == Some("own");
    let dir = PathBuf::from(&args[0]).join(format!("waits-{}", std::process::id()));
    drop(SqliteStore::create(&dir, clock()).expect("the directory takes a store"));
    let main = dir.join(FILE_NAME);
    let stores: Vec<Arc<SqliteStore>> = (0..waiters)
        .map(|_| Arc::new(handle(&main, &dir, adopt, own)))
        .collect();
    for (at, store) in stores.iter().enumerate() {
        for n in 0..before {
            let place = 0x1_0000_0000 + ((at as u128) << 20) + u128::from(n);
            put(store, place).expect("a commit ahead of the rounds");
        }
    }
    let holder = raw(&main);
    println!(
        "waits\tround\twaiter\twall microseconds\tcpu microseconds\tvoluntary switches\tanswer"
    );
    for n in 0..rounds {
        let cells = round(
            &stores,
            &holder,
            Duration::from_millis(hold),
            u128::from(n) << 8,
        );
        for (at, cell) in cells.iter().enumerate() {
            println!(
                "waits\t{n}\t{at}\t{}\t{}\t{}\t{}",
                cell.wall, cell.cpu, cell.switches, cell.answer
            );
        }
    }
    drop((stores, holder));
    let _ = std::fs::remove_dir_all(&dir);
}
