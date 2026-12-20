use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
use tod_core::records::{
    CompartmentId, DeliveryKey, EventKind, ScopeId, Serves, SourceId, Task, TaskId, Timestamp,
};
use tod_intake_spool::IntakeSpool;
use tod_store_sqlite::{HostClock, SqliteStore};

const START: u64 = 1_800_000_000_000;

#[derive(Debug, Clone, Copy, Default)]
struct Device {
    writes: u64,
}

fn device(name: &str) -> Device {
    let text = std::fs::read_to_string(format!("/sys/block/{name}/stat")).unwrap_or_default();
    let cells: Vec<u64> = text
        .split_whitespace()
        .filter_map(|cell| cell.parse().ok())
        .collect();
    Device {
        writes: cells.get(4).copied().unwrap_or(0),
    }
}

fn length(path: &Path) -> u64 {
    std::fs::metadata(path).map_or(0, |found| found.len())
}

fn at(sorted: &[u64], share: usize) -> u64 {
    sorted.get(sorted.len() * share / 100).copied().unwrap_or(0)
}

/// `Open` specifies the store handle policy at intervals of `every` writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Open {
    /// One handle serves the whole run.
    Never,
    /// The run opens and drops a second handle while the working handle stays open.
    Beside,
    /// The run drops the working handle and opens the store again.
    Again,
    /// The run drops the working handle and reopens the store twice before the next write.
    Twice,
}

struct Row {
    micros: u64,
    grew: bool,
    writes: u64,
}

#[derive(Default)]
struct Run {
    rows: Vec<Row>,
    opens: Vec<u64>,
    closes: Vec<u64>,
    seconds: Vec<u64>,
    whole: u64,
}

fn micros(began: Instant) -> u64 {
    u64::try_from(began.elapsed().as_micros()).unwrap_or(u64::MAX)
}

impl Run {
    fn write(&mut self, log: &Path, name: &str, act: impl FnOnce() -> bool) {
        let (ahead, before) = (length(log), device(name));
        let began = Instant::now();
        let done = act();
        let micros = micros(began);
        let (behind, after) = (length(log), device(name));
        assert!(done, "the write is taken");
        self.rows.push(Row {
            micros,
            grew: behind > ahead,
            writes: after.writes - before.writes,
        });
    }

    fn part(&self, grew: bool) -> String {
        let rows = || self.rows.iter().filter(|row| row.grew == grew);
        let mut micros: Vec<u64> = rows().map(|row| row.micros).collect();
        micros.sort_unstable();
        let writes: u64 = rows().map(|row| row.writes).sum();
        format!(
            "{}\t{}\t{}\t{}\t{writes}",
            micros.len(),
            at(&micros, 10),
            at(&micros, 50),
            at(&micros, 90),
        )
    }

    fn print(&self, what: &str, open: Open, every: u64) {
        let middle = |times: &[u64]| {
            let mut sorted = times.to_vec();
            sorted.sort_unstable();
            format!("{}\t{}", sorted.len(), at(&sorted, 50))
        };
        let seconds = self.whole as f64 / 1_000_000.0;
        println!(
            "kept\t{what}\t{open:?}\t{every}\t{}\t{:.1}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            self.rows.len(),
            self.rows.len() as f64 / seconds,
            self.part(true),
            self.part(false),
            middle(&self.opens),
            middle(&self.closes),
            middle(&self.seconds),
            self.rows.iter().map(|row| row.micros).sum::<u64>(),
            self.opens.iter().sum::<u64>(),
            self.rows.iter().map(|row| row.micros).max().unwrap_or(0),
        );
    }
}

fn clock() -> HostClock {
    Arc::new(|| Timestamp::from_millis(START))
}

fn sidecar(main: &Path) -> PathBuf {
    let mut name = main.as_os_str().to_owned();
    name.push("-wal");
    name.into()
}

fn store(dir: &Path, count: u64, name: &str, open: Open, every: u64) -> Run {
    let log = sidecar(&dir.join(tod_store_sqlite::FILE_NAME));
    let start = Timestamp::from_millis(START);
    let scope = ScopeId::mint(start, 1).expect("the start lies inside the id range");
    let mut run = Run::default();
    let began = Instant::now();
    let mut handle = Some(SqliteStore::create(dir, clock()).expect("the directory takes a store"));
    for n in 0..count {
        if every > 0 && n > 0 && n % every == 0 {
            if open == Open::Again || open == Open::Twice {
                let closing = Instant::now();
                drop(handle.take());
                run.closes.push(micros(closing));
            }
            let opening = Instant::now();
            let mut opened = SqliteStore::open(dir, clock()).expect("the store opens");
            run.opens.push(micros(opening));
            if open == Open::Twice {
                drop(opened);
                let opening = Instant::now();
                opened = SqliteStore::open(dir, clock()).expect("the store opens a second time");
                run.seconds.push(micros(opening));
            }
            match open {
                Open::Again | Open::Twice => handle = Some(opened),
                Open::Beside | Open::Never => drop(opened),
            }
        }
        let task = TaskId::mint(start, 0x1000 + u128::from(n));
        let task = task.expect("the start lies inside the id range");
        let row = Task::new(task, Serves::Goal, scope, CompartmentId::of(scope), start);
        let put = Transaction::new().put(Record::Task(row), Expect::Absent);
        let working = handle.as_ref().expect("a handle stands");
        run.write(&log, name, || working.commit(put).is_ok());
    }
    run.whole = micros(began);
    run
}

fn spool(dir: &Path, count: u64, name: &str, open: Open, every: u64) -> Run {
    let log = sidecar(&dir.join(tod_intake_spool::FILE_NAME));
    let start = Timestamp::from_millis(START);
    let source = SourceId::new("kept-source").expect("a valid source");
    let kind = EventKind::new("feed.a").expect("a valid label");
    let mut run = Run::default();
    let began = Instant::now();
    let mut handle = Some(IntakeSpool::create(dir, start).expect("the directory takes a spool"));
    for n in 0..count {
        if every > 0 && n > 0 && n % every == 0 && (open == Open::Again || open == Open::Twice) {
            let closing = Instant::now();
            drop(handle.take());
            run.closes.push(micros(closing));
            let opening = Instant::now();
            handle = Some(IntakeSpool::open(dir).expect("the spool opens"));
            run.opens.push(micros(opening));
            if open == Open::Twice {
                drop(handle.take());
                let opening = Instant::now();
                handle = Some(IntakeSpool::open(dir).expect("the spool opens a second time"));
                run.seconds.push(micros(opening));
            }
        }
        let key = DeliveryKey::new(&format!("k-{n}")).expect("a valid key");
        let payload = format!("event {n}").into_bytes();
        let arrival = Arrival::new(key, kind.clone(), Vec::new(), payload);
        let working = handle.as_ref().expect("a handle stands");
        run.write(&log, name, || working.append(&source, &arrival).is_ok());
    }
    run.whole = micros(began);
    run
}

/// `left` opens the store or spool at `dir`, or creates it there, makes `count` writes and ends the process
/// with the handle open, so the log stays as the writes left it.
fn left(what: &str, dir: &Path, count: u64) {
    let start = Timestamp::from_millis(START);
    let made = !dir.exists();
    let base = u128::from(std::process::id()) << 32;
    let opening = Instant::now();
    if what == "left-spool" {
        let handle = match made {
            true => IntakeSpool::create(dir, start).expect("the directory takes a spool"),
            false => IntakeSpool::open(dir).expect("the spool opens"),
        };
        let opened = micros(opening);
        let source = SourceId::new("kept-source").expect("a valid source");
        let kind = EventKind::new("feed.a").expect("a valid label");
        for n in 0..count {
            let key = DeliveryKey::new(&format!("k-{base}-{n}")).expect("a valid key");
            let arrival = Arrival::new(key, kind.clone(), Vec::new(), b"event".to_vec());
            handle
                .append(&source, &arrival)
                .expect("the append is taken");
        }
        println!("left\t{what}\tmade {made}\topen {opened}\twrites {count}");
        std::mem::forget(handle);
    } else {
        let handle = match made {
            true => SqliteStore::create(dir, clock()).expect("the directory takes a store"),
            false => SqliteStore::open(dir, clock()).expect("the store opens"),
        };
        let opened = micros(opening);
        let scope = ScopeId::mint(start, 1).expect("the start lies inside the id range");
        for n in 0..count {
            let task = TaskId::mint(start, base + u128::from(n));
            let task = task.expect("the start lies inside the id range");
            let row = Task::new(task, Serves::Goal, scope, CompartmentId::of(scope), start);
            let put = Transaction::new().put(Record::Task(row), Expect::Absent);
            handle.commit(put).expect("the commit is taken");
        }
        println!("left\t{what}\tmade {made}\topen {opened}\twrites {count}");
        std::mem::forget(handle);
    }
    std::process::exit(0);
}

fn left_blob(dir: &Path, count: u64) {
    use tod_blob_fs::{Durability, FsBlobStore};
    use tod_core::ports::blob_store::BlobStore;

    let start = Timestamp::from_millis(START);
    let made = !dir.exists();
    let opening = Instant::now();
    let handle = match made {
        true => {
            FsBlobStore::create(dir, Durability::Full).expect("the directory takes a blob store")
        }
        false => FsBlobStore::open(dir).expect("the blob store opens"),
    };
    let opened = micros(opening);
    let scope = ScopeId::mint(start, 1).expect("the start lies inside the id range");
    let compartment = CompartmentId::of(scope);
    let first = Instant::now();
    for n in 0..count {
        let payload = format!("payload {}-{n} {}", std::process::id(), "x".repeat(300));
        handle
            .put(compartment, payload.as_bytes())
            .expect("the put is taken");
        if n == 0 {
            println!("left\tleft-blob\tfirst put {}", micros(first));
        }
    }
    println!("left\tleft-blob\tmade {made}\topen {opened}\twrites {count}");
    std::mem::forget(handle);
    std::process::exit(0);
}

/// `root` makes a record store and a blob store under `dir` and closes both.
fn root(dir: &Path) {
    use std::os::unix::fs::DirBuilderExt;
    use tod_blob_fs::{Durability, FsBlobStore};

    let made = std::fs::DirBuilder::new().mode(0o700).create(dir);
    made.expect("the directory is made");
    let records = SqliteStore::create(&dir.join("records"), clock()).expect("a record store");
    let blobs = FsBlobStore::create(&dir.join("blobs"), Durability::Full).expect("a blob store");
    drop((records, blobs));
    println!("root\t{}", dir.display());
    std::process::exit(0);
}

/// `reading` times the statement that a handle runs behind a commit once its log's file stands at the
/// threshold's length: `PRAGMA main.wal_checkpoint(NOOP)`, on a log that holds one commit's frames.
fn reading(dir: &Path, count: u64) {
    let made = std::fs::create_dir_all(dir);
    made.expect("the directory is made");
    let file = dir.join(format!("reading-{}.db", std::process::id()));
    let connection = rusqlite::Connection::open(&file).expect("the file opens");
    let set = "PRAGMA journal_mode = WAL; PRAGMA synchronous = FULL; PRAGMA wal_autocheckpoint = 0;
        CREATE TABLE cell (key INTEGER PRIMARY KEY, body BLOB); INSERT INTO cell VALUES (1, x'00');";
    connection
        .execute_batch(set)
        .expect("the log holds one commit");
    let row = |connection: &rusqlite::Connection| {
        connection
            .query_row("PRAGMA main.wal_checkpoint(NOOP)", [], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            })
            .expect("the reading answers")
    };
    let first = row(&connection);
    let began = Instant::now();
    for _ in 0..count {
        row(&connection);
    }
    let nanos = began.elapsed().as_nanos() / u128::from(count.max(1));
    println!("reading\tanswer {first:?}\treadings {count}\tnanoseconds a reading {nanos}");
    drop(connection);
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", file.display()));
    }
    std::process::exit(0);
}

fn main() {
    let mut args = std::env::args().skip(1);
    let what = args.next().unwrap_or_default();
    let root = PathBuf::from(args.next().unwrap_or_default());
    let mut number = || args.next().and_then(|text| text.parse::<u64>().ok());
    let count = number().unwrap_or(3000);
    let every = number().unwrap_or(0);
    let open = match args.next().as_deref() {
        Some("beside") => Open::Beside,
        Some("again") => Open::Again,
        Some("twice") => Open::Twice,
        _ => Open::Never,
    };
    let name = args.next().unwrap_or_else(|| "none".to_owned());
    if what == "left-store" || what == "left-spool" {
        left(&what, &root, count);
    }
    if what == "left-blob" {
        left_blob(&root, count);
    }
    if what == "root" {
        self::root(&root);
    }
    if what == "reading" {
        reading(&root, count);
    }
    let spooled = what == "spool";
    if !root.is_dir() || !(spooled || what == "store") || (spooled && open == Open::Beside) {
        eprintln!(
            "kept store|spool <directory> <writes> <an open every so many writes, 0 for none> <never|beside|again|twice> <block device name>\nkept left-store|left-spool|left-blob <the store's own directory> <writes>\nkept root <a directory to make>\nkept reading <directory> <readings>"
        );
        std::process::exit(2);
    }
    let dir = root.join(format!("kept-{what}-{}", std::process::id()));
    let run = match spooled {
        true => spool(&dir, count, &name, open, every),
        false => store(&dir, count, &name, open, every),
    };
    println!(
        "kept\twhat\topen\tevery\twrites\twrites a second\tlengthen: count\ttenth\tmedian\tninetieth\tdevice writes\tinside: count\ttenth\tmedian\tninetieth\tdevice writes\topens\topen median\tcloses\tclose median\tsecond opens\tsecond open median\twrite microseconds\topen microseconds\tgreatest write"
    );
    run.print(&what, open, every);
    let _ = std::fs::remove_dir_all(&dir);
}
