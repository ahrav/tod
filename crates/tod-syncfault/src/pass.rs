use std::fs::OpenOptions;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use tod_blob_fs::{Durability, FsBlobStore};
use tod_core::port_error::PortErrorKind;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::intake::{Arrival, Intake};
use tod_core::ports::record_store::{CommitError, Expect, Record, RecordStore, Transaction};
use tod_core::records::{
    CompartmentId, ContentHash, DeliveryKey, EventKind, Note, NoteId, Position, ScopeId, SourceId,
    Subject, SubjectId, SubjectKind, Timestamp,
};
use tod_intake_spool::IntakeSpool;
use tod_store_sqlite::SqliteStore;

const AT: u64 = 1_700_000_000_000;

fn scope() -> ScopeId {
    ScopeId::mint(Timestamp::from_millis(AT), 1).expect("an id time inside the id range")
}

fn subject(draw: u128) -> Record {
    let at = Timestamp::from_millis(AT);
    let id = SubjectId::mint(at, draw).expect("an id time inside the id range");
    let kind = SubjectKind::new("finding").expect("a valid label");
    let scope = scope();
    Record::Subject(Subject::new(id, kind, scope, CompartmentId::of(scope), at))
}

fn payload(n: u64) -> Vec<u8> {
    sized(n, 3_000)
}

fn large(draw: u128) -> Record {
    let at = Timestamp::from_millis(AT);
    let id = NoteId::mint(at, draw).expect("an id time inside the id range");
    let member = SubjectId::mint(at, draw).expect("an id time inside the id range");
    let scope = scope();
    let body = ContentHash::of(b"large");
    let mut note = Note::new(id, body, scope, CompartmentId::of(scope), at);
    note.subjects = vec![member; 48_000];
    Record::Note(note)
}

fn refused(store: &SqliteStore, from: u64) -> Result<&'static str, String> {
    let count = std::env::var("PASS_LARGE").ok();
    let count: u64 = count.and_then(|text| text.parse().ok()).unwrap_or(4);
    let mut puts = Transaction::new();
    for at in 0..count {
        let draw = 1_000_000 + u128::from(from) * 100 + u128::from(at);
        puts = puts.put(large(draw), Expect::Absent);
    }
    let commit = std::env::var_os("PASS_COMMIT").is_some();
    let last = if commit {
        subject(9_000_000 + u128::from(from))
    } else {
        subject(1)
    };
    match store.commit(puts.put(last, Expect::Absent)) {
        Err(CommitError::Conflict(_)) if !commit => Ok("CONFLICT"),
        Ok(()) if commit => Ok("COMMITTED"),
        other => Err(format!("{other:?}")),
    }
}

const ENGINE_LENGTH_LIMIT: usize = 1_000_000_000;
const BOUND_PAYLOAD_WHOSE_ROW_PASSES_THE_LIMIT: usize = ENGINE_LENGTH_LIMIT - 10;

/// When `length >= 8`, the payload's first eight bytes hold `seed`, so distinct seeds give distinct payloads.
fn sized(seed: u64, length: usize) -> Vec<u8> {
    let turn = usize::try_from(seed).unwrap_or(0);
    let mut bytes: Vec<u8> = (0..length)
        .map(|at| ((at * 31 + turn * 7) % 251) as u8)
        .collect();
    for (byte, stamp) in bytes.iter_mut().zip(seed.to_le_bytes()) {
        *byte = stamp;
    }
    bytes
}

fn sized_by(name: &str, default: usize) -> usize {
    let given = std::env::var(name).ok();
    given.and_then(|text| text.parse().ok()).unwrap_or(default)
}

fn refused_batch(store: &FsBlobStore, from: u64) -> Result<&'static str, String> {
    let count = sized_by("PASS_LARGE", 4) as u64;
    let size = sized_by("PASS_SIZE", 768_000);
    let last = sized_by("PASS_LAST", BOUND_PAYLOAD_WHOSE_ROW_PASSES_THE_LIMIT);
    let commit = std::env::var_os("PASS_COMMIT").is_some();
    let mut payloads: Vec<Vec<u8>> = (0..count)
        .map(|at| sized(1_000_000 + from * 100 + at, size))
        .collect();
    if !commit {
        payloads.push(vec![0x5a; last]);
    }
    let batch: Vec<&[u8]> = payloads.iter().map(Vec::as_slice).collect();
    match store.put_batch(CompartmentId::of(scope()), &batch) {
        Err(error) if !commit && error.kind() == PortErrorKind::Refused => match store.fault() {
            None => Ok("REFUSED"),
            Some(fault) => Err(format!("{error:?}, quarantined by {fault:?}")),
        },
        Ok(_) if commit => Ok("COMMITTED"),
        other => Err(format!("{other:?}")),
    }
}

fn step(word: &str) {
    if let Some(path) = std::env::var_os("SYNCFAULT_STEP") {
        std::fs::write(path, word).expect("write the step");
    }
}

fn wait(gate: Option<PathBuf>) {
    let Some(gate) = gate else {
        return;
    };
    let mut reached = gate.clone().into_os_string();
    reached.push(".reached");
    std::fs::write(reached, b"").expect("write the gate's file");
    while !gate.exists() {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

fn sync_the_logs(dir: &Path) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            sync_the_logs(&path);
        } else if path.to_string_lossy().ends_with("-wal") {
            let log = std::fs::File::open(&path).expect("open a log");
            log.sync_data().expect("sync a log");
        }
    }
}

enum Held {
    Records(SqliteStore),
    Blobs(FsBlobStore),
    Spool(IntakeSpool),
}

fn held(store: &str, dir: &Path) -> Result<Held, String> {
    let text = |error: &dyn std::fmt::Debug| format!("{error:?}");
    if store == "records" {
        let (path, clock) = (
            dir.join("records"),
            Arc::new(tod_store_sqlite::system_clock),
        );
        let found = if path.exists() {
            SqliteStore::open(&path, clock)
        } else {
            SqliteStore::create(&path, clock)
        };
        let found = found.map_err(|error| text(&error))?;
        match found.fault() {
            Some(fault) => Err(text(&fault)),
            None => Ok(Held::Records(found)),
        }
    } else if store == "spool" {
        let path = dir.join("spool");
        let found = if path.exists() {
            IntakeSpool::open(&path)
        } else {
            IntakeSpool::create(&path, Timestamp::from_millis(AT))
        };
        found.map(Held::Spool).map_err(|error| text(&error))
    } else {
        let path = dir.join("blobs");
        let found = if path.exists() {
            FsBlobStore::open(&path)
        } else {
            FsBlobStore::create(&path, Durability::Full)
        };
        found.map(Held::Blobs).map_err(|error| text(&error))
    }
}

impl Held {
    fn put(&self, n: u64) -> Result<(), String> {
        match self {
            Self::Records(store) => {
                let put = Transaction::new().put(subject(u128::from(n) + 1), Expect::Absent);
                store.commit(put).map_err(|error| format!("{error:?}"))
            }
            Self::Blobs(store) => {
                let put = store.put(CompartmentId::of(scope()), &payload(n));
                put.map(|_| ()).map_err(|error| format!("{error:?}"))
            }
            Self::Spool(store) => {
                let put = store.append(&feed(), &arrival(n));
                put.map(|_| ()).map_err(|error| format!("{error:?}"))
            }
        }
    }

    fn present(&self, n: u64) -> bool {
        match self {
            Self::Records(store) => {
                let record = subject(u128::from(n) + 1);
                matches!(store.get(&record.key()), Ok(Some(held)) if *held.record() == record)
            }
            Self::Blobs(store) => {
                let bytes = payload(n);
                let found = store.get(CompartmentId::of(scope()), &ContentHash::of(&bytes));
                matches!(found, Ok(Some(stored)) if stored == bytes)
            }
            Self::Spool(store) => {
                let expected = arrival(n);
                let read = store.read(&feed(), Position::START, usize::MAX);
                read.is_ok_and(|batch| batch.arrivals().contains(&expected))
            }
        }
    }
}

fn arrival(n: u64) -> Arrival {
    let kind = EventKind::new("note").expect("a valid kind");
    let body = sized(n, sized_by("PASS_BODY", 3_000));
    Arrival::new(delivery(n), kind, Vec::new(), body)
}

fn feed() -> SourceId {
    SourceId::new("feed").expect("a valid source")
}

fn delivery(n: u64) -> DeliveryKey {
    DeliveryKey::new(&format!("p{n}")).expect("a valid key")
}

fn line(log: &Path, text: &str) {
    let file = OpenOptions::new().append(true).create(true).open(log);
    let mut file = file.expect("open the log");
    let text = text.replace('\n', " ");
    file.write_all(format!("{text}\n").as_bytes())
        .expect("write a line of the log");
}

fn acknowledged(log: &Path) -> Vec<u64> {
    let text = std::fs::read_to_string(log).unwrap_or_default();
    let puts = text.lines().filter_map(|line| {
        let fields: Vec<&str> = line.split('\t').collect();
        match fields.as_slice() {
            ["C", n, "OK"] => n.parse().ok(),
            _ => None,
        }
    });
    puts.collect()
}

fn mark(word: &str) {
    let Some(program) = std::env::var_os("PASS_MARK") else {
        return;
    };
    let ran = std::process::Command::new(program).arg(word).status();
    assert!(ran.is_ok_and(|status| status.success()), "PASS_MARK ran");
}

fn spare() -> u64 {
    let spare = std::env::var("PASS_ON").ok();
    spare.and_then(|text| text.parse().ok()).unwrap_or(0)
}

fn puts(store: &Held, log: &Path, from: u64, count: u64, spare: u64) -> bool {
    let mut failed = 0;
    for n in from..from + count {
        match store.put(n) {
            Ok(()) => {
                line(log, &format!("C\t{n}\tOK"));
                mark(&format!("ack-{n}"));
            }
            Err(error) => {
                line(log, &format!("C\t{n}\tERR\t{error}"));
                failed += 1;
                if failed > spare {
                    return false;
                }
            }
        }
    }
    failed == 0
}

fn next(log: &Path) -> u64 {
    let base = std::env::var("PASS_BASE").ok();
    let base = base.and_then(|text| text.parse().ok()).unwrap_or(0);
    numbered(log).map_or(base, |last| (last + 1).max(base))
}

/// For zero-based `u64` call index `n`, the clock returns `base + n * stride` milliseconds, capped at `u64::MAX`.
fn stepping(base: u64, stride: u64) -> tod_store_sqlite::HostClock {
    let calls = AtomicU64::new(0);
    Arc::new(move || {
        let n = calls.fetch_add(1, Ordering::SeqCst);
        Timestamp::from_millis(base.saturating_add(n.saturating_mul(stride)))
    })
}

fn records_on(dir: &Path, clock: tod_store_sqlite::HostClock) -> Result<SqliteStore, String> {
    let path = dir.join("records");
    let found = if path.exists() {
        SqliteStore::open(&path, clock)
    } else {
        SqliteStore::create(&path, clock)
    };
    let found = found.map_err(|error| format!("{error:?}"))?;
    match found.fault() {
        Some(fault) => Err(format!("{fault:?}")),
        None => Ok(found),
    }
}

/// `timed` logs `T\tn\tREADING` when `store.now()` succeeds and `C\tn\tOK` when the corresponding subject commit
/// succeeds.
fn timed(dir: &Path, log: &Path, count: u64, clock: tod_store_sqlite::HostClock) -> ExitCode {
    let from = next(log);
    let store = match records_on(dir, clock) {
        Ok(store) => store,
        Err(error) => {
            line(log, &format!("O\tERR\t{error}"));
            return ExitCode::FAILURE;
        }
    };
    line(log, "O\tOK");
    for n in from..from + count {
        let at = match store.now() {
            Ok(at) => at.as_millis(),
            Err(error) => {
                line(log, &format!("T\t{n}\tERR\t{error:?}"));
                return ExitCode::FAILURE;
            }
        };
        line(log, &format!("T\t{n}\t{at}"));
        let put = Transaction::new().put(subject(u128::from(n) + 1), Expect::Absent);
        let began = std::time::Instant::now();
        let committed = store.commit(put);
        let spent = began.elapsed().as_micros();
        if let Err(error) = committed {
            line(log, &format!("C\t{n}\tERR\t{error:?}"));
            return ExitCode::FAILURE;
        }
        line(log, &format!("C\t{n}\tOK"));
        line(log, &format!("D\t{n}\t{spent}"));
    }
    ExitCode::SUCCESS
}

fn timed_check(dir: &Path, log: &Path) -> ExitCode {
    let store = match records_on(dir, stepping(0, 0)) {
        Ok(store) => store,
        Err(error) => {
            println!("OPEN\tERR\t{error}");
            return ExitCode::FAILURE;
        }
    };
    let first = match store.now() {
        Ok(at) => at.as_millis(),
        Err(error) => {
            println!("NOW\tERR\t{error:?}");
            return ExitCode::FAILURE;
        }
    };
    let held = Held::Records(store);
    let text = std::fs::read_to_string(log).unwrap_or_default();
    let mut readings = std::collections::BTreeMap::new();
    let (mut stored, mut acked, mut absent) = (0, 0, 0);
    for fields in text
        .lines()
        .map(|line| line.split('\t').collect::<Vec<_>>())
    {
        let number = fields.get(1).and_then(|n| n.parse::<u64>().ok());
        match (fields.as_slice(), number) {
            (["T", _, at], Some(n)) => {
                let at: u64 = at.parse().unwrap_or(0);
                readings.insert(n, at);
                if held.present(n) {
                    stored = stored.max(at);
                }
            }
            (["C", _, "OK"], Some(n)) => {
                acked = acked.max(readings.get(&n).copied().unwrap_or(0));
                absent += u64::from(!held.present(n));
            }
            _ => {}
        }
    }
    let under = first < stored;
    println!(
        "CLOCK\tfirst={first}\tstored={stored}\tacked={acked}\tunder={under}\tabsent={absent}"
    );
    ExitCode::SUCCESS
}

pub fn run(args: &[&str]) -> ExitCode {
    match args {
        ["puts", store, dir, log, count] => {
            let (dir, log) = (PathBuf::from(dir), PathBuf::from(log));
            let count: u64 = count.parse().expect("a count");
            let from = next(&log);
            let store = match held(store, &dir) {
                Ok(store) => store,
                Err(error) => {
                    line(&log, &format!("O\tERR\t{error}"));
                    std::process::exit(1);
                }
            };
            line(&log, "O\tOK");
            mark("opened");
            if let Some(peek) = std::env::var_os("PASS_PEEK").map(PathBuf::from) {
                let reads = |label: &str| {
                    let acked = acknowledged(&log);
                    let absent = acked.iter().filter(|&&n| !store.present(n));
                    line(&log, &format!("R\t{label}\tabsent={}", absent.count()));
                };
                reads("first");
                let mut reached = peek.clone().into_os_string();
                reached.push(".reached");
                std::fs::write(reached, b"").expect("write the peek's file");
                while !peek.exists() {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                reads("second");
            }
            let gate = std::env::var_os("PASS_WAIT").map(PathBuf::from);
            let ahead = u64::from(gate.is_some()).min(count);
            let mut done = puts(&store, &log, from, ahead, spare());
            if let Some(gate) = gate.filter(|_| done) {
                let mut reached = gate.clone().into_os_string();
                reached.push(".reached");
                std::fs::write(reached, b"").expect("write the gate's file");
                while !gate.exists() {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
            }
            done = done && puts(&store, &log, from + ahead, count - ahead, spare());
            wait(std::env::var_os("PASS_LINGER").map(PathBuf::from));
            std::process::exit(i32::from(!done))
        }
        [verb @ ("spill" | "batch"), dir, log, ahead, behind] => {
            let (dir, log) = (PathBuf::from(dir), PathBuf::from(log));
            let ahead: u64 = ahead.parse().expect("a count");
            let behind: u64 = behind.parse().expect("a count");
            let from = next(&log);
            step("ahead");
            let name = if *verb == "spill" { "records" } else { "blobs" };
            let store = match held(name, &dir) {
                Ok(store) => store,
                Err(error) => {
                    line(&log, &format!("O\tERR\t{error}"));
                    std::process::exit(1);
                }
            };
            line(&log, "O\tOK");
            let mut done = puts(&store, &log, from, ahead, 0);
            if std::env::var_os("PASS_NO_SPILL").is_none() {
                let answer = match &store {
                    Held::Records(records) => refused(records, from),
                    Held::Blobs(blobs) => refused_batch(blobs, from),
                    Held::Spool(_) => unreachable!("held opens the record store or the blob store"),
                };
                match answer {
                    Ok(answer) => line(&log, &format!("S\t{answer}")),
                    Err(error) => {
                        line(&log, &format!("S\tOTHER\t{error}"));
                        std::process::exit(1);
                    }
                }
            }
            mark("refused");
            if std::env::var_os("PASS_WRITTEN_OUT").is_some() {
                sync_the_logs(&dir);
            }
            wait(std::env::var_os("PASS_WAIT").map(PathBuf::from));
            step("behind");
            done = done && puts(&store, &log, from + ahead, behind, spare());
            std::process::exit(i32::from(!done))
        }
        ["pair", store, dir, log, first, second] => {
            let (dir, log) = (PathBuf::from(dir), PathBuf::from(log));
            let first: u64 = first.parse().expect("a count");
            let second: u64 = second.parse().expect("a count");
            let open = |label: &str| match held(store, &dir) {
                Ok(found) => {
                    line(&log, &format!("O\tOK\t{label}"));
                    mark(&format!("opened-{label}"));
                    found
                }
                Err(error) => {
                    line(&log, &format!("O\tERR\t{label}\t{error}"));
                    std::process::exit(1);
                }
            };
            let (a, b) = (open("a"), open("b"));
            let _ = puts(&b, &log, next(&log), 1, 0);
            let _ = puts(&a, &log, next(&log), first, 0);
            let mut done = puts(&b, &log, next(&log), second, spare());
            if !done && std::env::var_os("PASS_THIRD").is_some() {
                let c = open("c");
                done = puts(&c, &log, next(&log), second, spare());
            }
            std::process::exit(i32::from(!done))
        }
        ["written-out", dir] => {
            sync_the_logs(&PathBuf::from(dir));
            ExitCode::SUCCESS
        }
        ["reader", file, gate] => {
            let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY;
            let connection =
                rusqlite::Connection::open_with_flags(file, flags).expect("open the main file");
            connection
                .execute_batch("BEGIN")
                .expect("begin the read transaction");
            let _: i64 = connection
                .query_row("SELECT count(*) FROM sqlite_schema", [], |row| row.get(0))
                .expect("read the schema");
            wait(Some(PathBuf::from(gate)));
            ExitCode::SUCCESS
        }
        ["grow", dir, log, ahead, behind] => {
            let (dir, log) = (PathBuf::from(dir), PathBuf::from(log));
            let ahead: u64 = ahead.parse().expect("a count");
            let behind: u64 = behind.parse().expect("a count");
            let Ok(store) = held("records", &dir) else {
                line(&log, "O\tERR");
                std::process::exit(1);
            };
            line(&log, "O\tOK");
            wait(std::env::var_os("PASS_START").map(PathBuf::from));
            grow(&store, &dir, &log, 0, ahead);
            wait(std::env::var_os("PASS_WAIT").map(PathBuf::from));
            grow(&store, &dir, &log, ahead, behind);
            wait(std::env::var_os("PASS_LINGER").map(PathBuf::from));
            std::process::exit(0)
        }
        ["road", store, dir, log, ahead] => {
            let (dir, log) = (PathBuf::from(dir), PathBuf::from(log));
            let ahead: u64 = ahead.parse().expect("a count");
            let from = next(&log);
            step("ahead");
            let held = match held(store, &dir) {
                Ok(held) => held,
                Err(error) => {
                    line(&log, &format!("O\tERR\t{error}"));
                    std::process::exit(1);
                }
            };
            line(&log, "O\tOK");
            let done = puts(&held, &log, from, ahead, 0);
            step("x");
            let wide = std::env::var_os("PASS_WIDE").is_some();
            let count = sized_by("PASS_MANY", 0) as u64;
            let answer = match &held {
                _ if count > 0 => many(&held, from, count),
                _ if !wide => held.put(from + ahead).map(|()| "PUT"),
                Held::Records(records) => refused(records, from),
                Held::Blobs(blobs) => refused_batch(blobs, from),
                Held::Spool(spool) => {
                    let kind = EventKind::new("note").expect("a valid kind");
                    let body = sized(from, sized_by("PASS_SIZE", 4_000_000));
                    let wide = Arrival::new(delivery(9_000_000 + from), kind, Vec::new(), body);
                    let put = spool.append(&feed(), &wide);
                    put.map(|_| "APPENDED")
                        .map_err(|error| format!("{error:?}"))
                }
            };
            match answer {
                Ok(answer) => line(&log, &format!("X\t{answer}")),
                Err(error) => line(&log, &format!("X\tERR\t{error}")),
            }
            std::process::exit(i32::from(!done))
        }
        ["places", store, dir, log, count] => {
            let (dir, log) = (PathBuf::from(dir), PathBuf::from(log));
            let count: u64 = count.parse().expect("a count");
            let from = next(&log);
            match held(store, &dir) {
                Ok(held) => places(&held, &dir, &log, from, count),
                Err(error) => {
                    line(&log, &format!("O\tERR\t{error}"));
                    ExitCode::FAILURE
                }
            }
        }
        ["timed", dir, log, count, base, stride] => {
            let count: u64 = count.parse().expect("a count");
            let base: u64 = base.parse().expect("a base in milliseconds");
            let stride: u64 = stride.parse().expect("a stride in milliseconds");
            timed(
                Path::new(dir),
                Path::new(log),
                count,
                stepping(base, stride),
            )
        }
        ["timed-check", dir, log] => timed_check(Path::new(dir), Path::new(log)),
        ["check", store, dir, log] => {
            let (dir, log) = (PathBuf::from(dir), PathBuf::from(log));
            let store = match held(store, &dir) {
                Ok(store) => store,
                Err(error) => {
                    println!("OPEN\tERR\t{error}");
                    return ExitCode::FAILURE;
                }
            };
            let puts = acknowledged(&log);
            let absent: Vec<String> = puts
                .iter()
                .filter(|&&n| !store.present(n))
                .map(u64::to_string)
                .collect();
            println!("SUM\tacked={}\tabsent={}", puts.len(), absent.len());
            println!("ABSENT\t{}", absent.join(","));
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!(
                "usage: tod-syncfault pass puts records|blobs|spool DIR LOG COUNT | pass places records|blobs|spool DIR LOG COUNT | pass road records|blobs|spool DIR LOG AHEAD | pass spill|batch DIR LOG AHEAD BEHIND | pass pair records|blobs DIR LOG FIRST SECOND | pass written-out DIR | pass reader FILE GATE | pass grow DIR LOG AHEAD BEHIND | pass timed DIR LOG COUNT BASE STRIDE | pass timed-check DIR LOG | pass check records|blobs|spool DIR LOG"
            );
            ExitCode::from(2)
        }
    }
}

fn grow(store: &Held, dir: &Path, log: &Path, first: u64, count: u64) {
    let Held::Records(records) = store else {
        unreachable!("grow opens the record store");
    };
    let wal = dir.join("records/store.db-wal");
    for round in first..first + count {
        let from = next(log);
        let began = std::time::Instant::now();
        let small = puts(store, log, from, 1, u64::MAX);
        let small_millis = began.elapsed().as_millis();
        let mut notes = Transaction::new();
        for at in 0..4 {
            let draw = 1_000_000 + u128::from(from) * 100 + at;
            notes = notes.put(large(draw), Expect::Absent);
        }
        let began = std::time::Instant::now();
        let large = records.commit(notes);
        let large_millis = began.elapsed().as_millis();
        let length = std::fs::metadata(&wal).map_or(0, |found| found.len());
        let small = if small { "OK" } else { "ERR" };
        line(
            log,
            &format!("G\t{round}\t{small}\t{small_millis}\t{large:?}\t{large_millis}\t{length}"),
        );
    }
}

/// `many` commits `count` puts in one transaction: large notes whose draws are spread over the id's range
/// for the record store, and payloads of 2,000 bytes in one batch for the blob store.
fn many(held: &Held, from: u64, count: u64) -> Result<&'static str, String> {
    match held {
        Held::Records(records) => {
            let mut puts = Transaction::new();
            for at in 0..count {
                let spread = (u128::from(at) * 7_919 + u128::from(from)) % 1_000_003;
                puts = puts.put(large(5_000_000 + spread), Expect::Absent);
            }
            let committed = records.commit(puts);
            committed
                .map(|()| "COMMITTED")
                .map_err(|error| format!("{error:?}"))
        }
        Held::Blobs(blobs) => {
            let payloads: Vec<Vec<u8>> = (0..count)
                .map(|at| sized(2_000_000 + from * 100_000 + at, 2_000))
                .collect();
            let batch: Vec<&[u8]> = payloads.iter().map(Vec::as_slice).collect();
            let put = blobs.put_batch(CompartmentId::of(scope()), &batch);
            put.map(|_| "COMMITTED")
                .map_err(|error| format!("{error:?}"))
        }
        Held::Spool(_) => Err("the spool appends one arrival in a transaction".to_owned()),
    }
}

fn numbered(log: &Path) -> Option<u64> {
    let text = std::fs::read_to_string(log).unwrap_or_default();
    let puts = text.lines().filter_map(|line| {
        let mut fields = line.split('\t');
        match (fields.next(), fields.next()) {
            (Some("C"), Some(n)) => n.parse::<u64>().ok(),
            _ => None,
        }
    });
    puts.max()
}

/// The first log under `dir` that holds a header.
fn log_under(dir: &Path) -> Option<PathBuf> {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let found = if path.is_dir() {
            log_under(&path)
        } else {
            let long = entry.metadata().is_ok_and(|found| found.len() >= 32);
            (long && path.to_string_lossy().ends_with("-wal")).then_some(path)
        };
        if found.is_some() {
            return found;
        }
    }
    None
}

/// `places` puts `count` times and, behind each put, compares the store's log with its bytes ahead of the put
/// through `frames::places`. `PASS_SIZES` holds the blob payloads' lengths, taken in turn, and `PASS_BATCH`
/// the count of payloads a put of the blob store carries. The log gets one line `T` for each frame that stands
/// where an earlier generation's frame held the same first eight bytes and page, one line `S` for each
/// 512-byte sector whose earlier bytes differ from the new ones at bytes 8 to 23 of frames alone, and the output
/// one line of counts. `PASS_DUMP` names a directory that takes the log's bytes ahead of and behind each put
/// with such a line.
fn places(store: &Held, dir: &Path, log: &Path, from: u64, count: u64) -> ExitCode {
    let sizes = std::env::var("PASS_SIZES").unwrap_or_default();
    let mut sizes: Vec<usize> = sizes
        .split(',')
        .filter_map(|text| text.parse().ok())
        .collect();
    if sizes.is_empty() {
        sizes.push(3_000);
    }
    let batch = sized_by("PASS_BATCH", 1) as u64;
    let mut before = Vec::new();
    let (mut oks, mut generations, mut frames, mut over, mut equal) = (0_u64, 0_u64, 0, 0, 0);
    let (mut blocks, mut blocks_equal, mut sectors, mut sectors_equal) = (0, 0, 0, 0);
    let mut held = 0;
    for n in from..from + count {
        let put = match store {
            Held::Blobs(blobs) => {
                let payloads: Vec<Vec<u8>> = (0..batch)
                    .map(|at| {
                        let seed = n * batch + at;
                        sized(
                            seed,
                            sizes[usize::try_from(seed).unwrap_or(0) % sizes.len()],
                        )
                    })
                    .collect();
                let payloads: Vec<&[u8]> = payloads.iter().map(Vec::as_slice).collect();
                let put = blobs.put_batch(CompartmentId::of(scope()), &payloads);
                put.map(|_| ()).map_err(|error| format!("{error:?}"))
            }
            _ => store.put(n),
        };
        match put {
            Ok(()) => oks += 1,
            Err(error) => {
                line(log, &format!("C\t{n}\tERR\t{error}"));
                break;
            }
        }
        let Some(after) = log_under(dir).and_then(|path| std::fs::read(path).ok()) else {
            continue;
        };
        let Some(found) = crate::frames::places(&before, &after) else {
            before = after;
            continue;
        };
        generations += u64::from(found.restarted || before.is_empty());
        frames += if found.restarted {
            found.holds
        } else {
            found.holds.saturating_sub(held)
        };
        held = found.holds;
        over += found.over;
        equal += found.equal.len();
        for (frame, page, commit, previous) in &found.equal {
            line(
                log,
                &format!("T\t{n}\t{frame}\t{page}\t{commit}\t{previous}\t{generations}"),
            );
        }
        blocks += found.blocks;
        blocks_equal += found.blocks_equal;
        sectors += found.sectors;
        sectors_equal += found.sectors_equal;
        for at in &found.sectors_at {
            line(log, &format!("S\t{n}\t{at}"));
        }
        if let Some(dump) = std::env::var_os("PASS_DUMP").map(PathBuf::from)
            && !(found.sectors_at.is_empty() && found.equal.is_empty())
        {
            std::fs::write(dump.join(format!("before-{n}.wal")), &before)
                .expect("write the earlier bytes");
            std::fs::write(dump.join(format!("after-{n}.wal")), &after)
                .expect("write the later bytes");
        }
        before = after;
    }
    println!(
        "PLACES\tputs={oks}\tgenerations={generations}\tframes={frames}\tover an earlier frame={over}\tequal={equal}\tblocks={blocks}\tblocks equal={blocks_equal}\tsectors={sectors}\tsectors equal={sectors_equal}"
    );
    ExitCode::SUCCESS
}
