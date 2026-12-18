#![allow(
    dead_code,
    reason = "each test binary takes the part of the support it needs"
)]

use std::ffi::OsString;
use std::fs;
use std::io::{BufRead, ErrorKind, Read, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use tod::operator;
use tod::serve::Tls;
use tod::serve::host::{HostFns, XFS};
use tod::serve::layout::{Layout, SPOOL};
use tod::serve::run::{Stepped, Wait, Woke};
use tod::serve::stop::Stop;
use tod::serve::wire::{self, Wired};
use tod::serve::{Host, Stops};
use tod::stores;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::clock::InMemoryClock;
use tod_core::ports::compute::InMemoryCompute;
use tod_core::ports::destination::InMemoryDestination;
use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::ports::intake::{Arrival, InMemoryIntake};
use tod_core::ports::model_access::InMemoryModelAccess;
use tod_core::ports::record_store::{Record, RecordKind, RecordStore};
use tod_core::ports::sandbox::InMemorySandbox;
use tod_core::ports::wiring::Ports;
use tod_core::records::{
    ContentHash, DeliveryId, DeliveryKey, Event, EventKind, EventStatus, SourceId, Task, TaskState,
    Timestamp,
};
use tod_intake_spool::IntakeSpool;
use tod_store_sqlite::{HostClock, SqliteStore};

use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair};
use rustls::pki_types::CertificateDer;

pub const LINE: [&str; 10] = [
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

pub const START: u64 = 1_750_000_000_000;

pub const DEADLINE: Duration = Duration::from_secs(60);

pub fn words(line: &[&str]) -> Vec<OsString> {
    line.iter().map(OsString::from).collect()
}

pub fn line() -> Vec<OsString> {
    words(&LINE)
}

pub struct Case {
    dir: PathBuf,
    made: (u64, u64),
}

impl Case {
    pub fn new(name: &str) -> Self {
        let root =
            fs::canonicalize(env!("CARGO_TARGET_TMPDIR")).expect("the scratch root resolves");
        let scratch = stores::Scratch::new(&root, name).expect("a new case directory");
        let dir = scratch.path().to_path_buf();
        let made = fs::symlink_metadata(&dir).expect("the case directory reads");
        Self {
            dir,
            made: (made.dev(), made.ino()),
        }
    }

    pub fn root(&self) -> &Path {
        &self.dir
    }

    pub fn layout(&self) -> Layout {
        Layout::new(&self.dir).expect("the case root resolves")
    }

    pub fn finish(self) {
        self.unreplaced();
        fs::remove_dir_all(&self.dir).expect("the case's directory is removed");
    }

    pub fn finish_empty(self, child: &str) {
        self.unreplaced();
        let inner = self.dir.join(child);
        fs::remove_dir(&inner).expect("the case's one directory is empty and removed");
        fs::remove_dir(&self.dir).expect("the case's directory is empty and removed");
    }

    fn unreplaced(&self) {
        let found = fs::symlink_metadata(&self.dir).expect("the case directory reads");
        assert!(
            found.is_dir() && (found.dev(), found.ino()) == self.made,
            "{} is another directory than the one the case made",
            self.dir.display()
        );
    }
}

#[derive(Clone)]
pub struct StoreClock(Arc<AtomicU64>);

impl StoreClock {
    pub fn at(millis: u64) -> Self {
        Self(Arc::new(AtomicU64::new(millis)))
    }

    pub fn host(&self) -> HostClock {
        let reading = Arc::clone(&self.0);
        Arc::new(move || Timestamp::from_millis(reading.load(Ordering::SeqCst)))
    }

    pub fn now(&self) -> u64 {
        self.0.load(Ordering::SeqCst)
    }

    pub fn advance(&self, millis: u64) {
        self.0.fetch_add(millis, Ordering::SeqCst);
    }
}

pub fn stops(hook: impl Fn(Stop<'_>) + Send + Sync + 'static) -> Stops {
    Arc::new(hook)
}

pub fn no_stops() -> Stops {
    stops(|_| {})
}

/// `waived` reports `arm` as passed over on stderr when `key` matches a trimmed, comma-separated entry in
/// `TOD_SERVE_WAIVED_ARMS`. Otherwise it panics with a message that names the variable, the key and the arm.
pub fn waived(key: &str, arm: &str) {
    let keys = std::env::var("TOD_SERVE_WAIVED_ARMS").unwrap_or_default();
    let listed = keys.split(',').any(|field| field.trim() == key);
    assert!(
        listed,
        "TOD_SERVE_WAIVED_ARMS does not list the key {key}: {arm}"
    );
    eprintln!("passed over: {arm}");
}

/// Steps between two waits past this count fail the case, so a loop that spins ends red.
pub const SPIN: usize = 64;

/// A wait and stop points with a guard on spinning: each wait resets a count of steps, and a step past `SPIN`
/// panics.
pub fn guarded(mut wait: Wait, stops: Stops) -> (Wait, Stops) {
    let steps = Arc::new(AtomicU64::new(0));
    let counted = Arc::clone(&steps);
    let guarded: Stops = Arc::new(move |stop: Stop<'_>| {
        if let Stop::Stepped(_) = stop {
            let count = counted.fetch_add(1, Ordering::SeqCst) + 1;
            assert!(
                count <= SPIN as u64,
                "the loop took {count} steps with no wait"
            );
        }
        stops(stop);
    });
    let done = Arc::new(AtomicBool::new(false));
    let reset: Wait = Box::new(move |period| {
        assert!(
            !done.load(Ordering::SeqCst),
            "the loop waited again after its wait answered done"
        );
        steps.store(0, Ordering::SeqCst);
        let woke = wait(period);
        done.store(woke == Woke::Done, Ordering::SeqCst);
        woke
    });
    (reset, guarded)
}

pub fn host(clock: &StoreClock, wait: Wait, stops: Stops) -> Host {
    let (wait, stops) = guarded(wait, stops);
    Host {
        store_clock: clock.host(),
        wait,
        stops,
        fns: fns(),
    }
}

pub fn fns() -> HostFns {
    HostFns {
        file_system: |_| Some(XFS.to_owned()),
        umask: || Some(0o022),
        sync: fs::File::sync_all,
    }
}

pub fn private_dirs(dir: &Path) {
    use std::os::unix::fs::DirBuilderExt;
    let mut made = fs::DirBuilder::new();
    made.recursive(true).mode(0o700);
    made.create(dir).expect("the directories are made");
}

pub fn done_at_first_wait() -> Wait {
    Box::new(|_| Woke::Done)
}

#[derive(Debug, Clone)]
pub enum Seen {
    Stepped(Stepped),
    Waited(Duration),
}

#[derive(Clone, Default)]
pub struct Log(Arc<Mutex<Vec<Seen>>>);

impl Log {
    pub fn stops(&self) -> Stops {
        let log = self.clone();
        stops(move |stop| {
            if let Stop::Stepped(stepped) = stop {
                log.push(Seen::Stepped(stepped.clone()));
            }
        })
    }

    pub fn wait(&self, mut then: impl FnMut(usize) -> Woke + Send + 'static) -> Wait {
        let log = self.clone();
        Box::new(move |period| {
            log.push(Seen::Waited(period));
            let seen = log.seen();
            then(
                seen.iter()
                    .filter(|seen| matches!(seen, Seen::Waited(_)))
                    .count(),
            )
        })
    }

    fn push(&self, seen: Seen) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(seen);
    }

    pub fn seen(&self) -> Vec<Seen> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn steps(&self) -> Vec<Stepped> {
        let seen = self.seen().into_iter();
        seen.filter_map(|seen| match seen {
            Seen::Stepped(stepped) => Some(stepped),
            Seen::Waited(_) => None,
        })
        .collect()
    }
}

pub fn arrival(id: &str) -> Arrival {
    let envelope =
        format!(r#"{{"v":1,"feed":"mail","port":"p","source":"s","id":"{id}","at":1,"body":"b"}}"#);
    let key = DeliveryKey::new(id).expect("a delivery key");
    let kind = EventKind::new("feed.mail").expect("an event kind");
    Arrival::new(key, kind, Vec::new(), envelope.into_bytes())
}

pub fn append(layout: &Layout, ids: &[&str]) {
    let spool = IntakeSpool::open(&layout.data().join(SPOOL)).expect("the case's spool handle");
    for id in ids {
        spool
            .append(&source(), &arrival(id))
            .expect("the append returns");
    }
}

pub fn open_records(layout: &Layout, clock: &StoreClock) -> SqliteStore {
    stores::open_on(layout.data(), clock.host())
        .expect("the stores open")
        .records
}

pub fn rows(records: &dyn RecordStore, kind: RecordKind) -> Vec<Record> {
    let rows = records.scan(kind).expect("a scan");
    rows.into_iter().map(|row| row.into_record()).collect()
}

/// `versioned` returns the rows of every record kind in `RecordKind::ALL` order, each with its version.
pub fn versioned(records: &dyn RecordStore) -> Vec<Vec<tod_core::ports::record_store::Versioned>> {
    let kinds = RecordKind::ALL.into_iter();
    kinds
        .map(|kind| records.scan(kind).expect("a scan"))
        .collect()
}

pub fn events(records: &dyn RecordStore) -> Vec<Event> {
    let rows = rows(records, RecordKind::Event).into_iter();
    rows.map(|row| match row {
        Record::Event(event) => event,
        other => panic!("{other:?} under an event key"),
    })
    .collect()
}

pub fn tasks(records: &dyn RecordStore) -> Vec<Task> {
    let rows = rows(records, RecordKind::Task).into_iter();
    rows.map(|row| match row {
        Record::Task(task) => task,
        other => panic!("{other:?} under a task key"),
    })
    .collect()
}

pub fn ended(records: &dyn RecordStore, count: usize) {
    let events = events(records);
    assert_eq!(events.len(), count, "{events:?}");
    assert!(
        events
            .iter()
            .all(|event| event.status == EventStatus::Handled),
        "{events:?}"
    );
    let tasks = tasks(records);
    assert_eq!(tasks.len(), count, "{tasks:?}");
    assert!(
        tasks.iter().all(|task| task.state == TaskState::Done),
        "{tasks:?}"
    );
}

pub fn delivered(layout: &Layout, clock: &StoreClock, ids: &[&str]) {
    let arrivals: Vec<_> = ids
        .iter()
        .map(|&id| {
            let item = arrival(id);
            assert_eq!(item.key().as_str(), id, "the fixture's delivery key");
            item
        })
        .collect();
    delivered_arrivals(layout, clock, &arrivals);
}

pub fn delivered_arrivals(layout: &Layout, clock: &StoreClock, arrivals: &[Arrival]) -> Vec<Event> {
    let opened = stores::open_on(layout.data(), clock.host()).expect("the stores open");
    ended(&opened.records, arrivals.len());
    let (events, tasks) = (events(&opened.records), tasks(&opened.records));
    for expected in arrivals {
        let id = expected.key().as_str();
        let key = expected.key().clone();
        let delivery = DeliveryId::new(SourceId::new("intake").expect("a source"), key);
        let found: Vec<&Event> = events
            .iter()
            .filter(|event| event.delivery_id == delivery)
            .collect();
        assert_eq!(found.len(), 1, "{id}: {events:?}");
        let event = found[0];
        assert_eq!(event.kind.as_str(), "feed.mail", "{id}");
        assert_eq!(
            event.payload_hash,
            ContentHash::of(expected.payload()),
            "{id}"
        );
        let task = event.task.expect("a bound event");
        let bound: Vec<&Task> = tasks.iter().filter(|done| done.id == task).collect();
        assert_eq!(bound.len(), 1, "{id}: the event's own task: {tasks:?}");
        let stored = opened.blobs.get(event.compartment, &event.payload_hash);
        assert_eq!(
            stored.expect("a read").as_deref(),
            Some(expected.payload()),
            "{id}: the payload's bytes"
        );
    }
    events
}

pub fn health(layout: &Layout) -> serde_json::Value {
    read_health(layout).expect("the pasted line parses as JSON")
}

pub fn read_health(layout: &Layout) -> serde_json::Result<serde_json::Value> {
    let text = fs::read_to_string(layout.health()).expect("the health file reads");
    let pasted = text.lines().collect::<Vec<_>>().join(" ");
    serde_json::from_str(&pasted)
}

pub fn status(layout: &Layout) -> (String, serde_json::Value) {
    let file = health(layout);
    let status = file["status"].as_str().expect("a status").to_owned();
    (status, file["reason"].clone())
}

pub fn inode(path: &Path) -> u64 {
    fs::symlink_metadata(path).expect("the name reads").ino()
}

pub fn listing(dir: &Path) -> Vec<(String, u64)> {
    let mut names: Vec<(String, u64)> = fs::read_dir(dir)
        .expect("a listing")
        .map(|entry| {
            let entry = entry.expect("an entry");
            let name = entry.file_name().into_string().expect("a UTF-8 name");
            (name, inode(&entry.path()))
        })
        .collect();
    names.sort();
    names
}

pub fn source() -> SourceId {
    SourceId::new("intake").expect("the source's name")
}

pub fn operator_ports(layout: &Layout, clock: &StoreClock) -> Ports {
    let opened = stores::open_on(layout.data(), clock.host()).expect("the stores open");
    let compute = Arc::new(InMemoryCompute::default());
    Ports {
        record_store: Arc::new(opened.records),
        blob_store: Arc::new(opened.blobs),
        clock: Arc::new(InMemoryClock::new(Timestamp::from_millis(0))),
        entropy: Arc::new(InMemoryEntropy::new(0)),
        intake: Arc::new(InMemoryIntake::new()),
        destination: Arc::new(InMemoryDestination::new()),
        sandbox: Arc::new(InMemorySandbox::new(compute.clone())),
        compute,
        model_access: Arc::new(InMemoryModelAccess::default()),
    }
}

pub fn pause(layout: &Layout, clock: &StoreClock) {
    operator::pause(&operator_ports(layout, clock)).expect("the pause commits");
}

pub fn resume(layout: &Layout, clock: &StoreClock) {
    operator::resume(&operator_ports(layout, clock)).expect("the resume commits");
}

pub fn wired(case: &Case, clock: &StoreClock) -> Wired {
    wired_at(case.root(), clock)
}

pub fn wired_at(root: &Path, clock: &StoreClock) -> Wired {
    let args = tod::serve::args::parse(line()).expect("the deployment's line");
    let wired = wire::wire(&args, root, &clock.host(), &no_stops(), tls(), fns());
    wired.expect("the root wires")
}

const ROLE: &str = "TOD_SERVE_ROLE";
const WORDS: &str = "TOD_SERVE_WORDS";
const PARENT: &str = "TOD_SERVE_PARENT";

pub fn role() -> Option<(String, Vec<OsString>)> {
    let role = std::env::var(ROLE).ok()?;
    let parent = std::os::unix::process::parent_id().to_string();
    assert!(
        std::env::var(PARENT).is_ok_and(|marker| marker == parent),
        "the role {role} is inherited: {PARENT} names another process than the parent {parent}"
    );
    let dir = std::env::current_dir().expect("the child's working directory");
    assert!(
        case_dir(&dir, &parent),
        "the child refuses the directory {}: it is no case directory of its parent",
        dir.display()
    );
    let words = std::env::var(WORDS).expect("the parent names the words");
    let words: Vec<String> = serde_json::from_str(&words).expect("a list of words");
    Some((role, words.into_iter().map(OsString::from).collect()))
}

fn case_dir(dir: &Path, parent: &str) -> bool {
    let (Ok(dir), Ok(root)) = (
        fs::canonicalize(dir),
        fs::canonicalize(env!("CARGO_TARGET_TMPDIR")),
    ) else {
        return false;
    };
    let Ok(rest) = dir.strip_prefix(&root) else {
        return false;
    };
    let parts: Vec<Component<'_>> = rest.components().collect();
    let [Component::Normal(name)] = parts[..] else {
        return false;
    };
    case_name(name.to_str().unwrap_or(""), parent)
}

pub(super) fn case_name(name: &str, parent: &str) -> bool {
    let mut fields = name.rsplitn(4, '-');
    let (Some(count), Some(nanos), Some(process), Some(name)) =
        (fields.next(), fields.next(), fields.next(), fields.next())
    else {
        return false;
    };
    process == parent
        && !name.is_empty()
        && nanos.parse::<u128>().is_ok_and(|n| n.to_string() == nanos)
        && count.parse::<u64>().is_ok_and(|n| n.to_string() == count)
}

#[derive(Debug)]
pub struct Ran {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

pub fn spawn(test: &str, role: &str, dir: &Path, words: &[&str]) -> Ran {
    ran(rerun(test, role, dir, words), role)
}

pub fn spawn_with(test: &str, role: &str, dir: &Path, words: &[&str], input: &str) -> Ran {
    ran_with(rerun(test, role, dir, words), role, input)
}

pub fn rerun(test: &str, role: &str, dir: &Path, words: &[&str]) -> Command {
    let mut command = command(test, role, words);
    command
        .env(PARENT, std::process::id().to_string())
        .current_dir(dir);
    command
}

pub fn command(test: &str, role: &str, words: &[&str]) -> Command {
    let exe = std::env::current_exe().expect("the test binary's path");
    let mut command = Command::new(exe);
    command
        .args([test, "--exact", "--nocapture", "--test-threads=1"])
        .env(ROLE, role)
        .env(
            WORDS,
            serde_json::to_string(words).expect("the words encode"),
        )
        .env_remove(PARENT)
        .stdin(Stdio::null());
    command
}

pub fn ran(command: Command, role: &str) -> Ran {
    ran_with(command, role, &keys().text())
}

pub fn ran_with(mut command: Command, role: &str, input: &str) -> Ran {
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = Child::start(command, role);
    child.feed(input.as_bytes());
    child.close_input();
    child.ended()
}

/// `within` applies `CAPTURE` as a separate byte limit to each piped stream.
pub const CAPTURE: usize = 64 * 1024;

pub const OUT: usize = 0;
pub const ERR: usize = 1;

enum Piped {
    Fed(std::process::ChildStdin, std::io::Result<()>),
    Bytes(usize, Vec<u8>),
    End(usize),
    Over(usize, Held),
    Failed(usize, ErrorKind, Held),
}

/// `Held` keeps the pipe's read end open until `self.stop` returns.
type Held = Box<dyn Send>;

#[derive(Default)]
struct Pipe {
    bytes: Vec<u8>,
    taken: usize,
    open: bool,
}

#[derive(Debug)]
pub struct Stopped {
    pub why: String,
    pub status: ExitStatus,
}

/// `Child` guards one child process of a case. `attach` gives each pipe it reads a bound in bytes, and `within`
/// sets the child's deadline after `spawn` returns. When the guard stops the child, it waits for the exit status.
pub struct Child {
    process: std::process::Child,
    role: String,
    end: Instant,
    sender: Sender<Piped>,
    events: Receiver<Piped>,
    pipes: [Pipe; 2],
}

impl Child {
    pub fn start(command: Command, role: &str) -> Self {
        Self::within(command, role, DEADLINE)
    }

    pub fn within(mut command: Command, role: &str, deadline: Duration) -> Self {
        let mut process = command.spawn().expect("the child runs");
        let (out, err) = (process.stdout.take(), process.stderr.take());
        let (sender, events) = mpsc::channel();
        let mut child = Self {
            process,
            role: role.to_owned(),
            end: Instant::now() + deadline,
            sender,
            events,
            pipes: Default::default(),
        };
        if let Some(out) = out {
            child.attach(OUT, out, CAPTURE);
        }
        if let Some(err) = err {
            child.attach(ERR, err, CAPTURE);
        }
        child
    }

    pub fn attach(&mut self, at: usize, mut stream: impl Read + Send + 'static, bound: usize) {
        self.pipes[at].open = true;
        let events = self.sender.clone();
        std::thread::spawn(move || {
            let (mut left, mut chunk) = (bound, [0_u8; 4096]);
            let over = loop {
                let event = match stream.read(&mut chunk) {
                    Ok(0) => Piped::End(at),
                    Ok(count) if count > left => break None,
                    Ok(count) => {
                        left -= count;
                        Piped::Bytes(at, chunk[..count].to_vec())
                    }
                    Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                    Err(error) => break Some(error.kind()),
                };
                let more = matches!(event, Piped::Bytes(..));
                if events.send(event).is_err() || !more {
                    return;
                }
            };
            let held: Held = Box::new(stream);
            let _ = events.send(match over {
                None => Piped::Over(at, held),
                Some(kind) => Piped::Failed(at, kind, held),
            });
        });
    }

    fn stop(&mut self, why: &str) -> Stopped {
        let _ = self.process.kill();
        let status = self.process.wait().expect("the child is reaped");
        let why = format!("the child of the role {} {why}", self.role);
        Stopped { why, status }
    }

    fn remaining(&mut self) -> Result<Duration, Stopped> {
        let left = self.end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(self.stop("ran past its deadline"));
        }
        Ok(left)
    }

    fn next(&mut self) -> Result<(), Stopped> {
        let left = self.remaining()?;
        let event = self.events.recv_timeout(left);
        self.remaining()?;
        match event {
            Ok(Piped::Fed(stdin, result)) => {
                if let Err(error) = result
                    && error.kind() != ErrorKind::BrokenPipe
                {
                    return Err(self.stop(&format!("failed to write stdin: {}", error.kind())));
                }
                self.process.stdin = Some(stdin);
            }
            Ok(Piped::Bytes(at, bytes)) => self.pipes[at].bytes.extend(bytes),
            Ok(Piped::End(at)) => self.pipes[at].open = false,
            Ok(Piped::Over(at, held)) => {
                let stopped = self.stop(&format!("wrote past the bound of pipe {at}"));
                drop(held);
                return Err(stopped);
            }
            Ok(Piped::Failed(at, kind, held)) => {
                let stopped = self.stop(&format!("left pipe {at} unread: {kind}"));
                drop(held);
                return Err(stopped);
            }
            Err(_) => return Err(self.stop("ran past its deadline")),
        }
        Ok(())
    }

    pub fn read_line(&mut self, at: usize, token: &str) -> Result<String, Stopped> {
        loop {
            self.remaining()?;
            let pipe = &mut self.pipes[at];
            while let Some(len) = pipe.bytes[pipe.taken..]
                .iter()
                .position(|byte| *byte == b'\n')
            {
                let line = String::from_utf8_lossy(&pipe.bytes[pipe.taken..pipe.taken + len]);
                let line = line.into_owned();
                pipe.taken += len + 1;
                if line.starts_with(token) {
                    self.remaining()?;
                    return Ok(line);
                }
            }
            if !pipe.open {
                return Err(self.stop(&format!("ended pipe {at} before a line of {token}")));
            }
            self.next()?;
        }
    }

    pub fn line(&mut self, at: usize, token: &str) -> String {
        let line = self.read_line(at, token);
        line.unwrap_or_else(|stopped| panic!("{}", stopped.why))
    }

    /// `reached` returns `Ok(())` when `done()` returns true within the child's deadline, including on the final
    /// call after `try_wait()` reports exit. It answers `Err` once the deadline has passed, or once the child has
    /// ended and `done()` still returns false. Each poll calls `done()` before `try_wait()` can reap the child and
    /// release its PID for reuse.
    pub fn reached(&mut self, done: impl FnMut() -> bool) -> Result<(), Stopped> {
        self.polled(true, done)
    }

    /// `reached_alive` uses the same deadline as `reached` and calls `done()` only while the child retains its
    /// PID, so PID-based checks precede PID reuse.
    pub fn reached_alive(&mut self, done: impl FnMut() -> bool) -> Result<(), Stopped> {
        self.polled(false, done)
    }

    fn polled(&mut self, behind: bool, mut done: impl FnMut() -> bool) -> Result<(), Stopped> {
        loop {
            self.remaining()?;
            if done() {
                return self.remaining().map(drop);
            }
            if self
                .process
                .try_wait()
                .expect("the child status reads")
                .is_some()
            {
                if behind && done() {
                    return self.remaining().map(drop);
                }
                self.drained()?;
                return Err(self.stop("ended"));
            }
            std::thread::yield_now();
        }
    }

    pub fn until(&mut self, what: &str, done: impl FnMut() -> bool) {
        if let Err(stopped) = self.reached(done) {
            panic!("{} before {what}", stopped.why);
        }
    }

    pub fn id(&self) -> u32 {
        self.process.id()
    }

    #[cfg(target_os = "linux")]
    pub fn wait_for_zombie(&mut self) -> Result<(), Stopped> {
        loop {
            self.remaining()?;
            if process_state(self.id()) == 'Z' {
                return self.remaining().map(drop);
            }
            std::thread::yield_now();
        }
    }

    pub fn signal(&mut self, number: i32) -> bool {
        let ended = self.process.try_wait().expect("the child status reads");
        ended.is_none() && signal(self.process.id(), number)
    }

    pub fn close_input(&mut self) {
        drop(self.process.stdin.take());
    }

    pub fn expire_in(&mut self, left: Duration) {
        self.end = Instant::now() + left;
    }

    pub fn feed(&mut self, input: &[u8]) {
        self.write_input(input)
            .unwrap_or_else(|stopped| panic!("{}", stopped.why));
    }

    pub fn write_input(&mut self, input: &[u8]) -> Result<(), Stopped> {
        if input.is_empty() {
            return Ok(());
        }
        let mut stdin = self.process.stdin.take().expect("the child's piped stdin");
        let events = self.sender.clone();
        let input = input.to_vec();
        std::thread::spawn(move || {
            let result = stdin.write_all(&input).and_then(|()| stdin.flush());
            let _ = events.send(Piped::Fed(stdin, result));
        });
        while self.process.stdin.is_none() {
            self.next()?;
        }
        Ok(())
    }

    pub fn running(&mut self) -> bool {
        self.process
            .try_wait()
            .expect("the child's state")
            .is_none()
    }

    pub(super) fn expire(&mut self) {
        self.end = Instant::now();
    }

    pub fn drained(&mut self) -> Result<(), Stopped> {
        while self.pipes.iter().any(|pipe| pipe.open) {
            self.next()?;
        }
        Ok(())
    }

    pub fn settled(mut self) -> Result<Ran, Stopped> {
        self.drained()?;
        self.close_input();
        let status = loop {
            let left = self.remaining()?;
            if let Some(status) = self.process.try_wait().expect("the child status reads") {
                self.remaining()?;
                break status;
            }
            std::thread::park_timeout(left.min(Duration::from_millis(1)));
        };
        let [out, err] = std::mem::take(&mut self.pipes);
        Ok(Ran {
            status,
            stdout: out.bytes,
            stderr: err.bytes,
        })
    }

    pub fn ended(self) -> Ran {
        let settled = self.settled();
        settled.unwrap_or_else(|stopped| panic!("{}", stopped.why))
    }

    pub fn kill(mut self) -> Ran {
        self.process.kill().expect("the signal is sent");
        self.ended()
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

/// The separate non-blocking handle preserves the blocking mode of `pipe`. `NONBLOCK` is the target's
/// `O_NONBLOCK`.
#[cfg(target_os = "linux")]
pub fn fill(pipe: impl std::os::fd::AsFd) -> usize {
    fill_within(pipe.as_fd(), 1 << 24)
}

/// `fill_within` returns the number of newline bytes written before `WouldBlock`. It panics if the first write
/// would block or all `budget` writes succeed.
#[cfg(target_os = "linux")]
pub fn fill_within(pipe: std::os::fd::BorrowedFd<'_>, budget: usize) -> usize {
    use std::io::Write;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
    const NONBLOCK: i32 = match std::env::consts::ARCH.as_bytes() {
        [b'm', b'i', b'p', b's', ..] => 0x0080,
        b"sparc" | b"sparc64" => 0x4000,
        _ => 0o4000,
    };
    let path = format!("/proc/self/fd/{}", pipe.as_raw_fd());
    let kind = fs::metadata(&path).expect("the descriptor's metadata");
    assert!(kind.file_type().is_fifo(), "{path} names a pipe");
    let mut writer = fs::OpenOptions::new()
        .write(true)
        .custom_flags(NONBLOCK)
        .open(&path)
        .expect("the pipe opens again");
    for filled in 0..budget {
        match writer.write(b"\n") {
            Ok(1) => {}
            Ok(count) => panic!("{path} answers {count} to a one-byte write"),
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                assert!(filled > 0, "{path} takes a byte");
                return filled;
            }
            Err(error) => panic!("the pipe fills: {error}"),
        }
    }
    panic!("{path} fills within {budget} bytes");
}

pub const SIGTERM: i32 = 15;

#[cfg(target_os = "linux")]
pub fn process_state(pid: u32) -> char {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).expect("the child's process state");
    let (_, fields) = stat.rsplit_once(')').expect("the child's command name");
    fields.trim_start().chars().next().expect("the state field")
}

unsafe extern "C" {
    /// For `pid > 0`, POSIX `kill` targets one process. The declaration is `safe`: the call takes two integers by
    /// value, reads no memory of the caller and reports a refusal through its return value. `pid_t` and `int`
    /// must be ABI-compatible with `i32`.
    safe fn kill(pid: i32, signal: i32) -> i32;
}

pub fn signal(pid: u32, number: i32) -> bool {
    let pid = i32::try_from(pid).expect("a process id");
    assert!(pid > 0, "a signal goes to one process");
    kill(pid, number) == 0
}

pub fn files_under(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).expect("a listing") {
        let path = entry.expect("an entry").path();
        if fs::symlink_metadata(&path)
            .expect("the name reads")
            .is_dir()
        {
            files_under(&path, found);
        } else {
            found.push(path);
        }
    }
}

pub fn registered(records: &dyn RecordStore) -> tod_core::records::ScopeId {
    let scopes = rows(records, RecordKind::Scope);
    let mut ids = scopes.into_iter().filter_map(|row| match row {
        Record::Scope(scope) if scope.id != tod_core::records::ScopeId::STORE => Some(scope.id),
        _ => None,
    });
    let id = ids.next().expect("the registered scope");
    assert!(ids.next().is_none(), "one registered scope");
    id
}

/// Stop points that record the status of each write of the health file, in order.
pub fn written() -> (Stops, Arc<Mutex<Vec<&'static str>>>) {
    let words = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&words);
    let stops = stops(move |stop| {
        if let Stop::Written(status) = stop {
            seen.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(status.word());
        }
    });
    (stops, words)
}

pub fn words_of(written: &Arc<Mutex<Vec<&'static str>>>) -> Vec<&'static str> {
    written
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// The idle outcomes of the loop, read from the outcome itself.
pub fn idle(stepped: &Stepped) -> bool {
    use tod_kernel::PassKind;
    match stepped {
        Stepped::Paused(took) => took.stored == 0,
        Stepped::Unread => true,
        Stepped::Passed(pass) => match pass.did {
            PassKind::Idle | PassKind::Quiet => true,
            PassKind::Claimed | PassKind::Started | PassKind::Relayed(_) | PassKind::Ended(_) => {
                false
            }
        },
    }
}

/// `keys()` generates the listener credentials in memory. `chain_pem` holds the leaf and the intermediate that
/// signs it, and `authority` is the root that signs the intermediate.
pub struct Keys {
    pub key_pem: String,
    pub chain_pem: String,
    pub authority: CertificateDer<'static>,
}

impl Keys {
    pub fn tls(&self) -> Tls {
        Tls {
            key_pem: self.key_pem.clone(),
            chain_pem: self.chain_pem.clone(),
        }
    }

    /// `text` adds a newline after each PEM to form the empty-line delimiters for `read_tls`.
    pub fn text(&self) -> String {
        format!("{}\n{}\n", self.key_pem, self.chain_pem)
    }
}

pub fn keys() -> Keys {
    let authority = |name: &str| {
        let mut params = CertificateParams::new(Vec::new()).expect("parameters");
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params
            .distinguished_name
            .push(rcgen::DnType::CommonName, name);
        (params, KeyPair::generate().expect("a key"))
    };
    let (root, root_key) = authority("case root");
    let root_cert = root.self_signed(&root_key).expect("the root");
    let (middle, middle_key) = authority("case intermediate");
    let middle_cert = middle
        .signed_by(&middle_key, &Issuer::new(root, root_key))
        .expect("the intermediate");
    let leaf_key = KeyPair::generate().expect("a key");
    let leaf = CertificateParams::new(vec!["localhost".to_owned()]).expect("parameters");
    let leaf = leaf
        .signed_by(&leaf_key, &Issuer::new(middle, middle_key))
        .expect("the leaf");
    Keys {
        key_pem: leaf_key.serialize_pem(),
        chain_pem: leaf.pem() + &middle_cert.pem(),
        authority: root_cert.der().clone(),
    }
}

pub fn tls() -> Tls {
    keys().tls()
}

/// A section of a test child's input holds at most `SECTION` bytes, its closing empty line among them.
pub const SECTION: usize = 16 * 1024;

/// # Panics
///
/// `read_tls` panics with the error message if `tls_from` returns `Err` while reading standard input.
pub fn read_tls() -> Tls {
    let read = tls_from(&mut std::io::stdin().lock());
    read.unwrap_or_else(|refused| panic!("{refused}"))
}

/// `tls_from` reads the key's section and then the chain's section, each up to its empty line.
///
/// # Errors
///
/// `tls_from` returns `Err` if `input` ends before a section's empty line or a section reaches `SECTION`
/// bytes before its empty line. Each error names the section being read: `key` or `chain`.
pub fn tls_from(input: &mut impl BufRead) -> Result<Tls, String> {
    let mut section = |name: &str| {
        let mut text = String::new();
        loop {
            let left = SECTION - text.len();
            let mut line = String::new();
            let read = input.by_ref().take(left as u64).read_line(&mut line);
            let read = read.map_err(|error| format!("the {name}'s section: {error}"))?;
            if line == "\n" {
                return Ok(text);
            }
            if !line.ends_with('\n') {
                return Err(if read < left {
                    format!("the input ends inside the {name}'s section, before its empty line")
                } else {
                    format!("the {name}'s section passes the bound of {SECTION} bytes")
                });
            }
            text.push_str(&line);
        }
    };
    let key_pem = section("key")?;
    let chain_pem = section("chain")?;
    Ok(Tls { key_pem, chain_pem })
}

const READER: &str = "support::reader";
/// The parent tests use `READ` as the child's signal that `read_tls` completed.
const READ: &str = "@read";

#[test]
fn reader() {
    if matches!(role(), Some((role, _)) if role == "reader") {
        let tls = read_tls();
        let certificates = tls.chain_pem.matches("BEGIN CERTIFICATE").count();
        println!("{READ} {certificates}");
    }
}

fn read_by_a_child(name: &str, input: &str) -> (Option<i32>, String, String) {
    let case = Case::new(name);
    let ran = spawn_with(READER, "reader", case.root(), &[], input);
    case.finish();
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    (ran.status.code(), text(&ran.stdout), text(&ran.stderr))
}

#[test]
fn an_input_cut_between_the_two_certificates_fails_the_childs_start() {
    let text = keys().text();
    let (status, out, _) = read_by_a_child("reader-whole", &text);
    assert_eq!(status, Some(0), "the control: the whole input reads");
    assert!(out.contains(&format!("{READ} 2")), "the control: {out}");
    let end = "-----END CERTIFICATE-----";
    let leaf = text.find(end).expect("the leaf's last line") + end.len();
    let cut = leaf + text[leaf..].find('\n').expect("the line's end") + 1;
    assert!(
        text[cut..].contains(end),
        "the cut precedes the second certificate"
    );
    let (status, out, err) = read_by_a_child("reader-cut", &text[..cut]);
    assert_eq!(status, Some(101), "{err}");
    let ended = "the input ends inside the chain's section, before its empty line";
    assert!(err.contains(ended), "{err}");
    assert!(!out.contains(READ), "{out}");
}

#[test]
fn a_section_past_its_bound_fails_the_childs_start() {
    let chain = keys().chain_pem;
    let line = format!("{}\n", "A".repeat(63));
    let long = line.repeat(SECTION / line.len());
    assert_eq!(long.len(), SECTION);
    let (status, out, err) = read_by_a_child("reader-bound", &format!("{long}\n{chain}\n"));
    assert_eq!(status, Some(101), "{err}");
    let passed = format!("the key's section passes the bound of {SECTION} bytes");
    assert!(err.contains(&passed), "{err}");
    assert!(!out.contains(READ), "{out}");
    let fits = &long[line.len()..];
    let (status, out, _) = read_by_a_child("reader-fits", &format!("{fits}\n{chain}\n"));
    assert_eq!(status, Some(0), "the control: a shorter section reads");
    assert!(out.contains(&format!("{READ} 2")), "the control: {out}");
}

pub fn unhealthy(reason: &str) -> (String, serde_json::Value) {
    ("unhealthy".to_owned(), serde_json::Value::from(reason))
}

pub fn gate() -> (String, serde_json::Value) {
    unhealthy("gate")
}

pub const PATHS: [&str; 4] = ["/v1/intake", "/v1/health", "/v1/reports", "/v1/operator"];

pub fn probes() -> Vec<Vec<u8>> {
    let forged = "AWS4-HMAC-SHA256 Credential=case-made-credential/20260101/region/service/aws4_request, SignedHeaders=host;x-amz-date, Signature=00ff";
    let mut probes = Vec::new();
    for path in PATHS {
        probes.push(format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n").into_bytes());
        probes.push(
            format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nX-Amz-Date: 20260101T000000Z\r\nAuthorization: {forged}\r\n\r\n")
                .into_bytes(),
        );
    }
    probes
}

pub fn client(keys: &Keys, certified: bool) -> Arc<rustls::ClientConfig> {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(keys.authority.clone()).expect("the authority");
    #[expect(
        deprecated,
        reason = "the cases' client runs on the listener's one provider"
    )]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("the versions")
        .with_root_certificates(roots);
    let config = if certified {
        let own = self::keys();
        let chain = rustls::pki_types::CertificateDer::from_pem_slice(own.chain_pem.as_bytes());
        let key = rustls::pki_types::PrivateKeyDer::from_pem_slice(own.key_pem.as_bytes());
        config
            .with_client_auth_cert(vec![chain.expect("a certificate")], key.expect("a key"))
            .expect("the client's certificate")
    } else {
        config.with_no_client_auth()
    };
    Arc::new(config)
}

use rustls::pki_types::pem::PemObject;

pub fn exchange(
    at: std::net::SocketAddr,
    config: &Arc<rustls::ClientConfig>,
    request: &[u8],
) -> Vec<u8> {
    let name = rustls::pki_types::ServerName::try_from("localhost").expect("a name");
    let tls = rustls::ClientConnection::new(Arc::clone(config), name).expect("a client");
    let socket = std::net::TcpStream::connect(at).expect("a connection");
    socket
        .set_read_timeout(Some(DEADLINE))
        .expect("the probe's hang guard");
    socket
        .set_write_timeout(Some(DEADLINE))
        .expect("the probe's hang guard");
    let mut stream = rustls::StreamOwned::new(tls, socket);
    while stream.conn.is_handshaking() {
        stream
            .conn
            .complete_io(&mut stream.sock)
            .expect("the handshake completes before the request");
    }
    let _ = stream.write_all(request).and_then(|()| stream.flush());
    let mut answer = Vec::new();
    let read = std::io::Read::read_to_end(&mut stream, &mut answer);
    let late = |error: &std::io::Error| {
        use std::io::ErrorKind::{TimedOut, WouldBlock};
        matches!(error.kind(), WouldBlock | TimedOut)
    };
    assert!(
        !read.as_ref().is_err_and(late),
        "the probe ran past its hang guard"
    );
    if refused(&answer) {
        read.expect("the refusal ends with the close alert");
    }
    answer
}

pub fn refused(answer: &[u8]) -> bool {
    let Some(end) = answer.windows(4).position(|window| window == b"\r\n\r\n") else {
        return false;
    };
    let (head, body) = (String::from_utf8_lossy(&answer[..end]), &answer[end + 4..]);
    let mut lines = head.split("\r\n");
    let status = lines.next().unwrap_or_default().to_owned();
    let length = lines
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .map(|(_, value)| value.trim().to_owned());
    status.starts_with("HTTP/1.1 403 ") && length.as_deref() == Some("0") && body.is_empty()
}

pub fn started(line: &str) -> Option<std::net::SocketAddr> {
    let at = line.find(tod::serve::STARTED)?;
    let address = line[at + tod::serve::STARTED.len()..].strip_prefix(' ')?;
    let parsed: std::net::SocketAddr = address.parse().ok()?;
    (address == parsed.to_string()).then_some(parsed)
}

pub struct Up(Child);

impl Up {
    pub fn start(test: &str, dir: &Path, words: &[&str], input: &str) -> Self {
        Self::guard(rerun(test, "up", dir, words), "up", input)
    }

    pub fn guard(mut command: Command, role: &str, input: &str) -> Self {
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = Child::start(command, role);
        child.feed(input.as_bytes());
        Self(child)
    }

    pub fn id(&self) -> u32 {
        self.0.id()
    }

    /// # Errors
    ///
    /// `address` propagates `Stopped` if `read_line` fails before `address` finds a start line.
    pub fn address(&mut self) -> Result<std::net::SocketAddr, Stopped> {
        loop {
            let line = self.0.read_line(OUT, "")?;
            if let Some(address) = started(&line) {
                return Ok(address);
            }
        }
    }

    pub fn running(&mut self) -> bool {
        self.0.running()
    }

    pub fn finish(mut self) -> Ran {
        self.0.close_input();
        self.0.ended()
    }
}

#[path = "watch.rs"]
pub mod watch;
