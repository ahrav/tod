#![allow(
    dead_code,
    reason = "each test binary takes the part of the support it needs"
)]

use std::ffi::OsString;
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use tod::operator;
use tod::serve::host::{HostFns, XFS};
use tod::serve::layout::{Layout, SPOOL};
use tod::serve::run::{Stepped, Wait, Woke};
use tod::serve::stop::Stop;
use tod::serve::wire::{self, Wired};
use tod::serve::{Host, Stops};
use tod::serve::{Reads, References};
use tod::stores;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{Record, RecordKind, RecordStore};
use tod_core::ports::wiring::Ports;
use tod_core::records::{
    ContentHash, DeliveryId, DeliveryKey, Event, EventKind, EventStatus, SourceId, Task, TaskState,
    Timestamp,
};
use tod_intake_spool::IntakeSpool;
use tod_reference_reader::Ended;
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
    tod::operator::ports(Arc::new(opened.records), Arc::new(opened.blobs))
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
    wired_with(root, clock, &keys())
}

pub fn wired_with(root: &Path, clock: &StoreClock, keys: &Keys) -> Wired {
    let args = tod::serve::args::parse(line()).expect("the deployment's line");
    let stand_in = StandIn::serving(keys);
    let wired = wire::wire(
        &args,
        root,
        &clock.host(),
        &no_stops(),
        reads(&stand_in),
        fns(),
    );
    wired.expect("the root wires")
}

/// `board` shows the loop's documents in a slot of its own, with the gate's counts at 0.
pub fn board(
    stepper: &tod::serve::run::Stepper,
    health: &tod::serve::health::HealthFile,
    spool: &Arc<IntakeSpool>,
) -> tod::serve::run::Board {
    let counts = Box::new(tod::serve::run::GateCounts::default);
    tod::serve::run::Board::new(stepper, health, Arc::clone(spool), counts)
}

pub fn reads(stand_in: &StandIn) -> Reads {
    Reads {
        references: references(),
        client: stand_in.program().to_path_buf(),
        deadline: tod::serve::READ_DEADLINE,
        wait: guarded_read(),
    }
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

pub fn ran(mut command: Command, role: &str) -> Ran {
    let stand_in = StandIn::serving(&keys());
    give(&mut command, &stand_in, &references());
    ran_with(command, role, "")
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
/// A child started by `grouped` leads a process group. On stop, the guard signals that group if `try_wait`
/// returns `Ok(None)`.
pub struct Child {
    process: std::process::Child,
    role: String,
    end: Instant,
    sender: Sender<Piped>,
    events: Receiver<Piped>,
    pipes: [Pipe; 2],
    grouped: bool,
}

impl Child {
    pub fn start(command: Command, role: &str) -> Self {
        Self::within(command, role, DEADLINE)
    }

    /// `grouped` starts the child as the leader of a new process group, so the processes that the child starts
    /// inherit that group by default. `halt` sends SIGKILL to the group if `try_wait` returns `Ok(None)`.
    pub fn grouped(mut command: Command, role: &str) -> Self {
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        let mut child = Self::start(command, role);
        child.grouped = true;
        child
    }

    /// For a child started by `grouped`, the PID is also the process group ID. The system reserves the PID until a
    /// wait reaps the child, so after `try_wait` returns `Ok(None)`, `halt` targets the original process group.
    fn halt(&mut self) {
        if self.grouped && matches!(self.process.try_wait(), Ok(None)) {
            let group = i32::try_from(self.process.id()).expect("a process id");
            let _ = kill(-group, SIGKILL);
        }
        let _ = self.process.kill();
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
            grouped: false,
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
        self.halt();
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

    pub fn id(&self) -> u32 {
        self.process.id()
    }

    pub fn signal(&self, number: i32) -> bool {
        signal(self.process.id(), number)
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
        self.halt();
        let _ = self.process.wait();
    }
}

/// A separate non-blocking handle preserves the blocking mode of file descriptor 1.
#[cfg(target_os = "linux")]
pub fn fill_standard_output() -> usize {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    const NONBLOCK: i32 = 0o4000;
    let mut pipe = fs::OpenOptions::new()
        .write(true)
        .custom_flags(NONBLOCK)
        .open("/proc/self/fd/1")
        .expect("standard output opens again");
    let mut filled = 0;
    loop {
        match pipe.write(b"\n") {
            Ok(count) => filled += count,
            Err(error) if error.kind() == ErrorKind::WouldBlock => return filled,
            Err(error) => panic!("standard output fills: {error}"),
        }
    }
}

pub const SIGTERM: i32 = 15;
const SIGKILL: i32 = 9;

unsafe extern "C" {
    /// For `pid > 0`, POSIX `kill` targets one process, and for `pid < -1` each process of the group `-pid`. The
    /// declaration is `safe`: the call takes two integers by value, reads no memory of the caller and reports a
    /// refusal through its return value. `pid_t` and `int` must be ABI-compatible with `i32`.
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

/// `listening` returns the local address when `/proc/self/net/tcp` lists the socket inode of the descriptor
/// target `target` in the state LISTEN.
#[cfg(target_os = "linux")]
pub fn listening(target: &Path) -> Option<std::net::SocketAddrV4> {
    let inode = target
        .to_str()
        .and_then(|target| target.strip_prefix("socket:["));
    let inode = inode.and_then(|inode| inode.strip_suffix(']'))?;
    let table = fs::read_to_string("/proc/self/net/tcp").expect("the TCP table");
    table.lines().skip(1).find_map(|line| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.get(3) != Some(&"0A") || fields.get(9) != Some(&inode) {
            return None;
        }
        let (host, port) = fields.get(1)?.split_once(':')?;
        let host = u32::from_str_radix(host, 16).expect("the table's address");
        let port = u16::from_str_radix(port, 16).expect("the table's port");
        Some(std::net::SocketAddrV4::new(host.to_ne_bytes().into(), port))
    })
}

/// Descriptors that share a listening socket contribute one copy of its address each.
#[cfg(target_os = "linux")]
pub fn listeners() -> Vec<std::net::SocketAddrV4> {
    let table = fs::read_dir("/proc/self/fd").expect("the descriptor table");
    let targets = table.filter_map(|entry| fs::read_link(entry.expect("an entry").path()).ok());
    targets.filter_map(|target| listening(&target)).collect()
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

/// `keys()` generates the listener credentials and the front's certificate in memory. `chain_pem` holds the leaf
/// and the intermediate that signs it, and `authority` is the root that signs the intermediate. `front_pem` holds
/// the front's self-signed certificate, the trust anchor, and `front_key_pem` its private key.
pub struct Keys {
    pub key_pem: String,
    pub chain_pem: String,
    pub authority: CertificateDer<'static>,
    pub front_key_pem: String,
    pub front_pem: String,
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
    let (front_pem, front_key_pem) = front("case front");
    Keys {
        key_pem: leaf_key.serialize_pem(),
        chain_pem: leaf.pem() + &middle_cert.pem(),
        authority: root_cert.der().clone(),
        front_key_pem,
        front_pem,
    }
}

/// `front` returns a self-signed certificate made from default parameters and a common name, and its key, each
/// in PEM text.
pub fn front(name: &str) -> (String, String) {
    let key = KeyPair::generate().expect("a key");
    let mut params = CertificateParams::new(Vec::new()).expect("parameters");
    params
        .distinguished_name
        .push(rcgen::DnType::CommonName, name);
    let certificate = params.self_signed(&key).expect("the front's certificate");
    (certificate.pem(), key.serialize_pem())
}

/// `O_NONBLOCK` of Linux: an open of a named pipe for writing with this flag returns at once, and where a reader
/// waits in its open, that open returns too.
const NONBLOCK: i32 = 0o4000;

/// `PIN` encodes Linux `O_PATH | O_NOFOLLOW` on aarch64, arm, x86_64, x86, and riscv64.
const PIN: i32 = if cfg!(any(target_arch = "aarch64", target_arch = "arm")) {
    0o10000000 | 0o100000
} else {
    0o10000000 | 0o400000
};

/// `pinned` checks the FIFO type and `(device, inode)` pair `made` on the same descriptor it returns.
fn pinned(pipe: &Path, made: (u64, u64)) -> std::io::Result<fs::File> {
    use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
    let mut open = fs::OpenOptions::new();
    let pin = open.read(true).custom_flags(PIN).open(pipe)?;
    let held = pin.metadata()?;
    if held.file_type().is_fifo() && (held.dev(), held.ino()) == made {
        Ok(pin)
    } else {
        Err(ErrorKind::InvalidInput.into())
    }
}

pub const KEY: &str = "tod-tls-key";
pub const CHAIN: &str = "tod-tls-cert";
pub const ANCHOR: &str = "tod-front-cert";

pub fn references() -> References {
    References {
        key: Some(KEY.to_owned()),
        chain: Some(CHAIN.to_owned()),
        anchor: Some(ANCHOR.to_owned()),
    }
}

pub fn unwired() -> References {
    References {
        anchor: None,
        ..references()
    }
}

pub fn answer(kind: &str, value: &str) -> String {
    let parameter = serde_json::json!({"Name": "case", "Type": kind, "Value": value, "Version": 1});
    serde_json::json!({ "Parameter": parameter }).to_string()
}

pub struct StandIn {
    case: Case,
    program: PathBuf,
    pipes: Vec<(String, (u64, u64))>,
    writers: Vec<std::process::Child>,
    feeders: Vec<std::thread::JoinHandle<()>>,
}

/// `Hold` lets the caller control the write end of a stand-in's pipe and read the PID of the last stand-in
/// started for that reference.
#[derive(Clone)]
pub struct Hold {
    pipe: PathBuf,
    made: (u64, u64),
    pid: PathBuf,
}

impl Hold {
    /// `reached` returns the pipe's write end once a stand-in has opened the pipe to read it. Keeping the
    /// returned file open delays EOF. `reached` panics if the wait for the open result exceeds `DEADLINE`.
    pub fn reached(&self) -> fs::File {
        let (pipe, made) = (self.pipe.clone(), self.made);
        let (sender, opened) = mpsc::channel();
        std::thread::spawn(move || {
            let end = pinned(&pipe, made).and_then(|pin| {
                let name = format!("/proc/self/fd/{}", std::os::fd::AsRawFd::as_raw_fd(&pin));
                fs::OpenOptions::new().write(true).open(name)
            });
            let _ = sender.send(end);
        });
        let end = opened.recv_timeout(DEADLINE);
        let end = end.expect("a stand-in opens the held pipe inside the hang guard");
        end.expect("the pipe's name holds the pipe that the stand-in made")
    }

    pub fn pid(&self) -> u32 {
        let text = fs::read_to_string(&self.pid).expect("the stand-in's process id");
        text.trim().parse().expect("a process id")
    }
}

impl StandIn {
    pub fn new() -> Self {
        let case = Case::new("stand-in");
        let dir = case.root().to_path_buf();
        let text = dir.to_str().expect("a UTF-8 scratch path");
        assert!(
            !text.contains(['"', '$', '`', '\\']),
            "the scratch path quotes plainly: {text}"
        );
        let program = dir.join("client");
        let report = "{ printf '%s\\n' \"$HOME\"; pwd -P; /usr/bin/readlink /proc/$$/fd/0 /proc/$$/fd/2; printf '%s\\n' \"$@\"; }";
        let script = format!(
            "#!/bin/sh\numask 077\nfor name; do :; done\nprintf '%s\\n' \"$name\" >> \"{text}/order\"\nprintf '%s\\n' \"$$\" > \"{text}/pid-$name\"\n{report} > \"{text}/report-$name\"\nexec /bin/cat \"{text}/pipe-$name\"\n"
        );
        fs::write(&program, script).expect("the stand-in program");
        fs::set_permissions(
            &program,
            std::os::unix::fs::PermissionsExt::from_mode(0o700),
        )
        .expect("the stand-in runs");
        Self {
            case,
            program,
            pipes: Vec::new(),
            writers: Vec::new(),
            feeders: Vec::new(),
        }
    }

    pub fn serving(keys: &Keys) -> Self {
        let mut stand_in = Self::new();
        stand_in.serve(keys);
        stand_in
    }

    pub fn program(&self) -> &Path {
        &self.program
    }

    pub fn root(&self) -> &Path {
        self.case.root()
    }

    pub fn writers(&self) -> Vec<u32> {
        self.writers.iter().map(std::process::Child::id).collect()
    }

    /// `report` reads the last start of the stand-in for `reference`: its home, its working directory, the targets
    /// of its standard input and standard error, and its arguments, one a line.
    pub fn report(&self, reference: &str) -> Vec<String> {
        let report = fs::read_to_string(self.root().join(format!("report-{reference}")));
        let report = report.expect("the stand-in's report");
        report.lines().map(str::to_owned).collect()
    }

    /// `order` returns the references the stand-in was started for, in the order of its starts.
    pub fn order(&self) -> Vec<String> {
        match fs::read_to_string(self.root().join("order")) {
            Ok(order) => order.lines().map(str::to_owned).collect(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(error) => panic!("the stand-in's order: {error}"),
        }
    }

    pub fn pipe(&self, reference: &str) -> PathBuf {
        self.root().join(format!("pipe-{reference}"))
    }

    pub fn serve(&mut self, keys: &Keys) {
        self.answer(KEY, &answer("SecureString", &keys.key_pem));
        self.answer(CHAIN, &answer("String", &keys.chain_pem));
        self.answer(ANCHOR, &answer("String", &keys.front_pem));
    }

    fn made(&mut self, reference: &str) -> (u64, u64) {
        if let Some((_, made)) = self.pipes.iter().find(|(held, _)| held == reference) {
            return *made;
        }
        assert!(
            !reference.contains('/'),
            "{reference} names one entry of the stand-in's directory"
        );
        let pipe = self.pipe(reference);
        let made = Command::new("mkfifo")
            .args(["-m", "600"])
            .arg(&pipe)
            .status();
        assert!(made.expect("mkfifo runs").success(), "a named pipe");
        let held = fs::symlink_metadata(&pipe).expect("the pipe reads");
        let made = (held.dev(), held.ino());
        self.pipes.push((reference.to_owned(), made));
        made
    }

    pub fn hold(&mut self, reference: &str) -> Hold {
        Hold {
            made: self.made(reference),
            pipe: self.pipe(reference),
            pid: self.root().join(format!("pid-{reference}")),
        }
    }

    /// The writer child waits for a reader to open the FIFO for `reference` before writing `text`.
    pub fn answer(&mut self, reference: &str, text: &str) {
        let written = self.write(reference, text);
        written.expect("the pipe's name holds the pipe that the stand-in made");
    }

    pub fn write(&mut self, reference: &str, text: &str) -> std::io::Result<()> {
        let made = self.made(reference);
        let pin = pinned(&self.pipe(reference), made)?;
        let mut writer = Command::new("/bin/sh")
            .args(["-c", "exec /bin/cat > /proc/self/fd/1"])
            .stdin(Stdio::piped())
            .stdout(pin)
            .stderr(Stdio::null())
            .spawn()?;
        let mut input = writer.stdin.take().expect("the writer's input");
        let text = text.as_bytes().to_vec();
        self.writers.push(writer);
        self.feeders.push(std::thread::spawn(move || {
            let _ = input.write_all(&text);
        }));
        Ok(())
    }
}

impl Drop for StandIn {
    fn drop(&mut self) {
        for mut writer in self.writers.drain(..) {
            let _ = writer.kill();
            let _ = writer.wait();
        }
        for feeder in self.feeders.drain(..) {
            let _ = feeder.join();
        }
        for (reference, made) in &self.pipes {
            if let Ok(pin) = pinned(&self.pipe(reference), *made) {
                let name = format!("/proc/self/fd/{}", std::os::fd::AsRawFd::as_raw_fd(&pin));
                let mut release = fs::OpenOptions::new();
                std::os::unix::fs::OpenOptionsExt::custom_flags(release.write(true), NONBLOCK);
                drop(release.open(name));
            }
        }
        let root = self.case.root();
        let held = fs::symlink_metadata(root);
        let made = |held: fs::Metadata| held.is_dir() && (held.dev(), held.ino()) == self.case.made;
        if !held.is_ok_and(made) {
            assert!(
                std::thread::panicking(),
                "{} is another directory than the one the stand-in made",
                root.display()
            );
            return;
        }
        let order = fs::read_to_string(root.join("order")).unwrap_or_default();
        let started = order.lines().filter(|reference| !reference.contains('/'));
        let marks = started
            .flat_map(|reference| [format!("report-{reference}"), format!("pid-{reference}")]);
        let pipes = self.pipes.iter();
        let pipes = pipes.map(|(reference, _)| format!("pipe-{reference}"));
        let own = ["client".to_owned(), "order".to_owned()].into_iter();
        for name in own.chain(marks).chain(pipes) {
            let _ = fs::remove_file(root.join(name));
        }
        let removed = fs::remove_dir(root);
        assert!(
            removed.is_ok() || std::thread::panicking(),
            "the stand-in's directory holds its own entries alone: {removed:?}"
        );
    }
}

pub fn host(clock: &StoreClock, wait: Wait, stops: Stops) -> Host {
    let (wait, stops) = guarded(wait, stops);
    Host {
        store_clock: clock.host(),
        wait,
        wake: Arc::new(|| {}),
        stops,
        fns: fns(),
        read_deadline: tod::serve::READ_DEADLINE,
        read_wait: guarded_read(),
    }
}

/// `guarded_read` waits for a read's end up to `DEADLINE`, the cases' hang guard, whatever deadline it is given.
pub fn guarded_read() -> tod_reference_reader::Wait {
    Box::new(|ended: &Ended, _| read_within(ended, DEADLINE))
}

pub fn read_within(ended: &Ended, guard: Duration) -> bool {
    assert!(
        ended.within(guard),
        "the reference read exceeded the hang guard"
    );
    true
}

pub fn entry(words: Vec<OsString>, root: &Path, host: Host) -> u8 {
    let stand_in = StandIn::serving(&keys());
    tod::serve::entry(words, root, host, references(), stand_in.program())
}

const CLIENT: &str = "TOD_SERVE_CLIENT";
const REFERENCES: &str = "TOD_SERVE_REFERENCES";

/// The parent calls `give` before spawning `command` so the child can retrieve the stand-in path and references
/// with `given`.
pub fn give(command: &mut Command, stand_in: &StandIn, references: &References) {
    let names = [&references.key, &references.chain, &references.anchor];
    let names = serde_json::to_string(&names).expect("the references encode");
    command
        .env(CLIENT, stand_in.program())
        .env(REFERENCES, names);
}

pub fn give_client(command: &mut Command, client: &Path) {
    command.env(CLIENT, client);
}

pub fn given() -> (References, PathBuf) {
    let client = std::env::var_os(CLIENT).expect("the parent names the stand-in");
    let names = std::env::var(REFERENCES).expect("the parent names the references");
    let [key, chain, anchor]: [Option<String>; 3] =
        serde_json::from_str(&names).expect("three references");
    (References { key, chain, anchor }, PathBuf::from(client))
}

pub fn unhealthy(reason: &str) -> (String, serde_json::Value) {
    ("unhealthy".to_owned(), serde_json::Value::from(reason))
}

pub fn gate() -> (String, serde_json::Value) {
    unhealthy("gate")
}

pub const UNAVAILABLE: &[u8] =
    b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";

pub fn healthy() -> (String, serde_json::Value) {
    ("healthy".to_owned(), serde_json::Value::Null)
}

/// `admitted` is a request that the wired gate admits: an exact pair, one principal and no body.
pub fn admitted() -> Vec<u8> {
    let principal = "case-front-caller";
    format!("GET /v1/health HTTP/1.1\r\nHost: localhost\r\nx-tod-principal: {principal}\r\n\r\n")
        .into_bytes()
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
    presenting(keys, certified.then_some(keys))
}

/// `presenting` trusts the listener's authority of `keys` and presents the front's certificate of `presented`.
pub fn presenting(keys: &Keys, presented: Option<&Keys>) -> Arc<rustls::ClientConfig> {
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
    let config = if let Some(presented) = presented {
        let chain = presented.front_pem.as_bytes();
        let chain = rustls::pki_types::CertificateDer::from_pem_slice(chain);
        let key = presented.front_key_pem.as_bytes();
        let key = rustls::pki_types::PrivateKeyDer::from_pem_slice(key);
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

/// `ended_by` returns the plaintext of one exchange with the error that ended it, where one did.
pub fn ended_by(
    at: std::net::SocketAddr,
    config: &Arc<rustls::ClientConfig>,
    request: &[u8],
) -> (Vec<u8>, Option<std::io::Error>) {
    let name = rustls::pki_types::ServerName::try_from("localhost").expect("a name");
    let tls = rustls::ClientConnection::new(Arc::clone(config), name).expect("a client");
    let socket = std::net::TcpStream::connect(at).expect("a connection");
    socket
        .set_read_timeout(Some(DEADLINE))
        .expect("the probe's hang guard");
    let mut stream = rustls::StreamOwned::new(tls, socket);
    let mut answer = Vec::new();
    while stream.conn.is_handshaking() {
        if let Err(error) = stream.conn.complete_io(&mut stream.sock) {
            return (answer, Some(error));
        }
    }
    if let Err(error) = stream.write_all(request).and_then(|()| stream.flush()) {
        return (answer, Some(error));
    }
    let read = std::io::Read::read_to_end(&mut stream, &mut answer);
    (answer, read.err())
}

/// `parts` splits an answer into its status line, its header lines in order and its body.
pub fn parts(answer: &[u8]) -> (String, Vec<String>, Vec<u8>) {
    let end = answer
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .unwrap_or_else(|| {
            panic!(
                "an answer with a head: {:?}",
                String::from_utf8_lossy(answer)
            )
        });
    let head = String::from_utf8_lossy(&answer[..end]).into_owned();
    let mut lines = head.split("\r\n").map(str::to_owned);
    let status = lines.next().unwrap_or_default();
    (status, lines.collect(), answer[end + 4..].to_vec())
}

/// `document` returns the body of a 200 that holds `Content-Type: application/json` and a `Content-Length` equal
/// to its bytes, parsed as one JSON document.
pub fn document(answer: &[u8]) -> serde_json::Value {
    let (status, headers, body) = parts(answer);
    assert_eq!(status, "HTTP/1.1 200 OK", "{headers:?}");
    let length = format!("Content-Length: {}", body.len());
    let set = [
        length.as_str(),
        "Content-Type: application/json",
        "Connection: close",
    ];
    assert_eq!(headers, set, "the header set of a 200");
    serde_json::from_slice(&body).expect("one JSON document")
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
    pub fn start(test: &str, dir: &Path, words: &[&str], stand_in: &StandIn) -> Self {
        Self::given(test, dir, words, stand_in, &references())
    }

    pub fn given(
        test: &str,
        dir: &Path,
        words: &[&str],
        stand_in: &StandIn,
        references: &References,
    ) -> Self {
        let mut command = rerun(test, "up", dir, words);
        give(&mut command, stand_in, references);
        Self::guard(command, "up", "")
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

pub fn spool_file(layout: &Layout) -> rusqlite::Connection {
    let file = layout.data().join(SPOOL).join(tod_intake_spool::FILE_NAME);
    let flags =
        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_NOFOLLOW;
    rusqlite::Connection::open_with_flags(file, flags).expect("a connection of the case")
}

/// When `spool.last(&source())` encounters the orphaned delivery, it returns an error and leaves the spool handle
/// dead.
pub fn orphan(layout: &Layout) -> rusqlite::Connection {
    let connection = spool_file(layout);
    connection
        .execute(
            "INSERT INTO delivery (source, position, key, kind, subjects, payload)
             VALUES (?1, 1, x'6b', x'6b', x'', x'')",
            [source().as_str().as_bytes()],
        )
        .expect("a delivery with no source row");
    connection
}

pub fn repaired(layout: &Layout) {
    let connection = spool_file(layout);
    connection
        .execute("DELETE FROM delivery WHERE position = 1", [])
        .expect("the damage goes");
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn base64(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let digit = |word: u32, at: u32| char::from(DIGITS[(word >> (18 - 6 * at) & 63) as usize]);
    let (groups, _) = bytes.as_chunks::<3>();
    let words = groups
        .iter()
        .map(|[a, b, c]| u32::from_be_bytes([0, *a, *b, *c]));
    words
        .flat_map(|word| (0..4).map(move |at| digit(word, at)))
        .collect()
}

pub fn spellings(marker: &[u8]) -> Vec<Vec<u8>> {
    let mut spellings = vec![marker.to_vec(), hex(marker).into_bytes()];
    spellings.push(hex(marker).to_ascii_uppercase().into_bytes());
    for lead in 0..3 {
        let led = [&[0_u8; 2][..lead], marker].concat();
        let text = base64(&led[..led.len() / 3 * 3]);
        spellings.push(text.as_bytes()[4 * lead.min(1)..].to_vec());
    }
    spellings
}

pub fn found(bytes: &[u8], needles: &[Vec<u8>]) -> bool {
    needles.iter().any(|needle| {
        bytes
            .windows(needle.len())
            .any(|window| window == needle.as_slice())
    })
}

/// The scan accepts files up to `SCANNED` bytes and reads one extra byte to detect an oversized file.
pub const SCANNED: u64 = 16 * 1024 * 1024;

fn kind(kind: fs::FileType) -> &'static str {
    use std::os::unix::fs::FileTypeExt;
    if kind.is_symlink() {
        "a link"
    } else if kind.is_fifo() {
        "a FIFO"
    } else if kind.is_socket() {
        "a socket"
    } else if kind.is_block_device() || kind.is_char_device() {
        "a device"
    } else {
        "an entry of another kind"
    }
}

/// `scanned` returns the files that `files_under` lists under `root` and that hold a needle.
///
/// # Errors
///
/// `scanned` returns the path and the kind of a listed entry that `symlink_metadata` reports as other than a
/// regular file, the path of a file whose open handle differs in device or inode from the listed entry, and
/// the path of a file longer than `SCANNED`.
pub fn scanned(root: &Path, needles: &[Vec<u8>]) -> Result<Vec<PathBuf>, String> {
    scanned_beside(root, needles, |_| false)
}

/// # Errors
///
/// `scanned_beside` applies the error checks documented for `scanned` even to paths that `kept` matches.
pub fn scanned_beside(
    root: &Path,
    needles: &[Vec<u8>],
    kept: impl Fn(&Path) -> bool,
) -> Result<Vec<PathBuf>, String> {
    let mut files = Vec::new();
    files_under(root, &mut files);
    let mut held = Vec::new();
    for file in files {
        let (at, listed) = (
            file.display(),
            fs::symlink_metadata(&file).expect("an entry under the root"),
        );
        if !listed.is_file() {
            let kind = kind(listed.file_type());
            return Err(format!(
                "{at}: {kind}, where the scan reads regular files alone"
            ));
        }
        let mut options = fs::OpenOptions::new();
        std::os::unix::fs::OpenOptionsExt::custom_flags(options.read(true), NONBLOCK);
        let opened = options.open(&file).expect("a file under the root");
        let read = opened.metadata().expect("the open file");
        if (read.dev(), read.ino()) != (listed.dev(), listed.ino()) {
            return Err(format!("{at}: another file than the listed one opened"));
        }
        let mut bytes = Vec::new();
        let taken = opened.take(SCANNED + 1).read_to_end(&mut bytes);
        if taken.expect("a file under the root") as u64 > SCANNED {
            return Err(format!("{at}: longer than the scan's {SCANNED} bytes"));
        }
        if !kept(&file) && found(&bytes, needles) {
            held.push(file);
        }
    }
    Ok(held)
}

#[path = "watch.rs"]
pub mod watch;
