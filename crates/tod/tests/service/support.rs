#![allow(
    dead_code,
    reason = "each test binary takes the part of the support it needs"
)]

use std::ffi::OsString;
use std::fs;
use std::io::{ErrorKind, Read};
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use tod::operator;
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
        let found = fs::symlink_metadata(&self.dir).expect("the case directory reads");
        assert!(
            found.is_dir() && (found.dev(), found.ino()) == self.made,
            "{} is another directory than the one the case made",
            self.dir.display()
        );
        fs::remove_dir_all(&self.dir).expect("the case's directory is removed");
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
    }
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
    let opened = stores::open_on(layout.data(), clock.host()).expect("the stores open");
    ended(&opened.records, ids.len());
    let (events, tasks) = (events(&opened.records), tasks(&opened.records));
    for id in ids {
        let expected = arrival(id);
        let key = DeliveryKey::new(id).expect("a delivery key");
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
    let args = tod::serve::args::parse(line()).expect("the deployment's line");
    let wired = wire::wire(&args, case.root(), &clock.host(), &no_stops());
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
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    Child::start(command, role).ended()
}

/// `within` applies `CAPTURE` as a separate byte limit to each piped stream.
pub const CAPTURE: usize = 64 * 1024;

pub const OUT: usize = 0;
pub const ERR: usize = 1;

enum Piped {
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
        let err = String::from_utf8_lossy(&self.pipes[ERR].bytes);
        let why = format!(
            "the child of the role {} {why}; its standard error: {err}",
            self.role
        );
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

/// `inotify` reports events for each watched path and, for watched directories, their immediate entries.
#[cfg(target_os = "linux")]
pub mod watch {
    use std::ffi::{CString, c_char, c_int};
    use std::fs::{self, File};
    use std::io::Read;
    use std::os::fd::FromRawFd;
    use std::os::unix::ffi::OsStrExt;
    use std::path::{Path, PathBuf};

    unsafe extern "C" {
        fn inotify_init1(flags: c_int) -> c_int;
        fn inotify_add_watch(queue: c_int, path: *const c_char, mask: u32) -> c_int;
    }

    pub const OPEN: u32 = 0x20;
    /// `USES` covers reads, writes, opens, and closes of files opened for writing or read-only.
    pub const USES: u32 = 0x1 | 0x2 | 0x8 | 0x10 | OPEN;
    pub const MOVED_FROM: u32 = 0x40;
    pub const MOVED_TO: u32 = 0x80;
    pub const CREATE: u32 = 0x100;
    pub const DELETE: u32 = 0x200;
    pub const NAMES: u32 = MOVED_FROM | MOVED_TO | CREATE | DELETE;

    /// `Event` holds the watched path, the event's mask, and the child name for directory-entry events.
    pub type Event = (PathBuf, u32, String);

    /// `during` creates `end`, watches `paths` for `mask`, runs `run`, opens `end`, and returns the events
    /// queued before that open. It removes `end` by name.
    pub fn during<T>(
        end: &Path,
        paths: &[PathBuf],
        mask: u32,
        run: impl FnOnce() -> T,
    ) -> (T, Vec<Event>) {
        drop(File::create_new(end).expect("a new file that ends the reading"));
        // SAFETY: `inotify_init1` takes one integer and returns a new descriptor or -1.
        let queue = unsafe { inotify_init1(0) };
        assert!(queue >= 0, "an inotify instance");
        // SAFETY: `queue` is an open descriptor created above, and `file` is its only owner.
        let mut file = unsafe { File::from_raw_fd(queue) };
        let watch = |path: &Path, mask: u32| {
            let name = CString::new(path.as_os_str().as_bytes()).expect("a path");
            // SAFETY: `name` is a NUL-terminated string that outlives the call.
            let watched = unsafe { inotify_add_watch(queue, name.as_ptr(), mask) };
            assert!(watched >= 0, "a watch on {}", path.display());
            watched
        };
        let watched: Vec<c_int> = paths.iter().map(|path| watch(path, mask)).collect();
        let last = watch(end, OPEN);
        let out = run();
        drop(File::open(end).expect("the end file opens"));
        let (mut seen, mut bytes) = (Vec::new(), [0_u8; 4096]);
        'queue: loop {
            let read = file.read(&mut bytes).expect("the queue reads");
            let mut at = 0;
            while at < read {
                let word = |from: usize| {
                    let four = bytes[from..from + 4].try_into().expect("four bytes");
                    u32::from_ne_bytes(four)
                };
                let (id, bits, len) = (word(at), word(at + 4), word(at + 12) as usize);
                let name = bytes[at + 16..at + 16 + len]
                    .split(|byte| *byte == 0)
                    .next();
                let name = String::from_utf8_lossy(name.unwrap_or_default()).into_owned();
                at += 16 + len;
                if id == last.cast_unsigned() {
                    break 'queue;
                }
                let path = watched.iter().position(|wd| wd.cast_unsigned() == id);
                let path = path.map(|at| paths[at].clone()).unwrap_or_default();
                seen.push((path, bits, name));
            }
        }
        fs::remove_file(end).expect("the end file is removed");
        (out, seen)
    }
}

/// Outside Linux, `during` runs `run` and returns an empty event list.
#[cfg(not(target_os = "linux"))]
pub mod watch {
    use std::path::{Path, PathBuf};

    pub const OPEN: u32 = 0;
    pub const USES: u32 = 0;
    pub const MOVED_FROM: u32 = 0;
    pub const MOVED_TO: u32 = 0;
    pub const CREATE: u32 = 0;
    pub const NAMES: u32 = 0;

    pub type Event = (PathBuf, u32, String);

    pub fn during<T>(_: &Path, _: &[PathBuf], _: u32, run: impl FnOnce() -> T) -> (T, Vec<Event>) {
        (run(), Vec::new())
    }
}
