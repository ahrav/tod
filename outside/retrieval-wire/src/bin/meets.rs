//! `meets <directory> <rounds> <hold milliseconds>...` times adapter calls after a separate
//! `rusqlite::Connection` acquires a write lock with `BEGIN IMMEDIATE`. The holder sleeps for the hold time and
//! then runs `ROLLBACK`. The caller waits at least `LEAD` after observing the lock signal.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use rusqlite::{Connection, OpenFlags};
use tod_blob_fs::{Durability, FsBlobStore};
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::intake::{Arrival, Intake};
use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
use tod_core::records::{
    CompartmentId, DeliveryKey, EventKind, Position, ScopeId, Serves, SourceId, Task, TaskId,
    Timestamp,
};
use tod_intake_spool::IntakeSpool;
use tod_store_sqlite::{HostClock, SqliteStore};

const START: u64 = 1_800_000_000_000;
const LEAD: Duration = Duration::from_millis(2);

fn raw(main: &Path) -> Connection {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    Connection::open_with_flags(main, flags).expect("the file opens")
}

fn word<T, E>(found: &Result<T, E>) -> &'static str {
    match found {
        Ok(_) => "Ok",
        Err(_) => "an error",
    }
}

fn behind(
    name: &str,
    hold: u64,
    round: u64,
    holder: Connection,
    call: impl FnOnce() -> &'static str,
) -> Connection {
    let taken = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&taken);
    let thread = std::thread::spawn(move || {
        holder
            .execute_batch("BEGIN IMMEDIATE")
            .expect("the write lock is free");
        seen.store(true, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(hold));
        holder
            .execute_batch("ROLLBACK")
            .expect("the transaction ends");
        (holder, Instant::now())
    });
    while !taken.load(Ordering::SeqCst) {
        std::hint::spin_loop();
    }
    std::thread::sleep(LEAD);
    let began = Instant::now();
    let answer = call();
    let ended = Instant::now();
    let (holder, released) = thread.join().expect("the holding thread ends");
    let wall = ended.duration_since(began).as_micros();
    let late = match ended.checked_duration_since(released) {
        Some(late) => i128::try_from(late.as_micros()).unwrap_or(i128::MAX),
        None => -i128::try_from(released.duration_since(ended).as_micros()).unwrap_or(i128::MAX),
    };
    println!("meets\t{name}\t{hold}\t{round}\t{wall}\t{late}\t{answer}");
    holder
}

fn compartment_file(root: &Path) -> PathBuf {
    let entries = std::fs::read_dir(root).expect("the blob store's directory lists");
    let mut names = entries.filter_map(|entry| Some(entry.ok()?.file_name()));
    let name = names.find(|name| tod_blob_fs::is_compartment_file(name));
    root.join(name.expect("a compartment's file stands"))
}

/// `meets beside <directory> <seconds> <pause milliseconds>` times one blob store handle's puts while a second
/// handle of the same store continuously puts blobs into the same compartment.
fn beside(root: &Path, seconds: u64, pause: u64) {
    let dir = root.join(format!("meets-beside-{}", std::process::id()));
    std::fs::create_dir(&dir).expect("the directory takes a new directory");
    let start = Timestamp::from_millis(START);
    let scope = ScopeId::mint(start, 1).expect("the start lies inside the id range");
    let compartment = CompartmentId::of(scope);
    let paced = FsBlobStore::create(&dir.join("blobs"), Durability::Full).expect("a blob store");
    let ahead = paced.put(compartment, b"ahead of the rounds");
    ahead.expect("a put ahead of the rounds");
    let busy = FsBlobStore::open(&dir.join("blobs")).expect("a second handle opens the store");
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = Arc::clone(&stop);
    let thread = std::thread::spawn(move || {
        let (mut count, mut refused) = (0_u64, 0_u64);
        while !stopped.load(Ordering::SeqCst) {
            let payload = format!("busy {count} {}", "y".repeat(300));
            refused += u64::from(busy.put(compartment, payload.as_bytes()).is_err());
            count += 1;
        }
        (count, refused)
    });
    let began = Instant::now();
    let (mut waits, mut refused) = (Vec::new(), 0_u64);
    while began.elapsed() < Duration::from_secs(seconds) {
        std::thread::sleep(Duration::from_millis(pause));
        let payload = format!("paced {} {}", waits.len(), "x".repeat(300));
        let asked = Instant::now();
        let answer = paced.put(compartment, payload.as_bytes());
        waits.push(u64::try_from(asked.elapsed().as_micros()).unwrap_or(u64::MAX));
        refused += u64::from(answer.is_err());
    }
    stop.store(true, Ordering::SeqCst);
    let (count, busy_refused) = thread.join().expect("the writing thread ends");
    waits.sort_unstable();
    let at = |place: usize| waits.get(place).copied().unwrap_or(0);
    println!(
        "beside\tthe paced handle pauses, milliseconds\tseconds\tputs of the paced handle\tthe put, microseconds: least\tmedian\tmost\tof them ended with an error\tputs of the handle with no pause\tof them ended with an error"
    );
    println!(
        "beside\t{pause}\t{seconds}\t{}\t{}\t{}\t{}\t{refused}\t{count}\t{busy_refused}",
        waits.len(),
        at(0),
        at(waits.len() / 2),
        at(waits.len().saturating_sub(1)),
    );
    drop(paced);
    let _ = std::fs::remove_dir_all(&dir);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let [mode, root, seconds, pause] = args.as_slice()
        && mode == "beside"
    {
        let number = |text: &String, or: u64| text.parse().unwrap_or(or);
        beside(Path::new(root), number(seconds, 20), number(pause, 250));
        return;
    }
    let holds: Vec<u64> = args
        .iter()
        .skip(2)
        .filter_map(|text| text.parse().ok())
        .collect();
    let rounds = args.get(1).and_then(|text| text.parse::<u64>().ok());
    let (Some(root), Some(rounds)) = (args.first(), rounds) else {
        eprintln!("meets <directory> <rounds> <hold milliseconds>...");
        std::process::exit(2);
    };
    let dir = PathBuf::from(root).join(format!("meets-{}", std::process::id()));
    std::fs::create_dir(&dir).expect("the directory takes a new directory");
    let start = Timestamp::from_millis(START);
    let clock: HostClock = Arc::new(|| Timestamp::from_millis(START));
    let source = SourceId::new("meets-source").expect("a valid source");
    let kind = EventKind::new("feed.a").expect("a valid label");
    let arrival = |n: u64| {
        let key = DeliveryKey::new(&format!("k-{n}")).expect("a valid key");
        let payload = format!("event {n}").into_bytes();
        Arrival::new(key, kind.clone(), Vec::new(), payload)
    };

    let spool_dir = dir.join("spool");
    let producer = IntakeSpool::create(&spool_dir, start).expect("the directory takes a spool");
    let reader = IntakeSpool::open(&spool_dir).expect("a second handle opens the spool");
    let total = rounds * holds.len() as u64;
    for n in 0..total + 8 {
        let ahead = producer.append(&source, &arrival(n));
        ahead.expect("an append ahead of the rounds");
    }
    let blobs = FsBlobStore::create(&dir.join("blobs"), Durability::Full).expect("a blob store");
    let scope = ScopeId::mint(start, 1).expect("the start lies inside the id range");
    let compartment = CompartmentId::of(scope);
    let ahead = blobs.put(compartment, b"ahead of the rounds");
    ahead.expect("a put ahead of the rounds");
    let records_dir = dir.join("records");
    let records = SqliteStore::create(&records_dir, clock).expect("a record store");
    let task = |place: u128| {
        let id = TaskId::mint(start, place).expect("the start lies inside the id range");
        Task::new(id, Serves::Goal, scope, CompartmentId::of(scope), start)
    };
    let ahead = records.commit(Transaction::new().put(Record::Task(task(1)), Expect::Absent));
    ahead.expect("a commit ahead of the rounds");

    let mut spool_lock = raw(&spool_dir.join(tod_intake_spool::FILE_NAME));
    let mut blob_lock = raw(&compartment_file(&dir.join("blobs")));
    let mut record_lock = raw(&records_dir.join(tod_store_sqlite::FILE_NAME));
    println!(
        "meets\tthe call\tthe lock is held, milliseconds\tround\tthe call, microseconds\tthe call's return behind the lock's release, microseconds\tanswer"
    );
    let mut n = total + 8;
    for hold in holds {
        for round in 0..rounds {
            n += 1;
            let next = arrival(n);
            spool_lock = behind("the spool's append", hold, round, spool_lock, || {
                word(&producer.append(&source, &next))
            });
            let acked = reader.acked(&source);
            let acked = acked.expect("the acknowledged position reads");
            spool_lock = behind("the spool's read", hold, round, spool_lock, || {
                word(&reader.read(&source, acked, 8))
            });
            let through = Position::new(acked.get() + 1).expect("a position above 0");
            spool_lock = behind("the spool's ack", hold, round, spool_lock, || {
                word(&reader.ack(&source, through))
            });
            let payload = format!("payload {n} {}", "x".repeat(300));
            blob_lock = behind("the blob store's put", hold, round, blob_lock, || {
                word(&blobs.put(compartment, payload.as_bytes()))
            });
            let row = Record::Task(task(u128::from(n) + 16));
            record_lock = behind(
                "the record store's commit",
                hold,
                round,
                record_lock,
                || word(&records.commit(Transaction::new().put(row, Expect::Absent))),
            );
        }
    }
    drop((producer, reader, blobs, records));
    drop((spool_lock, blob_lock, record_lock));
    let _ = std::fs::remove_dir_all(&dir);
}
