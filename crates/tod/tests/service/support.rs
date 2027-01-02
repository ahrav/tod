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
use tod::serve::layout::{Layout, SPOOL};
use tod::serve::run::{Board, Faults, Stepped, Stepper, StopAsked, Wait, Woke};
use tod::serve::stop::Stop;
use tod::serve::{Host, References, Stops};
use tod::stores;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{Record, RecordKind, RecordStore};
use tod_core::ports::wiring::Ports;
use tod_core::records::{
    ContentHash, DeliveryId, DeliveryKey, Event, EventKind, EventStatus, SourceId, Task, TaskState,
};
use tod_intake_spool::IntakeSpool;
use tod_store_sqlite::SqliteStore;

#[path = "case.rs"]
mod case;
pub use case::*;

pub const START: u64 = 1_750_000_000_000;

pub fn words(line: &[&str]) -> Vec<OsString> {
    line.iter().map(OsString::from).collect()
}

pub fn line() -> Vec<OsString> {
    words(&LINE)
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
pub fn guarded(wait: Wait, stops: Stops) -> (Wait, Stops) {
    guarded_within(SPIN, wait, stops)
}

pub fn guarded_within(spin: usize, mut wait: Wait, stops: Stops) -> (Wait, Stops) {
    let steps = Arc::new(AtomicU64::new(0));
    let counted = Arc::clone(&steps);
    let guarded: Stops = Arc::new(move |stop: Stop<'_>| {
        if let Stop::Stepped(_) = stop {
            let count = counted.fetch_add(1, Ordering::SeqCst) + 1;
            assert!(
                count <= spin as u64,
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

pub fn private_dirs(dir: &Path) {
    use std::os::unix::fs::DirBuilderExt;
    let mut made = fs::DirBuilder::new();
    made.recursive(true).mode(0o700);
    made.create(dir).expect("the directories are made");
}

pub fn unstopped() -> StopAsked {
    Arc::new(|| false)
}

pub fn looped(
    stepper: Stepper,
    faults: &Faults,
    wait: Wait,
    stops: &Stops,
    health: &mut tod::serve::health::HealthFile,
    board: &Board,
) -> u8 {
    tod::serve::run::run(stepper, faults, wait, &unstopped(), stops, health, board)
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
    ended_of(records, &events(records), count);
}

/// `ended_of` takes `events` for the events of the tasks of `records`.
pub fn ended_of(records: &dyn RecordStore, events: &[Event], count: usize) {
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

pub fn source() -> SourceId {
    SourceId::new("intake").expect("the source's name")
}

pub fn operator_ports(layout: &Layout, clock: &StoreClock) -> Ports {
    let opened = stores::open_on(layout.data(), clock.host()).expect("the stores open");
    tod::operator::ports(Arc::new(opened.records), Arc::new(opened.blobs))
}

/// `by_rule` names `TOD_TRIAGE=rule` beside a cap of 9000000000, `TOD_PROJECTS` and `TOD_REPLAY`.
pub fn by_rule(projects: Option<&str>, replay: Option<&str>) -> tod::serve::agent::Names {
    let mut names = tod::serve::agent::Names::default();
    (names[4], names[10]) = (Some("9000000000".into()), Some("rule".into()));
    (names[9], names[11]) = (projects.map(Into::into), replay.map(Into::into));
    names
}

pub const NAMES: [&str; 12] = [
    "TOD_AGENT",
    "TOD_AGENT_ENV",
    "TOD_UNIT_WRAP",
    "TOD_MODEL",
    "TOD_SPEND_CAP",
    "TOD_MODEL_REGIONS",
    "TOD_REGION_UNITS",
    "TOD_PRICE_IN",
    "TOD_PRICE_OUT",
    "TOD_PROJECTS",
    "TOD_TRIAGE",
    "TOD_REPLAY",
];

/// `name` sets each of `NAMES` that `values` holds in the environment of `command` and takes the others out.
pub fn name(command: &mut Command, values: &tod::serve::agent::Names) {
    for (key, value) in NAMES.into_iter().zip(values) {
        match value {
            Some(value) => command.env(key, value),
            None => command.env_remove(key),
        };
    }
}

/// The built binary under `values` ends at status 1 with the one line `found` and makes no path.
pub fn refused_start(values: &tod::serve::agent::Names, found: &str) {
    let case = Case::new("start-refused");
    let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
    command.arg("serve").args(LINE).current_dir(case.root());
    name(&mut command, values);
    let ran = ran_with(command, "tod", "");
    let line = format!("tod serve: agent: {found}\n");
    assert_eq!(String::from_utf8_lossy(&ran.stderr), line);
    assert_eq!(ran.status.code(), Some(1), "{ran:?}");
    assert!(ran.stdout.is_empty(), "{ran:?}");
    assert_eq!(listing(case.root()), [], "{found}");
    case.finish();
}

/// Each entry pairs an operation's id with its judgment, in the sink's order.
pub fn lines(layout: &Layout) -> Vec<(String, String)> {
    let sink = layout.data().join(tod::serve::layout::SINK);
    let text = fs::read_to_string(sink).expect("the sink's lines");
    let read = |line: &str| {
        let line: serde_json::Value = serde_json::from_str(line).expect("a line of the sink");
        let [key, digits] = ["key", "payload"].map(|name| line[name].as_str().expect("a text"));
        let byte = |at| u8::from_str_radix(&digits[at..at + 2], 16).expect("a byte");
        let bytes = (0..digits.len()).step_by(2).map(byte).collect();
        (
            key.to_owned(),
            String::from_utf8(bytes).expect("a judgment"),
        )
    };
    text.lines().map(read).collect()
}

pub fn pause(layout: &Layout, clock: &StoreClock) {
    operator::pause(&operator_ports(layout, clock)).expect("the pause commits");
}

pub fn resume(layout: &Layout, clock: &StoreClock) {
    operator::resume(&operator_ports(layout, clock)).expect("the resume commits");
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
    kept: Vec<Box<dyn Send>>,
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
            kept: Vec::new(),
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

    pub fn address(&mut self) -> Result<std::net::SocketAddr, Stopped> {
        loop {
            let line = self.read_line(OUT, "")?;
            if let Some(address) = started(&line) {
                return Ok(address);
            }
        }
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

    /// `kept` stays alive throughout the guard's destructor.
    pub fn keeping(mut self, kept: impl Send + 'static) -> Self {
        self.kept.push(Box::new(kept));
        self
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
const SIGKILL: i32 = 9;

#[cfg(target_os = "linux")]
pub fn process_state(pid: u32) -> char {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).expect("the child's process state");
    let (_, fields) = stat.rsplit_once(')').expect("the child's command name");
    fields.trim_start().chars().next().expect("the state field")
}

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

pub fn host(clock: &StoreClock, wait: Wait, stops: Stops) -> Host {
    let (wait, stops) = guarded(wait, stops);
    Host {
        store_clock: clock.host(),
        wait,
        wake: Arc::new(|| {}),
        stop_asked: unstopped(),
        stops,
        on_launch: Arc::new(|launch| launch),
        fns: fns(),
        read_deadline: tod::serve::READ_DEADLINE,
        read_wait: guarded_read(),
    }
}

pub fn entry(words: Vec<OsString>, root: &Path, host: Host) -> u8 {
    let stand_in = StandIn::serving(&keys());
    tod::serve::entry(
        words,
        root,
        host,
        references(),
        stand_in.program(),
        Default::default(),
    )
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

pub const PRINCIPAL: &str = "case-front-caller";

pub fn post(path: &str, body: &[u8]) -> Vec<u8> {
    declared(path, body, body.len())
}

pub fn declared(path: &str, body: &[u8], length: usize) -> Vec<u8> {
    let head = format!(
        "POST {path} HTTP/1.1\r\nHost: localhost\r\nx-tod-principal: {PRINCIPAL}\r\nContent-Length: {length}\r\n\r\n"
    );
    [head.as_bytes(), body].concat()
}

/// `admitted` is a request that the wired gate admits: an exact pair, one principal and no body.
pub fn admitted() -> Vec<u8> {
    format!("GET /v1/health HTTP/1.1\r\nHost: localhost\r\nx-tod-principal: {PRINCIPAL}\r\n\r\n")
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

pub type Talk = rustls::StreamOwned<rustls::ClientConnection, std::net::TcpStream>;

pub fn shaken(at: std::net::SocketAddr, config: &Arc<rustls::ClientConfig>) -> Talk {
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
    stream
}

pub fn exchange(
    at: std::net::SocketAddr,
    config: &Arc<rustls::ClientConfig>,
    request: &[u8],
) -> Vec<u8> {
    let mut stream = shaken(at, config);
    let _ = stream.write_all(request).and_then(|()| stream.flush());
    answered(stream)
}

pub fn answered(mut stream: Talk) -> Vec<u8> {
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
        self.0.address()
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
    standing_db(&layout.data().join(SPOOL).join(tod_intake_spool::FILE_NAME))
}

/// Opens the database that stands at `file`, and refuses an absent one and a link in its path.
pub fn standing_db(file: &Path) -> rusqlite::Connection {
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
    const NONBLOCK: i32 = 0o4000;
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

#[path = "twelve.rs"]
pub mod twelve;
#[path = "watch.rs"]
pub mod watch;
