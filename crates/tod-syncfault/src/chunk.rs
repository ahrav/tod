//! `serve` runs setup and the stepper on the tracked root and records outcomes for `judge`.
//! `image` builds a crash image of the tracked root.
//! `judge` starts the service on an image and checks the stores against the record.
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use tod::serve::layout::{Layout, SPOOL};
use tod::serve::run::{Stepped, Stepper};
use tod::serve::setup::{self, Opened};
use tod::serve::wire::{self, Fixed};
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{Record, RecordKind, RecordStore};
use tod_core::records::{ContentHash, DeliveryKey, EventKind, EventStatus, TaskState, Timestamp};
use tod_host_os::{OsClock, OsEntropy};
use tod_intake_spool::IntakeSpool;
use tod_kernel::{EndCause, PassKind};
use tod_store_sqlite::HostClock;

const IDLE: usize = 4;
const STEPS: usize = 20_000;

struct Started {
    opened: Opened,
    stepper: Stepper,
}

fn start(root: &Path) -> Result<Started, String> {
    start_on(root, &tod::load::host_clock())
}

fn start_on(root: &Path, store_clock: &HostClock) -> Result<Started, String> {
    let opened =
        tod::load::set_up(root, store_clock).map_err(|word| format!("set-up: {word:?}"))?;
    let fixed = Fixed::default();
    let clock = Arc::new(OsClock::system());
    let entropy = OsEntropy::system().map_err(|error| format!("entropy: {error}"))?;
    let ports = wire::service_ports(&opened, &fixed, clock, Arc::new(entropy));
    let stepper = Stepper::new(ports, fixed.runner).map_err(|error| format!("worker: {error}"))?;
    Ok(Started { opened, stepper })
}

fn hex(hash: &ContentHash) -> String {
    hash.as_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// In the fallback schedule, arrivals `5j + 1` and `5j + 4` share the same `first` index for every `j >= 0`.
fn arrival(n: usize) -> (String, Vec<u8>) {
    let keys = std::env::var("CHUNK_KEYS").ok();
    let fresh = std::env::var("CHUNK_FRESH_FROM").ok();
    let fresh = fresh.and_then(|text| text.parse::<usize>().ok());
    let first = match keys.and_then(|text| text.parse::<usize>().ok()) {
        _ if fresh.is_some_and(|fresh| n >= fresh) => n,
        Some(keys) if keys > 0 => n % keys,
        _ if n >= 4 && n % 5 == 4 => n - 3,
        _ => n,
    };
    let length = [120, 700, 2_400, 300, 5_000, 90][first % 6] + first;
    let bytes = (0..length)
        .map(|at| ((at * 31 + first * 7) % 251) as u8)
        .collect();
    (format!("chunk-{first}"), bytes)
}

fn positions(opened: &Opened) -> Option<(u64, u64)> {
    let acked = opened.spool.acked(&setup::source()).ok()?;
    let cursor = tod::load::cursor(&*opened.records).ok()?;
    Some((acked.get(), cursor.position.get()))
}

/// `CHUNK_FIRST` holds the index of the process's first arrival; it defaults to 0.
fn first() -> usize {
    let given = std::env::var("CHUNK_FIRST").ok();
    given.and_then(|text| text.parse().ok()).unwrap_or(0)
}

fn append(spool: &IntakeSpool, kind: &EventKind, n: usize) -> Result<String, String> {
    let (key, bytes) = arrival(n);
    let hash = ContentHash::of(&bytes);
    let length = bytes.len();
    let id = DeliveryKey::new(&key).map_err(|error| format!("{error:?}"))?;
    let arrival = Arrival::new(id, kind.clone(), Vec::new(), bytes);
    let at = spool.append(&setup::source(), &arrival);
    let at = at.map_err(|error| format!("append: {error:?}"))?;
    Ok(format!("A\t{}\t{key}\t{}\t{length}", at.get(), hex(&hash)))
}

/// `CHUNK_WAIT_FROM` selects the first zero-based step eligible to pause before a producer append or a batch's
/// `N` line; the default is 0.
fn stand(at: usize, mark: &str) {
    let Some(path) = std::env::var_os("CHUNK_WAIT").map(PathBuf::from) else {
        return;
    };
    if at < count("CHUNK_WAIT_FROM").unwrap_or(0) {
        return;
    }
    let mut told = false;
    while path.exists() {
        if !told {
            let _ = fs::write(path.with_extension(mark), "");
            told = true;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

/// `produce` acts as a standalone producer with its own `IntakeSpool` handle.
fn produce(root: &Path, record: &Path, count: usize) -> Result<(), String> {
    let layout = Layout::new(root).map_err(|error| format!("layout: {error}"))?;
    let spool = IntakeSpool::open(&layout.data().join(SPOOL));
    let spool = spool.map_err(|error| format!("producer: {error:?}"))?;
    let kind = EventKind::new("chunk.row").map_err(|error| format!("{error:?}"))?;
    if std::env::var_os("CHUNK_READ").is_some() {
        let acked = spool.acked(&setup::source());
        println!("R\t{:?}", acked.map(|at| at.get()));
    }
    let mut record = OpenOptions::new().create(true).append(true).open(record);
    for n in first()..first() + count {
        stand(n - first(), "produced");
        let line = append(&spool, &kind, n)?;
        let file = record
            .as_mut()
            .map_err(|error| format!("record: {error}"))?;
        file.write_all(format!("{line}\n").as_bytes())
            .map_err(|error| format!("record: {error}"))?;
    }
    Ok(())
}

fn numbered() -> usize {
    let Some(shadow) = std::env::var_os("SYNCFAULT_SHADOW") else {
        return 0;
    };
    let log = fs::read_to_string(PathBuf::from(shadow).join("events.log"));
    log.map_or(0, |text| text.lines().count())
}

fn log_syncs() -> usize {
    let Some(shadow) = std::env::var_os("SYNCFAULT_SHADOW") else {
        return 0;
    };
    let own = std::process::id().to_string();
    let log = fs::read_to_string(PathBuf::from(shadow).join("events.log")).unwrap_or_default();
    let synced = |line: &&str| {
        let fields: Vec<&str> = line.split('\t').collect();
        matches!(fields.as_slice(), [pid, _, "fsync" | "fdatasync", "store.db-wal", ..] if *pid == own)
    };
    log.lines().filter(synced).count()
}

fn checked_at(opened: &Opened) -> Result<u64, String> {
    let cursor = tod::load::cursor(&*opened.records).map_err(|word| format!("cursor: {word:?}"))?;
    Ok(cursor.checked_at.map_or(0, Timestamp::as_millis))
}

fn quiet(root: &Path, times: &[u64]) -> Result<(), String> {
    let host = Arc::new(AtomicU64::new(times.first().copied().unwrap_or(0)));
    let read = Arc::clone(&host);
    let clock: HostClock = Arc::new(move || Timestamp::from_millis(read.load(Ordering::SeqCst)));
    let Started {
        opened,
        mut stepper,
    } = start_on(root, &clock)?;
    for &time in times {
        if time == 0 {
            std::io::stdout()
                .flush()
                .map_err(|error| format!("flush: {error}"))?;
            std::process::exit(0);
        }
        host.store(time, Ordering::SeqCst);
        let idle = stepper.step().idle();
        let checked = checked_at(&opened)?;
        println!("P\t{time}\t{checked}\t{}\t{idle}", log_syncs());
    }
    Ok(())
}

fn checked(root: &Path) -> Result<(), String> {
    let Started { opened, .. } = start(root)?;
    println!("C\t{}", checked_at(&opened)?);
    Ok(())
}

fn count(name: &str) -> Option<usize> {
    let given = std::env::var(name).ok();
    given.and_then(|text| text.parse().ok())
}

fn own(root: &Path) -> Result<Arc<IntakeSpool>, String> {
    let layout = Layout::new(root).map_err(|error| format!("layout: {error}"))?;
    let own = IntakeSpool::open(&layout.data().join(SPOOL));
    own.map(Arc::new)
        .map_err(|error| format!("producer: {error:?}"))
}

fn feed(
    producer: &mut Option<Arc<IntakeSpool>>,
    (from, count): (usize, usize),
    retry: usize,
    line: &dyn Fn(String),
    again: &mut dyn FnMut() -> Result<Arc<IntakeSpool>, String>,
) -> Result<(), String> {
    let kind = EventKind::new("chunk.row").map_err(|error| format!("{error:?}"))?;
    for n in from..from + count {
        let mut tries = 0;
        loop {
            let handle = producer.as_ref().ok_or("the producer holds no handle")?;
            match append(handle, &kind, n) {
                Ok(text) => {
                    line(text);
                    break;
                }
                Err(error) if tries < retry => {
                    tries += 1;
                    line(format!("E\t{n}\t{error}"));
                    *producer = None;
                    *producer = Some(again()?);
                }
                Err(error) => return Err(error),
            }
        }
    }
    Ok(())
}

struct Loop<'a> {
    root: &'a Path,
    started: Option<Started>,
    finished: usize,
    stood: Option<(u64, u64)>,
}

impl Loop<'_> {
    fn restart(&mut self, tries: usize) -> Result<(), String> {
        self.started = None;
        let mut answer = Err("no start was tried".to_owned());
        for _ in 0..tries {
            answer = start(self.root);
            if answer.is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        self.started = Some(answer?);
        Ok(())
    }

    fn spool(&self) -> Result<Arc<IntakeSpool>, String> {
        let started = self.started.as_ref().ok_or("the service is not started")?;
        Ok(started.opened.spool.clone())
    }

    fn pass(&mut self, line: &dyn Fn(String)) -> Result<bool, String> {
        let started = self.started.as_mut().ok_or("the service is not started")?;
        let stepped = started.stepper.step();
        if matches!(&stepped, Stepped::Passed(pass) if pass.did == PassKind::Ended(EndCause::Finished))
        {
            self.finished += 1;
            line(format!("F\t{}", self.finished));
        }
        let now = positions(&started.opened);
        if now != self.stood {
            self.stood = now;
            let (acked, cursor) = now.unwrap_or((0, 0));
            line(format!("K\t{acked}\t{cursor}"));
        }
        Ok(stepped.idle())
    }

    fn dead(&self) -> bool {
        let started = self.started.as_ref();
        started.is_none_or(|started| started.opened.spool.is_dead())
    }
}

/// Environment variables of `serve`:
///
/// - `CHUNK_PRODUCER`: the feed appends through a second spool handle.
/// - `CHUNK_REOPEN`: the index of the batch before which the service restarts beside the live producer, and the
///   producer then reopens beside the live service.
/// - `CHUNK_RESTART`: the index of the batch before which the producer's handle closes, the service restarts,
///   and the producer takes a new handle.
/// - `CHUNK_READER`: the index of the batch across which a third connection holds a read transaction on the spool.
/// - `CHUNK_RETRY`: `feed` retries each failed append at most this many times. Each retry uses a new handle.
///   A second handle reopens beside the live service. If that open fails, or the feed shares the service's
///   handle, the service restarts first. The service also restarts once its spool handle has closed.
/// - `CHUNK_THREADS`: a second thread feeds each batch through a second handle while the first thread steps the
///   service. When `CHUNK_THREADS` is unset, `CHUNK_THREADS_FROM` selects the first batch the second thread feeds.
/// - `CHUNK_HOLD`: when the batch index matches, the loop skips the service step after feeding that batch.
fn serve(root: &Path, record: &Path, batches: &[usize]) -> Result<(), String> {
    let record = Mutex::new(OpenOptions::new().create(true).append(true).open(record));
    let line = |text: String| {
        let mut record = record.lock().unwrap_or_else(PoisonError::into_inner);
        let file = record.as_mut().expect("open the record");
        file.write_all(format!("{text}\n").as_bytes())
            .expect("write the record");
    };
    let threads_from = match std::env::var_os("CHUNK_THREADS") {
        Some(_) => Some(0),
        None => count("CHUNK_THREADS_FROM"),
    };
    let two = threads_from.is_some() || std::env::var_os("CHUNK_PRODUCER").is_some();
    let hold = count("CHUNK_HOLD");
    let (reopen, restart) = (count("CHUNK_REOPEN"), count("CHUNK_RESTART"));
    let (held, retry) = (count("CHUNK_READER"), count("CHUNK_RETRY").unwrap_or(0));
    let mut service = Loop {
        root,
        started: Some(start(root)?),
        finished: 0,
        stood: None,
    };
    let handle = |service: &Loop| if two { own(root) } else { service.spool() };
    let mut producer = Some(handle(&service)?);
    let mut reader = None;
    line(format!("B\t{}", numbered()));
    let started = service.started.as_ref();
    service.stood = started.and_then(|started| positions(&started.opened));
    let mut next = first();
    for (index, &batch) in batches.iter().enumerate() {
        stand(index, "served");
        line(format!("N\t{index}\t{}", numbered()));
        if reopen == Some(index) {
            service.restart(1)?;
            drop(producer.take());
            producer = Some(own(root)?);
            line(format!("R\t{index}"));
        }
        if restart == Some(index) {
            drop(producer.take());
            service.restart(1)?;
            producer = Some(handle(&service)?);
            line(format!("S\t{index}"));
        }
        if held == Some(index) {
            let layout = Layout::new(root).map_err(|error| format!("layout: {error}"))?;
            let file = layout.data().join(SPOOL).join("spool.db");
            let engine = rusqlite::Connection::open(file);
            let engine = engine.map_err(|error| format!("reader: {error}"))?;
            let began = engine.execute_batch("BEGIN");
            began.map_err(|error| format!("reader: {error}"))?;
            let read = engine.query_row("SELECT count(*) FROM delivery", [], |_| Ok(()));
            read.map_err(|error| format!("reader: {error}"))?;
            reader = Some(engine);
            line(format!("H\t{index}"));
        } else if held.is_some_and(|held| index > held) {
            reader = None;
        }
        let from = next;
        next += batch;
        if threads_from.is_some_and(|from| index >= from) {
            if producer.is_none() {
                producer = own(root).ok();
            }
            let fed = std::thread::scope(|scope| {
                let feeder = scope.spawn(|| {
                    let mut again = || {
                        let mut answer = own(root);
                        for _ in 0..100 {
                            if answer.is_ok() {
                                break;
                            }
                            std::thread::sleep(std::time::Duration::from_millis(20));
                            answer = own(root);
                        }
                        answer
                    };
                    feed(&mut producer, (from, batch), retry, &line, &mut again)
                });
                let (mut idle, mut steps) = (0, 0);
                while (idle < IDLE || !feeder.is_finished()) && steps < STEPS {
                    idle = if service.pass(&line)? { idle + 1 } else { 0 };
                    steps += 1;
                    if retry > 0 && service.dead() {
                        line(format!("D\t{index}"));
                        service.restart(8)?;
                    }
                }
                let fed = feeder.join();
                fed.map_err(|_| "the producer's thread panicked".to_owned())
            });
            if let Err(error) = fed? {
                line(format!("X\t{error}"));
            }
            continue;
        }
        let mut again = || {
            if two {
                match own(root) {
                    Ok(opened) => return Ok(opened),
                    Err(refused) => line(format!("O\t{refused}")),
                }
            }
            line(format!("D\t{}", service.dead()));
            service.restart(1)?;
            handle(&service)
        };
        feed(&mut producer, (from, batch), retry, &line, &mut again)?;
        if hold == Some(index) {
            continue;
        }
        let (mut idle, mut steps) = (0, 0);
        while idle < IDLE && (retry == 0 || steps < STEPS) {
            idle = if service.pass(&line)? { idle + 1 } else { 0 };
            steps += 1;
            if retry > 0 && service.dead() {
                line(format!("D\t{index}"));
                if !two {
                    producer = None;
                }
                if let Err(refused) = service.restart(1) {
                    line(format!("O\t{refused}"));
                    producer = None;
                    service.restart(1)?;
                }
                if producer.is_none() {
                    producer = Some(handle(&service)?);
                }
            }
        }
    }
    line("END".to_owned());
    drop(reader);
    Ok(())
}

/// `mask` holds one letter for the spool, the record store and the blob store, in that order: `s` keeps the
/// synced bytes, `l` takes the written logs and main files, `w` the written logs, `m` the written main files.
fn overlay(live: &Path, image: &Path, mask: &[u8], store: Option<usize>) {
    let taken = |log: bool, main: bool| match store.map(|store| mask[store]) {
        Some(b'l') => log || main,
        Some(b'w') => log,
        Some(b'm') => main,
        _ => false,
    };
    for entry in fs::read_dir(image).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with("-wal") && taken(true, false) && !live.join(&name).exists() {
            fs::remove_file(entry.path()).expect("remove a log from the image");
        }
    }
    for entry in fs::read_dir(live).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let (from, to) = (entry.path(), image.join(&name));
        if from.is_dir() {
            let inner = match name.as_str() {
                "spool" => Some(0),
                "records" => Some(1),
                "blobs" => Some(2),
                _ => store,
            };
            overlay(&from, &to, mask, inner);
            continue;
        }
        let log = name.ends_with("-wal");
        let main = !log && live.join(format!("{name}-wal")).exists();
        if taken(log, main) && image.is_dir() {
            crate::sweep::plain_copy(&from, &to).expect("copy a written file into the image");
        }
    }
}

fn image(case: &Path, into: &Path, mask: &str) {
    crate::sweep::image_of(case, "synced", into);
    overlay(&case.join("world"), into, mask.as_bytes(), None);
}

/// `fresh` treats the presence of `<dir>.chunk-<word>` as permission to remove `dir` recursively.
fn fresh(dir: &Path, word: &str) -> Result<(), String> {
    let mut marker = dir.as_os_str().to_owned();
    marker.push(format!(".chunk-{word}"));
    let marker = PathBuf::from(marker);
    if dir.exists() {
        if !marker.exists() {
            return Err(format!("{} stands with no marker", dir.display()));
        }
        fs::remove_dir_all(dir).map_err(|error| format!("remove {}: {error}", dir.display()))?;
    }
    fs::write(&marker, word).map_err(|error| format!("mark {}: {error}", dir.display()))
}

fn case(dir: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt as _;
    fresh(dir, "case")?;
    crate::sweep::scratch(dir);
    let world = dir.join("world");
    fs::set_permissions(&world, fs::Permissions::from_mode(0o700))
        .map_err(|error| format!("set the world's mode: {error}"))
}

struct Recorded {
    appends: Vec<(u64, String, String)>,
    finished: usize,
    acked: u64,
}

fn recorded(record: &Path) -> Recorded {
    let text = fs::read_to_string(record).unwrap_or_default();
    let mut found = Recorded {
        appends: Vec::new(),
        finished: 0,
        acked: 0,
    };
    for line in text.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        match fields.as_slice() {
            ["A", at, key, hash, _] => {
                let at = at.parse().expect("a position");
                found
                    .appends
                    .push((at, (*key).to_owned(), (*hash).to_owned()));
            }
            ["F", count] => found.finished = count.parse().expect("a count"),
            ["K", acked, _] => found.acked = acked.parse().expect("a position"),
            _ => {}
        }
    }
    found
}

type Stored = BTreeMap<String, Vec<(ContentHash, tod_core::records::CompartmentId)>>;

fn stored(opened: &Opened) -> Result<(Stored, usize, usize), String> {
    let scan = |kind| {
        opened
            .records
            .scan(kind)
            .map_err(|error| format!("scan: {error:?}"))
    };
    let (mut by_key, mut handled) = (Stored::new(), 0);
    for row in scan(RecordKind::Event)? {
        if let Record::Event(event) = row.record() {
            handled += usize::from(event.status == EventStatus::Handled);
            let key = event.delivery_id.key().as_str().to_owned();
            let entry = by_key.entry(key).or_default();
            entry.push((event.payload_hash, event.compartment));
        }
    }
    let tasks = scan(RecordKind::Task)?;
    let done = |row: &&_| matches!(row, Record::Task(task) if task.state == TaskState::Done);
    let done = tasks.iter().map(|row| row.record()).filter(done).count();
    Ok((by_key, handled, done))
}

fn judge(root: &Path, record: &Path) -> Result<bool, String> {
    let recorded = recorded(record);
    let (started, starts) = match start(root) {
        Ok(started) => (started, 1),
        Err(first) => match start(root) {
            Ok(started) => (started, 2),
            Err(second) => return Err(format!("NOSTART\t{first}\t{second}")),
        },
    };
    let Started {
        opened,
        mut stepper,
    } = started;
    let (before, handled, _) = stored(&opened)?;
    let (acked, cursor) = positions(&opened).ok_or("the positions read failed")?;
    let mut faults = Vec::new();
    if handled < recorded.finished {
        faults.push(format!("UNHANDLED:{handled}<{}", recorded.finished));
    }
    for (at, key, _) in &recorded.appends {
        if *at <= recorded.acked && !before.contains_key(key) {
            faults.push(format!("REVIVED:{key}@{at}"));
        }
    }
    let (mut idle, mut steps) = (0, 0);
    while idle < IDLE && steps < STEPS {
        idle = if stepper.step().idle() { idle + 1 } else { 0 };
        steps += 1;
    }
    let (after, handled_after, done) = stored(&opened)?;
    let drained = positions(&opened).is_some_and(|(acked, cursor)| acked == cursor);
    let mut keys: Vec<(&String, &String)> = Vec::new();
    for (_, key, hash) in &recorded.appends {
        if !keys.iter().any(|(seen, _)| *seen == key) {
            keys.push((key, hash));
        }
    }
    for (key, hash) in &keys {
        match after.get(*key).map(Vec::as_slice) {
            None | Some([]) => faults.push(format!("LOST:{key}")),
            Some([(found, compartment)]) => {
                let read = opened.blobs.get(*compartment, found);
                let whole = matches!(&read, Ok(Some(bytes)) if ContentHash::of(bytes) == *found);
                if hex(found) != **hash || !whole {
                    faults.push(format!("PAYLOAD:{key}"));
                }
            }
            Some(_) => faults.push(format!("DOUBLED:{key}")),
        }
    }
    let verdict = if faults.is_empty() { "OK" } else { "LOSS" };
    println!(
        "{verdict}\tstarts={starts}\tappends={}\tkeys={}\tfinished={}\thandled={handled}\tacked={acked}\trecorded_acked={}\tcursor={cursor}\tevents={}\thandled_after={handled_after}\tdone={done}\tsteps={steps}\tdrained={drained}\t{}",
        recorded.appends.len(),
        keys.len(),
        recorded.finished,
        recorded.acked,
        after.len(),
        faults.join(" "),
    );
    Ok(faults.is_empty())
}

pub fn run(args: &[&str]) -> ExitCode {
    let answer = match args {
        ["serve", root, record, batches @ ..] => {
            let batches: Vec<usize> = batches.iter().filter_map(|text| text.parse().ok()).collect();
            serve(&PathBuf::from(root), &PathBuf::from(record), &batches).map(|()| true)
        }
        ["produce", root, record, count] => {
            let count = count.parse().unwrap_or(0);
            produce(&PathBuf::from(root), &PathBuf::from(record), count).map(|()| true)
        }
        ["image", case, into, mask] if mask.len() == 3 => {
            let into = PathBuf::from(into);
            fresh(&into, "image").map(|()| {
                image(&PathBuf::from(case), &into, mask);
                true
            })
        }
        ["case", dir] => case(&PathBuf::from(dir)).map(|()| true),
        ["judge", root, record] => judge(&PathBuf::from(root), &PathBuf::from(record)),
        ["quiet", root, times @ ..] => {
            let times: Vec<u64> = times.iter().filter_map(|text| text.parse().ok()).collect();
            quiet(&PathBuf::from(root), &times).map(|()| true)
        }
        ["checked", root] => checked(&PathBuf::from(root)).map(|()| true),
        _ => Err("usage: chunk case DIR | serve ROOT RECORD BATCH.. | produce ROOT RECORD COUNT | image CASE INTO MASK | judge ROOT RECORD | quiet ROOT TIME.. | checked ROOT".to_owned()),
    };
    match answer {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(text) => {
            println!("{text}");
            ExitCode::from(2)
        }
    }
}
