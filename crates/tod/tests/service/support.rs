#![allow(
    dead_code,
    reason = "each test binary takes the part of the support it needs"
)]

use std::ffi::OsString;
use std::fs::{self, DirBuilder};
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tod::operator;
use tod::serve::layout::{Layout, SPOOL};
use tod::serve::run::{Stepped, Wait, Woke};
use tod::serve::stop::Stop;
use tod::serve::{Host, Stops};
use tod::stores;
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
    DeliveryKey, Event, EventKind, EventStatus, SourceId, Task, TaskState, Timestamp,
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

pub fn words(line: &[&str]) -> Vec<OsString> {
    line.iter().map(OsString::from).collect()
}

pub fn line() -> Vec<OsString> {
    words(&LINE)
}

pub struct Case {
    dir: PathBuf,
}

impl Case {
    pub fn new(name: &str) -> Self {
        static MADE: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("a time after the epoch")
            .as_nanos();
        let count = MADE.fetch_add(1, Ordering::Relaxed);
        let name = format!("{name}-{}-{nanos}-{count}", std::process::id());
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .expect("a new case directory");
        Self { dir }
    }

    pub fn at(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub fn root(&self) -> &Path {
        &self.dir
    }

    pub fn layout(&self) -> Layout {
        Layout::new(&self.dir)
    }

    pub fn finish(self) {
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
    let reset: Wait = Box::new(move |period| {
        steps.store(0, Ordering::SeqCst);
        wait(period)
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
    let spool = IntakeSpool::open(&layout.data.join(SPOOL)).expect("the case's spool handle");
    for id in ids {
        spool
            .append(&source(), &arrival(id))
            .expect("the append returns");
    }
}

pub fn open_records(layout: &Layout, clock: &StoreClock) -> SqliteStore {
    stores::open_on(&layout.data, clock.host())
        .expect("the stores open")
        .records
}

pub fn rows(records: &dyn RecordStore, kind: RecordKind) -> Vec<Record> {
    let rows = records.scan(kind).expect("a scan");
    rows.into_iter().map(|row| row.into_record()).collect()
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

pub fn health(layout: &Layout) -> serde_json::Value {
    let text = fs::read_to_string(&layout.health).expect("the health file reads");
    let pasted = text.lines().collect::<Vec<_>>().join(" ");
    serde_json::from_str(&pasted).expect("the pasted line parses as JSON")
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
    tod::serve::setup::source()
}

pub fn operator_ports(layout: &Layout, clock: &StoreClock) -> Ports {
    let opened = stores::open_on(&layout.data, clock.host()).expect("the stores open");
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

const ROLE: &str = "TOD_SERVE_ROLE";
const WORDS: &str = "TOD_SERVE_WORDS";

/// `role` returns the role and words that `spawn` passed to the child process.
pub fn role() -> Option<(String, Vec<OsString>)> {
    let role = std::env::var(ROLE).ok()?;
    let words = std::env::var(WORDS).expect("the parent names the words");
    let words: Vec<String> = serde_json::from_str(&words).expect("a list of words");
    Some((role, words.into_iter().map(OsString::from).collect()))
}

pub fn spawn(test: &str, role: &str, dir: &Path, words: &[&str]) -> Output {
    let exe = std::env::current_exe().expect("the test binary's path");
    Command::new(exe)
        .args([test, "--exact", "--nocapture", "--test-threads=1"])
        .env(ROLE, role)
        .env(
            WORDS,
            serde_json::to_string(words).expect("the words encode"),
        )
        .current_dir(dir)
        .stdin(Stdio::null())
        .output()
        .expect("the child runs")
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
        Stepped::Passed(pass) => matches!(pass.did, PassKind::Idle | PassKind::Quiet),
    }
}
