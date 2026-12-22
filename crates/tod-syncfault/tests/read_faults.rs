//! These tests exercise the service loop and kernel verbs under store-file read faults.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use rusqlite::Connection;
use tod::serve::args;
use tod::serve::health::{HealthFile, Status};
use tod::serve::host::{HostFns, XFS};
use tod::serve::layout::{Layout, SINK, SPOOL};
use tod::serve::run::{Board, Faults, GateCounts, LIMITS, Refused, Stepper, Woke, run};
use tod::serve::setup::{self, Opened, source};
use tod::serve::wire::{Fixed, service_ports};
use tod::serve::{Host, READ_DEADLINE, References, Stops, entry};
use tod::stores::{BLOBS, RECORDS};
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::destination::Destination;
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{
    Expect, Record, RecordKind, RecordStore, Transaction, Versioned,
};
use tod_core::ports::runner::{InMemoryRunner, PeerMove, ScriptedPeer};
use tod_core::ports::sandbox::COMMAND_V1;
use tod_core::ports::wiring::{InMemoryPorts, Ports};
use tod_core::records::{
    Budget, ContentHash, Cost, DeliveryKey, DestinationId, EffectKind, Event, EventId, EventKind,
    EventStatus, InstructionVersion, Key, ModelVersion, Operation, Receipt, Timestamp, WorkerId,
};
use tod_core::run::{RunReply, RunRequest};
use tod_core::verbs::{EffectRequest, ModelPolicy, Step, StepEnd, ToolRequest};
use tod_intake_spool::IntakeSpool;
use tod_kernel::{Kernel, PassKind, Worker};
use tod_store_sqlite::HostClock;

const EXE: &str = env!("CARGO_BIN_EXE_tod-syncfault");
const TOD: &str = env!("CARGO_BIN_EXE_tod-under-syncfault");
const CHILD: &str = "READ_FAULTS_CHILD";

const LINE: [&str; 10] = [
    "--mode",
    "shadow",
    "--bind",
    "127.0.0.1",
    "--port",
    "0",
    "--destination",
    "private",
    "--region",
    "test-1",
];

fn library() -> PathBuf {
    let profile = Path::new(EXE).parent().expect("the binary's directory");
    let name = "libtod_syncfault.so";
    let mut found = vec![profile.join(name), profile.join("deps").join(name)];
    let units = fs::read_dir(profile.join("build/tod-syncfault"));
    let units = units.into_iter().flatten().flatten();
    found.extend(units.map(|unit| unit.path().join("out").join(name)));
    let modified = |path: &PathBuf| fs::metadata(path).and_then(|data| data.modified()).ok();
    let dated = found
        .into_iter()
        .filter_map(|path| Some((modified(&path)?, path)));
    let (_, newest) = dated
        .max()
        .expect("the harness's library in the target directory");
    newest
}

fn fns() -> HostFns {
    HostFns {
        file_system: |_| Some(XFS.to_owned()),
        umask: || Some(0o022),
        file_limit: HostFns::system().file_limit,
        sync: fs::File::sync_all,
        pause: |_| {},
        sole: |_| Ok(None),
        advise: |_| Ok(false),
        leased: |_| Ok(false),
    }
}

fn quiet() -> Stops {
    Arc::new(|_| {})
}

struct Root {
    dir: PathBuf,
    layout: Layout,
    mem: InMemoryPorts,
    ahead: Arc<AtomicU64>,
}

struct Ran {
    status: u8,
    health: String,
    document: String,
}

type Wait = Box<dyn FnMut(Duration) -> Woke + Send>;

fn letters(key: &str, count: usize) -> Vec<u8> {
    let mut bytes = format!("{key}:").into_bytes();
    let fill = key.bytes().fold(0_u8, u8::wrapping_add) % 26;
    bytes.resize(bytes.len() + count, b'a' + fill);
    bytes
}

fn arrival(key: &str, count: usize) -> Arrival {
    let kind = EventKind::new("feed.mail").expect("an event kind");
    let key = DeliveryKey::new(key).expect("a delivery key");
    Arrival::new(key.clone(), kind, Vec::new(), letters(key.as_str(), count))
}

impl Root {
    fn at(dir: &Path, seed: u64) -> Self {
        let layout = Layout::new(&dir.join("root")).expect("the root's layout");
        let mem = InMemoryPorts::new(seed);
        mem.clock().set(tod_store_sqlite::system_clock());
        let dir = dir.to_path_buf();
        let ahead = Arc::new(AtomicU64::new(0));
        Self {
            dir,
            layout,
            mem,
            ahead,
        }
    }

    fn made(name: &str) -> Self {
        Self::made_with(name, false)
    }

    /// With `entered` the root's scope may publish nowhere, as the service's entry registers it, and the
    /// file `entered` of the case's directory says so to each later open.
    fn made_with(name: &str, entered: bool) -> Self {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("root")).expect("make the root's directory");
        fs::create_dir_all(dir.join("reads")).expect("make the fault's directory");
        if entered {
            fs::write(dir.join("entered"), "").expect("mark the root");
        }
        let root = Self::at(&dir, 7);
        drop(root.open(0));
        root
    }

    /// The store's clock reads `ahead` milliseconds past the host's.
    fn try_open(&self, ahead: u64) -> Result<Opened, String> {
        let ports = self.mem.ports();
        let ids = (&*ports.clock, &*ports.entropy);
        let entered = self.dir.join("entered").exists();
        let publish = if entered {
            BTreeSet::new()
        } else {
            BTreeSet::from([tracker()])
        };
        self.ahead.store(ahead, Ordering::SeqCst);
        let ahead = self.ahead.clone();
        let clock: HostClock = Arc::new(move || {
            let now = tod_store_sqlite::system_clock().as_millis();
            Timestamp::from_millis(now + ahead.load(Ordering::SeqCst))
        });
        let opened = setup::set_up(&self.layout, &clock, &publish, ids, &quiet(), fns());
        opened.map_err(|reason| format!("set-up:{reason:?}"))
    }

    fn open(&self, ahead: u64) -> Opened {
        let opened = self.try_open(ahead);
        opened.unwrap_or_else(|reason| panic!("the root opens: {reason}"))
    }

    fn ports(&self, opened: &Opened, fixed: &Fixed) -> Ports {
        let ids = self.mem.ports();
        service_ports(opened, fixed, ids.clock, ids.entropy)
    }

    fn producer(&self) -> Arc<IntakeSpool> {
        let producer = IntakeSpool::open(&self.layout.data().join(SPOOL));
        Arc::new(producer.expect("a producer's handle on the spool"))
    }

    /// Runs the service's loop with the fixed peer until `wait` returns `Woke::Done` or a handle faults.
    fn serve(
        &self,
        opened: &Opened,
        producer: &Arc<IntakeSpool>,
        wait: Wait,
        stops: &Stops,
    ) -> Ran {
        let fixed = Fixed::default();
        let ports = self.ports(opened, &fixed);
        let stepper = Stepper::new(ports.clone(), fixed.runner.clone()).expect("a stepper");
        let faults = Faults::of(opened, producer);
        let words = LINE.iter().map(OsString::from);
        let region = args::parse(words).expect("the service's line");
        let region = region.region().clone();
        let mut health = HealthFile::new(&self.layout, region, ports.clock.clone(), quiet());
        health.write(Status::Starting).expect("write starting");
        health.write(Status::Healthy).expect("write healthy");
        let counts: Refused = Box::new(GateCounts::default);
        let board = Board::new(&stepper, &health, opened.spool.clone(), counts);
        board.post(&stepper, &health);
        let status = run(stepper, &faults, wait, stops, &mut health, &board);
        let document = String::from_utf8_lossy(&board.shown.bytes()).into_owned();
        let health = fs::read_to_string(self.layout.health()).expect("read the health file");
        Ran {
            status,
            health,
            document,
        }
    }

    /// Appends `count` deliveries of `size` letters under keys that start with `prefix` and runs the loop
    /// until its first idle wait.
    fn fill(&self, prefix: &str, count: usize, size: usize, ahead: u64) -> Ran {
        let opened = self.open(ahead);
        let producer = self.producer();
        for at in 0..count {
            let appended = producer.append(&source(), &arrival(&format!("{prefix}{at}"), size));
            appended.expect("the spool takes the delivery");
        }
        self.serve(&opened, &producer, Box::new(|_| Woke::Done), &quiet())
    }

    /// Returns the fault target `store.db@OFFSET`, where OFFSET is the file offset of the root page that the
    /// store's schema names for `name`. Querying a copy keeps schema reads off the fault target.
    fn records_at(&self, name: &str) -> String {
        let copy = self.dir.join("schema-probe.db");
        fs::copy(self.file("records"), &copy).expect("copy the record store's file");
        let connection = Connection::open(&copy).expect("open the copy");
        let page: i64 = connection
            .query_row(
                "SELECT rootpage FROM main.sqlite_schema WHERE name = ?1",
                [name],
                |row| row.get(0),
            )
            .expect("the schema's row");
        let size: i64 = connection
            .query_row("PRAGMA main.page_size", [], |row| row.get(0))
            .expect("the copy's page size");
        format!("store.db@{}", (page - 1) * size)
    }

    fn file(&self, store: &str) -> PathBuf {
        let data = self.layout.data();
        match store {
            "records" => data.join(RECORDS).join(tod_store_sqlite::FILE_NAME),
            "spool" => data.join(SPOOL).join("spool.db"),
            _ => {
                let entries = fs::read_dir(data.join(BLOBS));
                let names = entries.expect("read the blob store's directory").flatten();
                let mut files: Vec<PathBuf> = names
                    .filter(|entry| tod_blob_fs::is_compartment_file(&entry.file_name()))
                    .map(|entry| entry.path())
                    .collect();
                assert_eq!(files.len(), 1, "one compartment's file: {files:?}");
                files.remove(0)
            }
        }
    }
}

fn say(dir: &Path, line: &str) {
    use std::io::Write;
    let out = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("out"));
    let wrote = out.and_then(|mut out| writeln!(out, "{line}"));
    wrote.expect("write the child's line");
}

fn kind_of<T>(answer: &Result<T, tod_core::port_error::PortError>) -> String {
    match answer {
        Ok(_) => "ok".to_owned(),
        Err(error) => format!("{:?}", error.kind()),
    }
}

/// Starts the test `child_entry` of this binary under the library and returns the lines of `out`.
fn child(dir: &Path, spec: &str) -> Vec<String> {
    let _ = fs::remove_file(dir.join("out"));
    let _ = fs::remove_file(dir.join("reads/log"));
    let _ = fs::remove_file(dir.join("reads/spent"));
    fs::write(dir.join("spec"), spec).expect("write the child's spec");
    let exe = std::env::current_exe().expect("this binary's path");
    let mut command = Command::new(exe);
    command
        .args(["--exact", "child_entry", "--nocapture"])
        .env("LD_PRELOAD", library())
        .env("SYNCFAULT_READS", dir.join("reads"))
        .env(CHILD, dir);
    let output = command.output().expect("start the child");
    assert!(
        output.status.success(),
        "the child ended with {}: {}{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let out = fs::read_to_string(dir.join("out")).unwrap_or_default();
    out.lines().map(str::to_owned).collect()
}

/// The lines of the fault's log: one for each changed `pread`, and one for each counted one under `trace`.
fn fault_log(dir: &Path) -> Vec<String> {
    let log = fs::read_to_string(dir.join("reads/log")).unwrap_or_default();
    log.lines().map(str::to_owned).collect()
}

/// One operator's word over the root under the library, while `arm` stands as the child left it.
fn word(root: &Root, word: &str) -> String {
    let mut command = Command::new(TOD);
    command
        .arg(word)
        .arg(root.layout.data())
        .env("LD_PRELOAD", library())
        .env("SYNCFAULT_READS", root.dir.join("reads"));
    let output = command.output().expect("start tod");
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().replace('\n', " | ");
    format!(
        "status {:?}: {} {}",
        output.status.code(),
        text(&output.stdout),
        text(&output.stderr)
    )
}

/// Returns `ok`, or the count of the lines of the engine's integrity check with the first two of them.
fn integrity(file: &Path) -> String {
    let connection = Connection::open(file).expect("open the store's file");
    let lines = connection
        .prepare("PRAGMA integrity_check")
        .and_then(|mut check| {
            let rows = check.query_map([], |row| row.get::<_, String>(0))?;
            rows.collect::<Result<Vec<String>, _>>()
        });
    match lines {
        Ok(lines) if lines == ["ok"] => "ok".to_owned(),
        Ok(lines) => {
            let shown: Vec<&str> = lines.iter().take(2).map(String::as_str).collect();
            format!("{} lines: {}", lines.len(), shown.join(" / "))
        }
        Err(error) => format!("{error}"),
    }
}

struct Judged {
    /// The status of a later loop over whole reads, with the store's clock a minute ahead.
    restart: String,
    events: usize,
    handled: usize,
    whole: usize,
    absent: usize,
    unread: usize,
    /// The events whose payload hash is the hash of no delivery that the case fed.
    other: usize,
    /// The events that stand after each delivery arrived a second time and the loop ran again.
    repeated: String,
    integrity: Vec<String>,
}

impl Judged {
    fn line(&self) -> String {
        format!(
            "restart={} events={}/{}h payloads={}w/{}a/{}e other={} repeated={} integrity={}",
            self.restart,
            self.events,
            self.handled,
            self.whole,
            self.absent,
            self.unread,
            self.other,
            self.repeated,
            self.integrity.join(",")
        )
    }

    fn whole(&self, events: usize) -> bool {
        self.restart == "0"
            && (self.events, self.handled, self.whole) == (events, events, events)
            && self.other == 0
            && self.repeated == events.to_string()
            && self.integrity.iter().all(|answer| answer == "ok")
    }
}

fn events_of(opened: &Opened) -> Result<Vec<Event>, String> {
    let rows = opened.records.scan(RecordKind::Event);
    let rows = rows.map_err(|error| format!("scan:{:?}", error.kind()))?;
    let event = |row: Versioned| match row.into_record() {
        Record::Event(event) => event,
        other => panic!("{other:?} under an event key"),
    };
    Ok(rows.into_iter().map(event).collect())
}

/// Removes `arm` and runs the loop over whole reads a minute ahead. Reads every event and its payload, then
/// appends each key of `keys` again with its first bytes of `size` letters and runs the loop once more.
fn judged(root: &Root, keys: &[(String, usize)]) -> Judged {
    let _ = fs::remove_file(root.dir.join("reads/arm"));
    let mut judged = Judged {
        restart: String::new(),
        events: 0,
        handled: 0,
        whole: 0,
        absent: 0,
        unread: 0,
        other: 0,
        repeated: "-".to_owned(),
        integrity: Vec::new(),
    };
    let served = |ahead: u64, again: &[(String, usize)]| -> Result<u8, String> {
        let opened = root.try_open(ahead)?;
        let producer = root.producer();
        for (key, size) in again {
            let appended = producer.append(&source(), &arrival(key, *size));
            appended.map_err(|error| format!("append:{:?}", error.kind()))?;
        }
        let wait: Wait = Box::new(|_| Woke::Done);
        Ok(root.serve(&opened, &producer, wait, &quiet()).status)
    };
    judged.restart = served(60_000, &[]).map_or_else(|error| error, |status| status.to_string());
    match root
        .try_open(60_000)
        .and_then(|opened| Ok((events_of(&opened)?, opened)))
    {
        Ok((events, opened)) => {
            for event in &events {
                match opened.blobs.get(event.compartment, &event.payload_hash) {
                    Ok(Some(bytes)) if ContentHash::of(&bytes) == event.payload_hash => {
                        judged.whole += 1;
                    }
                    Ok(Some(_)) | Err(_) => judged.unread += 1,
                    Ok(None) => judged.absent += 1,
                }
            }
            let handled = |event: &&Event| event.status == EventStatus::Handled;
            judged.handled = events.iter().filter(handled).count();
            judged.events = events.len();
            let known: Vec<ContentHash> = keys
                .iter()
                .map(|(key, size)| ContentHash::of(&letters(key, *size)))
                .collect();
            let other = |event: &&Event| !known.contains(&event.payload_hash);
            judged.other = events.iter().filter(other).count();
        }
        Err(error) => judged.restart = format!("{}+{error}", judged.restart),
    }
    let stored = served(120_000, keys).and_then(|status| {
        let opened = root.try_open(120_000)?;
        let events = events_of(&opened)?;
        Ok(format!(
            "{}{}",
            events.len(),
            if status == 0 { "" } else { "!" }
        ))
    });
    judged.repeated = stored.unwrap_or_else(|error| error);
    let files = ["records", "blobs", "spool"].map(|store| integrity(&root.file(store)));
    judged.integrity = files.iter().map(|text| text.replace('\n', "/")).collect();
    judged
}

fn worker_id() -> WorkerId {
    WorkerId::mint(Timestamp::from_millis(1), 2).expect("an id time inside the range")
}

fn faults(opened: &Opened) -> String {
    format!(
        "records={:?} blobs={:?} spool={}",
        opened.records.fault(),
        opened.blobs.fault(),
        opened.spool.is_dead()
    )
}

/// The loop takes `feed` deliveries of `size` letters at its second idle wait and ends at its tenth. With
/// `armed_first` the fault stands ahead of the appends, and behind them otherwise.
/// Makes the row's fault. A line `tail STORE BYTES` shortens that store's main file by `BYTES` through the
/// `truncate` command, a line `page STORE FROM TO` writes one page at offset `FROM` of that store's main file
/// over the bytes at offset `TO`, using the page size from the file header, and every other line becomes the
/// file `arm` of the read fault.
fn strike(dir: &Path, root: &Root, line: &str) {
    let words: Vec<&str> = line.split(' ').collect();
    if let ["page", store, from, to] = words[..] {
        use std::os::unix::fs::FileExt;
        let offset = |word: &str| word.parse::<u64>().expect("a byte offset");
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(root.file(store));
        let file = file.expect("open the store's file");
        let mut length = [0_u8; 2];
        file.read_exact_at(&mut length, 16)
            .expect("read the header's page size");
        // The header stores a page size of 65,536 bytes as 1.
        let length = match u16::from_be_bytes(length) {
            1 => 65_536,
            length => usize::from(length),
        };
        let mut page = vec![0_u8; length];
        file.read_exact_at(&mut page, offset(from))
            .expect("read the page");
        file.write_all_at(&page, offset(to))
            .expect("write the page");
        file.sync_all().expect("sync the store's file");
        say(dir, &format!("page\t{store} {from} over {to}"));
        return;
    }
    let ["tail", store, bytes] = words[..] else {
        fs::write(dir.join("reads/arm"), line).expect("arm the fault");
        return;
    };
    let file = root.file(store);
    let length = fs::metadata(&file).expect("the file's length").len();
    let short = length - bytes.parse::<u64>().expect("a count of bytes");
    let mut command = Command::new("truncate");
    command.arg("-s").arg(short.to_string()).arg(&file);
    let status = command.status().expect("start truncate");
    assert!(status.success(), "truncate ended with {status}");
    say(dir, &format!("tail\t{store} {length} to {short}"));
}

fn child_loop(dir: &Path, arm: &str, feed: usize, size: usize, when: usize) {
    let armed_first = when == 1;
    let root = Root::at(dir, 11);
    if when == 3 {
        strike(dir, &root, arm);
    }
    let opened = match root.try_open(0) {
        Ok(opened) => opened,
        Err(error) => {
            say(dir, &format!("open\t{error}"));
            return;
        }
    };
    let producer = root.producer();
    if when == 2 {
        strike(dir, &root, arm);
    }
    let waits = AtomicUsize::new(0);
    let (feeder, line, at) = (producer.clone(), arm.to_owned(), dir.to_path_buf());
    let again = Root::at(dir, 11);
    let wait: Wait = Box::new(move |_| {
        let seen = waits.fetch_add(1, Ordering::SeqCst);
        if seen == 1 && when < 2 {
            if armed_first {
                strike(&at, &again, &line);
            }
            for number in 0..feed {
                let appended = feeder.append(&source(), &arrival(&format!("n{number}"), size));
                say(&at, &format!("append\t{number}\t{}", kind_of(&appended)));
            }
            if !armed_first {
                strike(&at, &again, &line);
            }
        }
        if seen == 1 && when >= 2 {
            for number in 0..feed {
                let appended = feeder.append(&source(), &arrival(&format!("n{number}"), size));
                say(&at, &format!("append\t{number}\t{}", kind_of(&appended)));
            }
        }
        if seen >= 9 { Woke::Done } else { Woke::Again }
    });
    let steps = Arc::new(Mutex::new(Vec::new()));
    let kept = steps.clone();
    let stops: Stops = Arc::new(move |seen| {
        if let tod::serve::stop::Stop::Stepped(stepped) = seen {
            let mut text = format!("{stepped:?}");
            text.truncate(160);
            let mut steps = kept.lock().unwrap_or_else(PoisonError::into_inner);
            if steps.last().map(|(last, _): &(String, usize)| last) == Some(&text) {
                steps.last_mut().expect("a last step").1 += 1;
            } else {
                steps.push((text, 1));
            }
        }
    });
    let ran = root.serve(&opened, &producer, wait, &stops);
    say(dir, &format!("status\t{}", ran.status));
    say(dir, &format!("health\t{}", ran.health.trim()));
    say(dir, &format!("document\t{}", ran.document));
    let dead = producer.is_dead();
    say(dir, &format!("faults\t{} producer={dead}", faults(&opened)));
    for (text, count) in steps.lock().unwrap_or_else(PoisonError::into_inner).iter() {
        say(dir, &format!("step\t{count}\t{text}"));
    }
}

fn tracker() -> DestinationId {
    DestinationId::new("tracker").expect("a destination's name")
}

/// One effect stored `Intended`, the stores closed and opened again, then two sends under the fault and a
/// third behind it.
fn child_send(dir: &Path, arm: &str) {
    let root = Root::at(dir, 11);
    let opened = root.open(0);
    let kernel = Kernel::new(root.ports(&opened, &Fixed::default()), worker_id());
    let appended = opened.spool.append(&source(), &arrival("s1", 2000));
    appended.expect("the spool takes the delivery");
    let took = kernel.intake(&source(), 8).expect("the take-in");
    let bound = kernel.bind(took.stored[0]).expect("the bind");
    let lease = kernel.claim(bound.expect("a new task"));
    let lease = lease.expect("the claim");
    let kind = EffectKind::new("comment").expect("an effect's kind");
    let effect = EffectRequest::new(kind, tracker(), letters("effect", 6000));
    let id = kernel.request_effect(&lease, effect).expect("the intent");
    drop(kernel);
    drop(opened);
    let opened = root.open(0);
    let kernel = Kernel::new(root.ports(&opened, &Fixed::default()), worker_id());
    fs::write(dir.join("reads/arm"), arm).expect("arm the fault");
    say(dir, &format!("send\t{:?}", kernel.dispatch(&lease, id)));
    say(dir, &format!("send\t{:?}", kernel.dispatch(&lease, id)));
    say(dir, &format!("faults\t{}", faults(&opened)));
    let _ = fs::remove_file(dir.join("reads/arm"));
    say(dir, &format!("behind\t{:?}", kernel.dispatch(&lease, id)));
    let state = match opened.records.get(&Key::Operation(id)) {
        Ok(Some(row)) => match row.into_record() {
            Record::Operation(operation) => format!("{:?}", operation.state),
            other => format!("{other:?}"),
        },
        other => format!("{other:?}"),
    };
    say(dir, &format!("operation\t{state}"));
    say(dir, &format!("faults\t{}", faults(&opened)));
}

fn wait_state(opened: &Opened, job: tod_core::records::CorrelationId) -> String {
    match opened.records.get(&Key::Wait(job)) {
        Ok(Some(row)) => match row.into_record() {
            Record::Wait(wait) => format!("{:?}", wait.state),
            other => format!("{other:?}"),
        },
        other => format!("{other:?}"),
    }
}

fn child_walk(dir: &Path, arm: &str) {
    let root = Root::at(dir, 11);
    let fixed = Fixed::default();
    let opened = root.open(0);
    let kernel = Kernel::new(root.ports(&opened, &fixed), worker_id());
    let appended = opened.spool.append(&source(), &arrival("w1", 2000));
    appended.expect("the spool takes the delivery");
    let took = kernel.intake(&source(), 8).expect("the take-in");
    let bound = kernel.bind(took.stored[0]).expect("the bind");
    let task = bound.expect("a new task");
    let lease = kernel.claim(task).expect("the claim");
    fixed
        .sandbox
        .fail_next_submit(PortErrorKind::OutcomeUnknown);
    let mut command = vec![COMMAND_V1];
    command.extend(letters("command", 6000));
    let job = kernel.run_tool(&lease, ToolRequest::new(command));
    let job = job.expect("the call");
    let context = kernel.wake_context(task).expect("the context");
    let park = Step::new(
        context.pending_events,
        Vec::new(),
        Vec::new(),
        StepEnd::Park,
    );
    kernel.commit_step(&lease, park).expect("the park");
    drop(kernel);
    drop(opened);
    let walked = |name: &str, worker: &mut Worker, opened: &Opened| {
        let before = fixed.sandbox.submitted().len();
        worker.take_in();
        let made = fixed.sandbox.submitted().len() - before;
        let held = faults(opened);
        let _ = fs::remove_file(dir.join("reads/arm"));
        let state = wait_state(opened, job);
        say(
            dir,
            &format!("walk\t{name} made={made} wait={state} {held}"),
        );
    };
    let worker = |opened: &Opened| {
        let ports = root.ports(opened, &fixed);
        let worker = Worker::new(ports, fixed.runner.clone(), vec![source()], LIMITS);
        worker.expect("a worker")
    };
    let opened = root.open(0);
    let mut first = worker(&opened);
    fs::write(dir.join("reads/arm"), arm).expect("arm the fault");
    walked("faulted", &mut first, &opened);
    root.ahead.store(31_000, Ordering::SeqCst);
    walked("same-handles", &mut first, &opened);
    drop(first);
    drop(opened);
    let opened = root.open(62_000);
    walked("later-start", &mut worker(&opened), &opened);
}

struct ModelPeer {
    said: Arc<Mutex<Vec<RunReply>>>,
    pending: Vec<EventId>,
    called: bool,
}

impl ScriptedPeer for ModelPeer {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        if let Some(reply) = reply {
            let mut said = self.said.lock().unwrap_or_else(PoisonError::into_inner);
            said.push(reply.clone());
        }
        match reply {
            None => PeerMove::Ask(RunRequest::WakeContext),
            Some(RunReply::WakeContext(context)) => {
                self.pending.clone_from(&context.pending_events);
                PeerMove::Ask(RunRequest::ModelCall(b"turn".to_vec()))
            }
            Some(_) if !self.called => {
                self.called = true;
                let handled = self.pending.clone();
                let step = Step::new(handled, Vec::new(), Vec::new(), StepEnd::Finish);
                PeerMove::Ask(RunRequest::CommitStep(step))
            }
            Some(_) => PeerMove::Exit,
        }
    }
}

/// One event run by a peer that makes a model call. Behind the wake context's relay the child puts `filler`
/// payloads of 1 MiB into the event's compartment and arms the fault ahead of the pass that relays the call.
fn child_model(dir: &Path, arm: &str, filler: usize, funded: bool) {
    let root = Root::at(dir, 11);
    let said = Arc::new(Mutex::new(Vec::new()));
    let kept = said.clone();
    let runner = InMemoryRunner::default();
    runner.on_submit(Box::new(move |_| {
        Box::new(ModelPeer {
            said: kept.clone(),
            pending: Vec::new(),
            called: false,
        })
    }));
    let fixed = Fixed {
        runner: Arc::new(runner),
        ..Fixed::default()
    };
    let opened = root.open(0);
    let ports = root.ports(&opened, &fixed);
    let (_, mut scope) = setup::intake_root(&*opened.records).expect("the service's scope");
    let row = opened.records.get(&Key::Scope(scope.id));
    let version = row
        .expect("the scope's row reads")
        .expect("a scope")
        .version();
    if funded {
        scope.budget = Budget::capped_at(Cost::from_billionths(1 << 50));
        let put = Transaction::new().put(Record::Scope(scope), Expect::Version(version));
        assert_eq!(opened.records.commit(put), Ok(()));
    }
    let appended = opened.spool.append(&source(), &arrival("m1", 2000));
    appended.expect("the spool takes the delivery");
    let model = ModelVersion::new("model-1").expect("a model's name");
    let rules = InstructionVersion::new("rules-1").expect("an instruction version");
    let policy = ModelPolicy::new(model, rules, b"rules".to_vec(), 64);
    let worker = Worker::new(ports.clone(), fixed.runner.clone(), vec![source()], LIMITS);
    let worker = worker.expect("a worker");
    let mut worker = worker.with_model(policy, Cost::from_billionths(0));
    let replies = || said.lock().unwrap_or_else(PoisonError::into_inner).len();
    let mut passes = 0;
    while replies() == 0 {
        worker.pass();
        passes += 1;
        assert!(passes < 12, "no wake context in {passes} passes");
    }
    let rows = opened.records.scan(RecordKind::Event);
    let rows = rows.expect("the record store scans its events");
    let compartment = match rows.last().cloned().map(Versioned::into_record) {
        Some(Record::Event(event)) => event.compartment,
        other => panic!("{other:?} under an event key"),
    };
    for number in 0..filler {
        let put = ports
            .blob_store
            .put(compartment, &letters(&format!("filler{number}"), 1 << 20));
        put.expect("the compartment takes the filler");
    }
    fs::write(dir.join("reads/arm"), arm).expect("arm the fault");
    let did = worker.pass().did;
    let refused = match &did {
        PassKind::Relayed(turn) => format!("{:?}", turn.refused),
        other => format!("{other:?}"),
    };
    let reply = said
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(1)
        .cloned();
    let mut reply = format!("{reply:?}");
    reply.truncate(120);
    say(dir, &format!("call\treply={reply} refused={refused}"));
    say(dir, &format!("faults\t{}", faults(&opened)));
    let kinds: Vec<String> = (0..6).map(|_| format!("{:?}", worker.pass().did)).collect();
    let mut kinds = kinds.join(" ");
    kinds.truncate(300);
    say(dir, &format!("passes\t{kinds}"));
    say(dir, &format!("faults\t{}", faults(&opened)));
}

#[test]
fn child_entry() {
    let Some(dir) = std::env::var_os(CHILD).map(PathBuf::from) else {
        return;
    };
    let spec = fs::read_to_string(dir.join("spec")).expect("read the child's spec");
    let lines: Vec<&str> = spec.lines().collect();
    let count = |at: usize| -> usize {
        let word = lines.get(2).and_then(|line| line.split(' ').nth(at));
        word.and_then(|word| word.parse().ok()).unwrap_or(0)
    };
    match lines[0] {
        "loop" => child_loop(&dir, lines[1], count(0), count(1), count(2)),
        "send" => child_send(&dir, lines[1]),
        "resend" => child_resend(&dir, lines[1]),
        "walk" => child_walk(&dir, lines[1]),
        "model" => child_model(&dir, lines[1], count(0), count(1) == 1),
        other => panic!("no child body is named {other}"),
    }
}

/// `READ_FAULT_ROWS` holds rows separated by `;`, each `PLACE|ARM|ARGS|FILL SIZE`. The case prints, for each
/// row, the child's lines, the fault's log, the status word under the fault and the judged root.
#[test]
fn rows_named_by_the_environment() {
    let Ok(rows) = std::env::var("READ_FAULT_ROWS") else {
        return;
    };
    for (number, row) in rows.split(';').enumerate() {
        let parts: Vec<&str> = row.split('|').collect();
        let arm = parts[1].replace("RECORDS", "store.db");
        let name = format!("read-faults-row-{}-{number}", std::process::id());
        let entered = std::env::var_os("READ_FAULT_START").is_some();
        let root = Root::made_with(&name, entered);
        let mut fill = parts.get(3).unwrap_or(&"60 2000").split(' ');
        let mut next = || fill.next().and_then(|word| word.parse().ok());
        let (count, size) = (next().unwrap_or(60), next().unwrap_or(2000));
        assert_eq!(root.fill("f", count, size, 0).status, 0);
        let args: Vec<usize> = parts
            .get(2)
            .unwrap_or(&"")
            .split(' ')
            .flat_map(str::parse)
            .collect();
        let mut fed: Vec<(String, usize)> = Vec::new();
        if let [feed, letters, ..] = args[..] {
            fed.extend((0..feed).map(|at| (format!("n{at}"), letters)));
        }
        let mut ahead = parts.get(4).unwrap_or(&"").split(' ').flat_map(str::parse);
        if let (Some(early), Some(letters)) = (ahead.next(), ahead.next()) {
            let opened = root.open(0);
            for at in 0..early {
                let key = format!("p{at}");
                let appended = opened.spool.append(&source(), &arrival(&key, letters));
                appended.expect("the spool takes the delivery");
                fed.push((key, letters));
            }
        }
        let blob = root.file("blobs");
        let blob = blob.file_name().expect("a file's name").to_string_lossy();
        let arm = arm_at_a_cell(&root, &arm.replace("BLOBS", &blob));
        let spec = format!("{}\n{arm}\n{}", parts[0], parts.get(2).unwrap_or(&""));
        println!("ROW {row}");
        for line in child(&root.dir, &spec) {
            println!("  child  {line}");
        }
        let log = fault_log(&root.dir);
        let passed = log.iter().filter(|line| line.ends_with("pass")).count();
        println!("  log    {} lines, {passed} passed", log.len());
        for line in log.iter().filter(|line| !line.ends_with("pass")).take(6) {
            println!("  log    {line}");
        }
        if std::env::var("READ_FAULT_SHOW").is_ok() {
            log.iter().for_each(|line| println!("  seen   {line}"));
        }
        if root.dir.join("reads/arm").exists() {
            println!("  word   {}", word(&root, "status"));
        }
        let mut keys: Vec<(String, usize)> =
            (0..count).map(|at| (format!("f{at}"), size)).collect();
        keys.extend(fed.iter().cloned());
        if entered {
            let _ = fs::remove_file(root.dir.join("reads/arm"));
            println!("  start  {}", root.start());
        }
        println!("  judged {}", judged(&root, &keys).line());
    }
}

const STORES: &str = "\"status\":\"unhealthy\",\"reason\":\"stores\"";
const HEALTHY: &str = "\"status\":\"healthy\",\"reason\":null";
const FILLED: usize = 60;
const SIZE: usize = 2000;

struct Row {
    root: Root,
    lines: Vec<String>,
    log: Vec<String>,
}

impl Row {
    /// A root with `FILLED` handled deliveries, and the child's loop over it: two more deliveries arrive at
    /// its second idle wait, and `arm` stands behind their appends. `BLOBS` in `arm` names the compartment's
    /// file. `DELIVERIES` selects the fault target for `record_delivery`.
    fn looped(name: &str, arm: &str) -> Self {
        let root = Root::made(name);
        assert_eq!(root.fill("f", FILLED, SIZE, 0).status, 0);
        let blob = root.file("blobs");
        let blob = blob.file_name().expect("a file's name").to_string_lossy();
        let arm = arm.replace("BLOBS", &blob);
        let arm = arm.replace("DELIVERIES", &root.records_at("record_delivery"));
        let lines = child(&root.dir, &format!("loop\n{arm}\n2 {SIZE} 0"));
        let log = fault_log(&root.dir);
        Self { root, lines, log }
    }

    fn said(&self, head: &str) -> &str {
        let found = self.lines.iter().find(|line| line.starts_with(head));
        found.map_or("", |line| &line[head.len()..])
    }

    /// The loop ended with status 1 and the health file reads `unhealthy` with `stores`.
    fn ended_with_stores(&self) -> bool {
        self.said("status\t") == "1" && self.said("health\t").contains(STORES)
    }

    /// The loop ran to its last wait with status 0, the health file and the document read `healthy`, and
    /// no handle holds a fault.
    fn stayed_healthy(&self) -> bool {
        self.said("status\t") == "0"
            && self.said("health\t").contains(HEALTHY)
            && self.said("document\t").contains(HEALTHY)
            && self.said("faults\t") == "records=None blobs=None spool=false producer=false"
    }

    /// The count of the loop's steps that claimed, started, relayed or ended a run.
    fn worked(&self) -> usize {
        let steps = self.lines.iter().filter(|line| line.starts_with("step\t"));
        steps.filter(|line| !line.contains("did: Idle")).count()
    }

    /// The root behind the fault, with each of the 62 deliveries arriving once more.
    fn judged(&self) -> Judged {
        let mut keys: Vec<(String, usize)> =
            (0..FILLED).map(|at| (format!("f{at}"), SIZE)).collect();
        keys.extend([("n0".to_owned(), SIZE), ("n1".to_owned(), SIZE)]);
        judged(&self.root, &keys)
    }
}

const ALL: usize = FILLED + 2;

/// `DELIVERIES` selects the fault target for `record_delivery`, the index that the take-in reads for each
/// arrival.
const DELIVERY_INDEX: &str = "DELIVERIES";

#[test]
fn the_loop_ends_with_stores_where_a_read_of_the_record_stores_file_fails_once() {
    let row = Row::looped(
        "read-faults-records-eio",
        &format!("{DELIVERY_INDEX} eio 1 once"),
    );
    assert_eq!(row.log.len(), 1, "{:?}", row.log);
    assert!(row.ended_with_stores(), "{:?}", row.lines);
    assert!(row.said("faults\t").contains("class: Corrupt, code: 11"));
    let judged = row.judged();
    assert!(judged.whole(ALL), "{}", judged.line());
}

#[test]
fn the_loop_ends_with_stores_where_a_read_of_the_record_stores_file_answers_no_byte() {
    let row = Row::looped(
        "read-faults-records-zero",
        &format!("{DELIVERY_INDEX} zero 1 once"),
    );
    assert_eq!(row.log.len(), 1, "{:?}", row.log);
    assert!(row.ended_with_stores(), "{:?}", row.lines);
    let judged = row.judged();
    assert!(judged.whole(ALL), "{}", judged.line());
}

#[test]
fn the_loop_goes_on_whole_where_a_read_of_the_record_stores_file_answers_half_and_the_rest_reads() {
    let row = Row::looped(
        "read-faults-records-short",
        &format!("{DELIVERY_INDEX} short 1 once"),
    );
    assert_eq!(row.log.len(), 1, "{:?}", row.log);
    assert!(row.stayed_healthy(), "{:?}", row.lines);
    assert_eq!(row.worked(), 8, "{:?}", row.lines);
    let judged = row.judged();
    assert!(judged.whole(ALL), "{}", judged.line());
}

/// What the short end costs today: the engine takes the page's second half as zeros, the loop finishes both
/// deliveries and stays `healthy`, and the index by delivery lacks entries, so that deliveries that arrive
/// again are stored a second time.
#[test]
fn the_loop_stays_healthy_and_loses_index_entries_where_a_read_of_the_record_stores_file_ends_short()
 {
    let row = Row::looped(
        "read-faults-records-cut",
        &format!("{DELIVERY_INDEX} cut 1 once"),
    );
    assert_eq!(row.log.len(), 2, "{:?}", row.log);
    assert!(row.stayed_healthy(), "{:?}", row.lines);
    assert_eq!(row.worked(), 8, "{:?}", row.lines);
    let judged = row.judged();
    assert_ne!(judged.integrity[0], "ok", "{}", judged.line());
    let stored: usize = judged
        .repeated
        .trim_end_matches('!')
        .parse()
        .expect("a count");
    assert!(stored > ALL, "{}", judged.line());
}

#[test]
#[ignore = "fails on main at 97f853ec: the engine reads a page of the record store's file that ends short as a page whose tail is zeros, and the loop commits it back with no fault and no line"]
fn a_read_of_the_record_stores_file_that_ends_short_is_told_or_leaves_the_store_whole() {
    let row = Row::looped(
        "read-faults-records-cut-red",
        &format!("{DELIVERY_INDEX} cut 1 once"),
    );
    assert_eq!(row.log.len(), 2, "{:?}", row.log);
    let judged = row.judged();
    assert!(
        row.ended_with_stores() || judged.whole(ALL),
        "{:?} {}",
        row.lines,
        judged.line()
    );
}

/// The `DELIVERY_INDEX` read returns another page's bytes. After the loop, the index by delivery lacks
/// entries for deliveries the loop accepted, so redelivery produces duplicate stores.
#[test]
fn the_index_by_delivery_loses_entries_where_a_read_of_the_record_stores_file_answers_another_pages_bytes()
 {
    let row = Row::looped(
        "read-faults-records-other",
        &format!("{DELIVERY_INDEX} next 1 once"),
    );
    assert_eq!(row.log.len(), 1, "{:?}", row.log);
    let judged = row.judged();
    assert_ne!(judged.integrity[0], "ok", "{}", judged.line());
    let stored: usize = judged
        .repeated
        .trim_end_matches('!')
        .parse()
        .expect("a count");
    assert!(stored > ALL, "{}", judged.line());
}

#[test]
#[ignore = "fails on main at 99558568: a whole read of the record store's file that returns the next page's bytes at the root of the index by delivery leaves that index without the entries of 60 deliveries, each of them is stored a second time when it arrives again, and the loop stays healthy"]
fn a_read_of_the_record_stores_file_that_answers_another_pages_bytes_leaves_the_store_whole() {
    let row = Row::looped(
        "read-faults-records-other-red",
        &format!("{DELIVERY_INDEX} next 1 once"),
    );
    assert_eq!(row.log.len(), 1, "{:?}", row.log);
    let judged = row.judged();
    println!("WITNESS\t{:?}\t{}\t{:?}", row.log, judged.line(), row.lines);
    assert!(judged.whole(ALL), "{:?} {}", row.lines, judged.line());
}

/// Reads that fail for good with an error number other than `EIO` leave the loop idle and `healthy`: no
/// delivery is taken in, and a later start over whole reads takes both in.
#[test]
fn the_loop_idles_healthy_where_reads_of_the_record_stores_file_fail_for_good_with_another_error() {
    let row = Row::looped("read-faults-records-rest", "store.db errno:116 1 rest");
    assert!(!row.log.is_empty());
    assert!(row.stayed_healthy(), "{:?}", row.lines);
    assert_eq!(row.worked(), 0, "{:?}", row.lines);
    let said = word(&row.root, "status");
    assert!(said.starts_with("status Some(1)"), "{said}");
    let judged = row.judged();
    assert!(judged.whole(ALL), "{}", judged.line());
}

#[test]
fn the_loop_goes_on_whole_where_a_read_of_the_record_stores_log_fails_once() {
    let row = Row::looped("read-faults-records-log", "store.db-wal eio 1 once");
    assert_eq!(row.log.len(), 1, "{:?}", row.log);
    assert!(row.stayed_healthy(), "{:?}", row.lines);
    assert_eq!(row.worked(), 8, "{:?}", row.lines);
    let judged = row.judged();
    assert!(judged.whole(ALL), "{}", judged.line());
}

/// Page 2 of a compartment's file is the root of the table of payloads, which each put reads.
const PAYLOAD_TABLE: &str = "BLOBS@512";

#[test]
fn the_loop_ends_with_stores_where_a_read_of_the_compartments_file_fails_once() {
    let row = Row::looped(
        "read-faults-blobs-eio",
        &format!("{PAYLOAD_TABLE} eio 1 once"),
    );
    assert_eq!(row.log.len(), 1, "{:?}", row.log);
    assert!(row.ended_with_stores(), "{:?}", row.lines);
    assert!(row.said("faults\t").contains("class: Corrupt, code: 11"));
    let judged = row.judged();
    assert!(judged.whole(ALL), "{}", judged.line());
}

/// What the short end costs today: the loop finishes both deliveries and stays `healthy`, and behind it the
/// compartment's file fails the engine's integrity check and payloads of handled events read as errors or
/// as absent.
#[test]
fn the_loop_stays_healthy_and_loses_payloads_where_a_read_of_the_compartments_file_ends_short() {
    let row = Row::looped(
        "read-faults-blobs-cut",
        &format!("{PAYLOAD_TABLE} cut 1 once"),
    );
    assert_eq!(row.log.len(), 2, "{:?}", row.log);
    assert!(row.stayed_healthy(), "{:?}", row.lines);
    assert_eq!(row.worked(), 8, "{:?}", row.lines);
    let judged = row.judged();
    assert_eq!(
        (judged.events, judged.handled),
        (ALL, ALL),
        "{}",
        judged.line()
    );
    assert!(judged.whole < ALL, "{}", judged.line());
    assert_ne!(judged.integrity[1], "ok", "{}", judged.line());
}

#[test]
#[ignore = "fails on main at 97f853ec: the engine reads a page of a compartment's file that ends short as a page whose tail is zeros, and the loop commits it back with no fault and no line"]
fn a_read_of_the_compartments_file_that_ends_short_is_told_or_leaves_the_store_whole() {
    let row = Row::looped(
        "read-faults-blobs-cut-red",
        &format!("{PAYLOAD_TABLE} cut 1 once"),
    );
    assert_eq!(row.log.len(), 2, "{:?}", row.log);
    let judged = row.judged();
    assert!(
        row.ended_with_stores() || judged.whole(ALL),
        "{:?} {}",
        row.lines,
        judged.line()
    );
}

/// The full 512-byte read of `PAYLOAD_TABLE` (page 2) returns page 1's bytes. The put fails with the
/// engine's `Corrupt` code 11, the loop ends with `stores`, and the root remains whole after restart.
#[test]
fn the_loop_ends_with_stores_where_a_read_of_the_compartments_file_answers_another_pages_bytes() {
    let row = Row::looped(
        "read-faults-blobs-other",
        &format!("{PAYLOAD_TABLE} other 1 once"),
    );
    assert_eq!(row.log.len(), 1, "{:?}", row.log);
    assert!(row.ended_with_stores(), "{:?}", row.lines);
    assert!(row.said("faults\t").contains("class: Corrupt, code: 11"));
    let judged = row.judged();
    assert!(judged.whole(ALL), "{}", judged.line());
}

/// Reads that fail for good from the open of the compartment's connection leave the loop idle: the health
/// file and the document read `healthy`, the document's source reads `quiet`, the status word exits 0, and
/// both deliveries stay in the spool until a later start over whole reads.
#[test]
#[ignore = "fails on main at 6b60672a: tod status refuses the root that the harness looped over (the registration names another compartment, grant or publish set); cause not traced"]
fn the_loop_idles_healthy_and_quiet_where_reads_of_the_compartments_file_fail_for_good() {
    let row = Row::looped("read-faults-blobs-rest", "BLOBS eio 1 rest");
    assert!(!row.log.is_empty());
    assert!(row.stayed_healthy(), "{:?}", row.lines);
    assert_eq!(row.worked(), 0, "{:?}", row.lines);
    let document = row.said("document\t");
    assert!(document.contains("\"state\":\"quiet\""), "{document}");
    assert!(document.contains("\"pending\":0"), "{document}");
    let said = word(&row.root, "status");
    assert!(said.starts_with("status Some(0)"), "{said}");
    assert!(said.contains("state=quiet"), "{said}");
    let judged = row.judged();
    assert!(judged.whole(ALL), "{}", judged.line());
}

#[test]
#[ignore = "fails on main at 99558568: where each put of a compartment fails at a read, the loop idles with healthy in the health file and quiet in the document, whose count of unread deliveries stands at 2; the status word refuses the harness's root and is left out of the reading"]
fn reads_of_the_compartments_file_that_fail_for_good_are_told_by_a_line() {
    let row = Row::looped("read-faults-blobs-rest-red", "BLOBS eio 1 rest");
    assert!(!row.log.is_empty());
    let said = word(&row.root, "status");
    let refused_the_root = said.contains("the registration names another");
    let told = row.ended_with_stores()
        || !row.said("document\t").contains("\"state\":\"quiet\"")
        || !(said.starts_with("status Some(0)") || refused_the_root);
    println!(
        "WITNESS\tended_with_stores={}\t{}\t{said}\t{:?}",
        row.ended_with_stores(),
        row.said("document\t"),
        row.lines
    );
    assert!(told, "{:?} {said}", row.lines);
}

/// The first read of a compartment's log in a start is the one byte by which its first put tells a log that
/// holds bytes.
#[test]
fn the_loop_ends_with_stores_where_the_first_read_of_the_compartments_log_fails() {
    let row = Row::looped("read-faults-blobs-log", "BLOBS-wal eio 1 once");
    assert_eq!(row.log.len(), 1, "{:?}", row.log);
    assert!(row.ended_with_stores(), "{:?}", row.lines);
    assert!(row.said("faults\t").contains("class: Io, code: 5"));
    let judged = row.judged();
    assert!(judged.whole(ALL), "{}", judged.line());
}

#[test]
fn the_loop_ends_with_stores_where_a_read_of_the_spools_log_fails_once() {
    let row = Row::looped("read-faults-spool-log", "spool.db-wal eio 1 once");
    assert_eq!(row.log.len(), 1, "{:?}", row.log);
    assert!(row.ended_with_stores(), "{:?}", row.lines);
    assert!(row.said("faults\t").contains("spool=true"));
    assert!(row.said("document\t").contains("\"state\":\"unreadable\""));
    let judged = row.judged();
    assert!(judged.whole(ALL), "{}", judged.line());
}

const STANDING: usize = 3;
const LONG: usize = 16_000;

fn arm_at_a_cell(root: &Root, arm: &str) -> String {
    let Some((head, rest)) = arm.split_once("@CELL:") else {
        return arm.to_owned();
    };
    let (cell, tail) = rest.split_once(' ').expect("an answer behind the cell");
    let (which, key) = cell.split_once(':').expect("a cell and a key");
    let bytes = fs::read(root.file("spool")).expect("read the spool's file");
    let mut log = root.file("spool").into_os_string();
    log.push("-wal");
    let log = fs::read(log).unwrap_or_default();
    let needle = format!("{key}feed.mail");
    let newest = log
        .windows(needle.len())
        .rposition(|window| window == needle.as_bytes());
    if let Some(row) = newest.filter(|_| which == "key" || which == "kind") {
        let at = if which == "key" {
            row + key.len() - 1
        } else {
            row + key.len() + 1
        };
        let page = 32 + (at - 32) / 4120 * 4120 + 24;
        assert!(at >= page, "the cell stands in a frame's page");
        let number =
            |at: usize| u32::from_be_bytes([log[at], log[at + 1], log[at + 2], log[at + 3]]);
        let main = (number(page - 24) as usize - 1) * 4096;
        let tail = tail.replacen("flip", &format!("flip:{}", at - page), 1);
        return format!("{head}@{main} {tail}");
    }
    let find = |from: usize, needle: &str| {
        let found = bytes[from..]
            .windows(needle.len())
            .position(|window| window == needle.as_bytes());
        from + found.unwrap_or_else(|| panic!("{needle} in the spool's file"))
    };
    let row = find(0, &needle);
    let at = match which {
        "key" => row + key.len() - 1,
        "kind" => row + key.len() + 1,
        _ => find(row, &format!("{key}:")) + 8,
    };
    let tail = tail.replacen("flip", &format!("flip:{}", at % 4096), 1);
    format!("{head}@{} {tail}", at / 4096 * 4096)
}

impl Row {
    fn standing(name: &str, arm: &str) -> Self {
        let root = Root::made(name);
        assert_eq!(root.fill("f", FILLED, SIZE, 0).status, 0);
        let opened = root.open(0);
        for at in 0..STANDING {
            let appended = opened
                .spool
                .append(&source(), &arrival(&format!("p{at}"), LONG));
            appended.expect("the spool takes the delivery");
        }
        drop(opened);
        let arm = arm_at_a_cell(&root, arm);
        let lines = child(&root.dir, &format!("loop\n{arm}\n0 0 2"));
        let log = fault_log(&root.dir);
        Self { root, lines, log }
    }

    fn judged_standing(&self) -> Judged {
        let mut keys: Vec<(String, usize)> =
            (0..FILLED).map(|at| (format!("f{at}"), SIZE)).collect();
        keys.extend((0..STANDING).map(|at| (format!("p{at}"), LONG)));
        judged(&self.root, &keys)
    }
}

const PAYLOAD_PAGE: &str = "spool.db@45056";

#[test]
fn the_loop_stores_an_event_of_other_bytes_where_a_read_of_the_spools_file_answers_another_pages_bytes()
 {
    let row = Row::standing(
        "read-faults-spool-other",
        &format!("{PAYLOAD_PAGE} other 1 once"),
    );
    assert_eq!(row.log.len(), 1, "{:?}", row.log);
    assert!(row.stayed_healthy(), "{:?}", row.lines);
    let judged = row.judged_standing();
    assert_eq!(judged.other, 1, "{}", judged.line());
    assert_eq!(judged.events, FILLED + STANDING, "{}", judged.line());
    assert!(judged.integrity.iter().all(|answer| answer == "ok"));
}

#[test]
#[ignore = "fails on main at 97f853ec: a whole read of the spool's file that returns another page's bytes inside a standing delivery's payload becomes an event whose bytes no producer appended, and the loop stays healthy"]
fn a_read_of_the_spools_file_that_answers_another_pages_bytes_inside_a_payload_stores_no_event_of_other_bytes()
 {
    let row = Row::standing(
        "read-faults-spool-other-red",
        &format!("{PAYLOAD_PAGE} other 1 once"),
    );
    assert_eq!(row.log.len(), 1, "{:?}", row.log);
    let judged = row.judged_standing();
    assert!(
        judged.whole(FILLED + STANDING),
        "{:?} {}",
        row.lines,
        judged.line()
    );
}

#[test]
fn the_loop_takes_a_delivery_in_under_another_key_where_a_read_of_the_spools_file_changes_a_byte_of_its_key()
 {
    let row = Row::standing("read-faults-spool-key", "spool.db@CELL:key:p1 flip 1 once");
    assert_eq!(row.log.len(), 1, "{:?}", row.log);
    assert!(row.stayed_healthy(), "{:?}", row.lines);
    let judged = row.judged_standing();
    assert_eq!(judged.other, 0, "{}", judged.line());
    assert_eq!(
        judged.repeated,
        (FILLED + STANDING + 1).to_string(),
        "{}",
        judged.line()
    );
}

#[test]
#[ignore = "fails on main at 97f853ec: a read of the spool's file that changes one byte of a standing delivery's key is taken in under that other key, and the delivery's own key is stored a second time when it arrives again"]
fn a_read_of_the_spools_file_that_changes_a_byte_of_a_standing_deliverys_key_leaves_the_root_whole()
{
    let row = Row::standing(
        "read-faults-spool-key-red",
        "spool.db@CELL:key:p1 flip 1 once",
    );
    assert_eq!(row.log.len(), 1, "{:?}", row.log);
    let judged = row.judged_standing();
    assert!(
        judged.whole(FILLED + STANDING),
        "{:?} {}",
        row.lines,
        judged.line()
    );
}

impl Row {
    /// A root with `FILLED` handled deliveries, and one verb's child over it under `arm`.
    fn verb(name: &str, place: &str, arm: &str) -> Self {
        let root = Root::made(name);
        assert_eq!(root.fill("f", FILLED, SIZE, 0).status, 0);
        let blob = root.file("blobs");
        let blob = blob.file_name().expect("a file's name").to_string_lossy();
        let arm = arm.replace("BLOBS", &blob);
        let arm = if arm.contains("RECORD_KEYS") {
            arm.replace("RECORD_KEYS", &root.records_at("sqlite_autoindex_record_1"))
        } else {
            arm
        };
        let lines = child(&root.dir, &format!("{place}\n{arm}\n3 1"));
        let log = fault_log(&root.dir);
        Self { root, lines, log }
    }

    /// The child's lines that start with `head`, each with `head` cut off.
    fn all(&self, head: &str) -> Vec<&str> {
        let lines = self.lines.iter().filter(|line| line.starts_with(head));
        lines.map(|line| &line[head.len()..]).collect()
    }
}

const NO_FAULT: &str = "records=None blobs=None spool=false";

/// Told to the caller and by the handle's fault: the send answers `Unavailable` ahead of its mark, and the
/// faulted handle answers the next send so too.
#[test]
fn a_send_answers_unavailable_and_sets_the_fault_where_a_read_of_the_record_stores_file_fails_once()
{
    let row = Row::verb("read-faults-send-eio", "send", "store.db eio 1 once");
    assert_eq!(row.log.len(), 1, "{:?}", row.log);
    let sends = row.all("send\t");
    assert_eq!(sends, ["Err(Unavailable)", "Err(Unavailable)"]);
    assert!(row.said("faults\t").contains("class: Corrupt, code: 11"));
    assert_eq!(row.said("operation\t"), "Intended");
}

/// Told to the caller and retried by it: an error number other than `EIO` sets no fault, and the next send
/// confirms.
#[test]
fn a_send_confirms_at_the_next_send_where_a_read_of_the_record_stores_file_fails_with_another_error()
 {
    let row = Row::verb(
        "read-faults-send-errno",
        "send",
        "store.db errno:116 1 once",
    );
    assert_eq!(row.log.len(), 1, "{:?}", row.log);
    let sends = row.all("send\t");
    assert_eq!(sends, ["Err(Unavailable)", "Ok(Confirmed)"]);
    assert_eq!(row.said("faults\t"), NO_FAULT);
    assert_eq!(row.said("operation\t"), "Confirmed");
}

/// What the short end costs a send today: a row that stands reads absent from the page that the engine
/// keeps. Each send answers that no task stands at the id, or that the scope may publish nowhere, and the
/// handle holds no fault.
#[test]
fn a_send_reads_a_standing_row_as_absent_where_a_read_of_the_record_stores_file_ends_short() {
    let row = Row::verb("read-faults-send-cut", "send", "RECORD_KEYS cut 1 once");
    assert_eq!(row.log.len(), 2, "{:?}", row.log);
    let mut sends = row.all("send\t");
    sends.push(row.said("behind\t"));
    let absent =
        |sent: &&str| sent.starts_with("Err(NotFound(Task(") || *sent == "Err(Denied(Publish))";
    assert!(sends.iter().all(absent), "{sends:?}");
    assert_eq!(row.said("faults\t"), NO_FAULT);
}

/// Told by the handle's fault and retried: a failed read of the stored command leaves the call unmade at
/// that walk, and the walk a lease term later makes it on the same handles.
#[test]
fn the_walk_makes_a_parked_call_a_lease_term_later_where_a_read_of_its_command_fails_once() {
    let row = Row::verb("read-faults-walk-eio", "walk", "BLOBS eio 6 once");
    assert_eq!(row.log.len(), 1, "{:?}", row.log);
    let walks = row.all("walk\t");
    assert!(
        walks[0].starts_with("faulted made=0 wait=Open"),
        "{walks:?}"
    );
    assert!(walks[0].contains("class: Corrupt, code: 11"), "{walks:?}");
    assert!(
        walks[1].starts_with("same-handles made=1 wait=Open"),
        "{walks:?}"
    );
}

/// Told to the run with the word of a request that can never pass, and by the handle's fault.
#[test]
fn a_model_call_is_told_invalid_where_a_read_of_the_compartments_file_fails_once() {
    let row = Row::verb("read-faults-model-eio", "model", "BLOBS eio 1 once");
    assert_eq!(row.log.len(), 1, "{:?}", row.log);
    let call = row.said("call\t");
    assert!(call.starts_with("reply=Some(Refused(Invalid))"), "{call}");
    assert!(
        call.contains("Trace(Port(PortError { kind: Unavailable"),
        "{call}"
    );
    assert!(row.said("faults\t").contains("class: Corrupt, code: 11"));
}

/// The scope that the service's set-up registers holds a budget of 0, so a run's model call over it is
/// refused for its budget.
#[test]
fn a_model_call_over_the_scope_of_the_services_set_up_is_denied_for_its_budget() {
    let root = Root::made("read-faults-model-budget");
    let lines = child(&root.dir, "model\nstore.db eio 999999 once\n0 0");
    let call = lines.iter().find(|line| line.starts_with("call\t"));
    let call = call.expect("the call's line");
    assert!(call.contains("reply=Some(Refused(Denied))"), "{call}");
    assert!(call.contains("refused=Some(Denied(Budget))"), "{call}");
}

impl Root {
    /// One start of the service through its entry with no reference of a key: a start whose reads of the
    /// stores pass ends at the listener, and one whose reads fail ends ahead of it. Returns the status and
    /// the health file's line.
    fn start(&self) -> String {
        let host = Host {
            store_clock: Arc::new(tod_store_sqlite::system_clock),
            wait: Box::new(|_| Woke::Done),
            wake: Arc::new(|| {}),
            stops: quiet(),
            fns: fns(),
            read_deadline: READ_DEADLINE,
            read_wait: Box::new(tod_reference_reader::Ended::within),
        };
        let references = References {
            key: None,
            chain: None,
            anchor: None,
        };
        let words: Vec<OsString> = LINE.iter().map(OsString::from).collect();
        let root = self.dir.join("root");
        let status = entry(words, &root, host, references, Path::new("/bin/false"));
        let health = fs::read_to_string(self.layout.health()).unwrap_or_default();
        let reason = health.split("\"reason\":").nth(1).unwrap_or("");
        let reason = reason.split(',').next().unwrap_or("");
        format!("status {status} reason {reason}")
    }
}

/// A root that the service's entry starts over, with `FILLED` handled deliveries, whose `store` file the
/// `truncate` command then shortens by `bytes` with every handle closed.
fn a_root_whose_file_lost_its_tail(name: &str, store: &str, bytes: u64) -> Root {
    let root = Root::made_with(name, true);
    assert_eq!(root.fill("f", FILLED, SIZE, 0).status, 0);
    strike(&root.dir, &root, &format!("tail {store} {bytes}"));
    root
}

/// Told to a start: the record store's open compares its file's length with the page count.
#[test]
fn a_start_ends_with_stores_over_a_record_store_whose_file_lost_its_last_page() {
    let root = a_root_whose_file_lost_its_tail("read-faults-tail-records", "records", 4096);
    assert_eq!(root.start(), "status 1 reason \"stores\"");
}

/// Told to a start: its read of the empty payload meets a compartment whose file lost a whole page.
#[test]
fn a_start_ends_with_stores_over_a_compartment_whose_file_lost_its_last_page() {
    let root = a_root_whose_file_lost_its_tail("read-faults-tail-blobs-page", "blobs", 512);
    assert_eq!(root.start(), "status 1 reason \"stores\"");
}

#[test]
#[ignore = "fails on main at 97f853ec: the blob store admits a compartment whose file ends inside a page, and the start's reads of the stores pass"]
fn a_start_ends_with_stores_over_a_compartment_whose_file_lost_half_a_page() {
    let root = a_root_whose_file_lost_its_tail("read-faults-tail-blobs-half-red", "blobs", 256);
    assert_eq!(root.start(), "status 1 reason \"stores\"");
}

fn operation_state(opened: &Opened, id: tod_core::records::OperationId) -> String {
    match opened.records.get(&Key::Operation(id)) {
        Ok(Some(row)) => match row.into_record() {
            Record::Operation(operation) => format!("{:?}", operation.state),
            other => format!("{other:?}"),
        },
        other => format!("{other:?}"),
    }
}

/// `AnswersNoReceipt` simulates a lost receipt: `deliver` returns `Unavailable` after the write lands, and
/// `lookup` can recover the receipt from the wrapped destination.
struct AnswersNoReceipt(Arc<dyn Destination>);

impl Destination for AnswersNoReceipt {
    fn deliver(&self, operation: &Operation, payload: &[u8]) -> Result<Receipt, PortError> {
        self.0.deliver(operation, payload)?;
        Err(PortError::new(PortErrorKind::Unavailable, "no receipt"))
    }

    fn lookup(&self, operation: &Operation) -> Result<Option<Receipt>, PortError> {
        self.0.lookup(operation)
    }
}

/// `child_resend` simulates a lost receipt for an effect already recorded in the sink.
fn child_resend(dir: &Path, arm: &str) {
    let root = Root::at(dir, 11);
    let sink = root.layout.data().join(SINK);
    let lines = || {
        let text = fs::read(&sink).expect("read the sink");
        text.iter().filter(|byte| **byte == b'\n').count()
    };
    let opened = root.open(0);
    let kernel = Kernel::new(root.ports(&opened, &Fixed::default()), worker_id());
    let appended = opened.spool.append(&source(), &arrival("s1", 2000));
    appended.expect("the spool takes the delivery");
    let took = kernel.intake(&source(), 8).expect("the take-in");
    let bound = kernel.bind(took.stored[0]).expect("the bind");
    let lease = kernel.claim(bound.expect("a new task"));
    let lease = lease.expect("the claim");
    let kind = EffectKind::new("comment").expect("an effect's kind");
    let effect = EffectRequest::new(kind, tracker(), letters("effect", 6000));
    let id = kernel.request_effect(&lease, effect).expect("the intent");
    drop(kernel);
    drop(opened);
    let opened = root.open(0);
    let mut ports = root.ports(&opened, &Fixed::default());
    ports.destination = Arc::new(AnswersNoReceipt(ports.destination.clone()));
    let kernel = Kernel::new(ports, worker_id());
    let sent = kernel.dispatch(&lease, id);
    drop(kernel);
    drop(opened);
    let opened = root.open(0);
    let state = operation_state(&opened, id);
    drop(opened);
    say(dir, &format!("sent\t{sent:?}"));
    say(dir, &format!("first\t{state} lines={}", lines()));
    if state != "Dispatched" {
        return;
    }
    let _ = fs::remove_file(dir.join("reads/log"));
    let opened = root.open(0);
    let kernel = Kernel::new(root.ports(&opened, &Fixed::default()), worker_id());
    fs::write(dir.join("reads/arm"), arm).expect("arm the fault");
    say(dir, &format!("send\t{:?}", kernel.dispatch(&lease, id)));
    say(dir, &format!("send\t{:?}", kernel.dispatch(&lease, id)));
    let _ = fs::remove_file(dir.join("reads/arm"));
    say(dir, &format!("behind\t{:?}", kernel.dispatch(&lease, id)));
    let state = operation_state(&opened, id);
    say(dir, &format!("operation\t{state} lines={}", lines()));
    say(dir, &format!("faults\t{}", faults(&opened)));
}

/// The control of the two cases behind it, and the retried end: with the effect's line in the sink and its
/// operation `Dispatched`, a send whose read of the sink fails answers `Unavailable`, and the next send finds
/// the line and confirms with one line in the sink.
#[test]
fn a_send_confirms_at_the_next_send_where_a_read_of_the_sink_fails_once() {
    let row = Row::verb("read-faults-sink-eio", "resend", "sink.jsonl eio 1 once");
    assert_eq!(row.said("first\t"), "Dispatched lines=1", "{:?}", row.lines);
    assert_eq!(row.log.len(), 1, "{:?}", row.log);
    assert_eq!(row.all("send\t"), ["Err(Unavailable)", "Ok(Confirmed)"]);
    assert_eq!(row.said("operation\t"), "Confirmed lines=1");
}

/// What a sink that reads as empty costs today: the send finds no line for its operation, appends a second
/// one and answers `Confirmed`.
#[test]
fn a_send_appends_a_second_line_where_every_read_of_the_sink_answers_no_byte() {
    let row = Row::verb("read-faults-sink-zero", "resend", "sink.jsonl zero 1 rest");
    assert_eq!(row.said("first\t"), "Dispatched lines=1");
    assert!(!row.log.is_empty());
    assert_eq!(row.all("send\t"), ["Ok(Confirmed)", "Ok(Confirmed)"]);
    assert_eq!(row.said("operation\t"), "Confirmed lines=2");
    assert_eq!(row.said("faults\t"), NO_FAULT);
}

#[test]
#[ignore = "fails on main at 97f853ec: a send whose reads of the sink answer no byte appends a second line for an operation whose line stands, and answers Confirmed"]
fn a_send_leaves_one_line_in_the_sink_where_every_read_of_it_answers_no_byte() {
    let row = Row::verb(
        "read-faults-sink-zero-red",
        "resend",
        "sink.jsonl zero 1 rest",
    );
    assert_eq!(row.said("first\t"), "Dispatched lines=1");
    assert!(
        row.said("operation\t").ends_with("lines=1"),
        "{:?}",
        row.lines
    );
}
