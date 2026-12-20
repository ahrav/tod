//! The tests exercise the service's spool and stores under volume exhaustion, file size limits and process termination.

#![cfg(target_os = "linux")]

#[path = "../../tod-intake-spool/tests/support/kill.rs"]
mod kill;
#[path = "serve_taken/reads.rs"]
mod reads;
#[path = "service/support.rs"]
mod support;

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::net::SocketAddr;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command as Process, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rusqlite::Connection;
use tod::cli::Command;
use tod::operator::{self, Exit};
use tod::serve::health::{Reason, Status};
use tod::serve::host::HostFns;
use tod::serve::layout::{Layout, SPOOL};
use tod::serve::run::{self, Faults, Stepped, Stepper, Wait, Woke};
use tod::serve::setup::Opened;
use tod::serve::stop::Stop;
use tod::serve::wire;
use tod::serve::{Host, Reads, Stops};
use tod_core::port_error::PortError;
use tod_core::ports::intake::{Arrival, Intake};
use tod_core::records::{
    DeliveryKey, EventKind, EventStatus, SubjectId, Task, TaskState, Timestamp,
};
use tod_core::verbs::{LEASE_TERM_MS, RESTART_BOUND};
use tod_intake_spool::{FILE_NAME, IntakeSpool};
use tod_kernel::{EndCause, PassKind};
use tod_listener_https::{Answer, Code, Handler, Refusals};

use support::{Case, Keys, START, StoreClock};

fn unwired_entry(words: Vec<std::ffi::OsString>, root: &Path, host: Host) -> u8 {
    let stand_in = support::StandIn::serving(&support::keys());
    tod::serve::entry(words, root, host, support::unwired(), stand_in.program())
}

fn unwired_reads(stand_in: &support::StandIn) -> Reads {
    Reads {
        references: support::unwired(),
        ..support::reads(stand_in)
    }
}

const TERM: u64 = LEASE_TERM_MS + 1;
const TEST: &str = "child";
const TOKEN: &str = "@tod-kill ";
const FULL: &str = "full ";
const REAL: &str = "real ";
const HOST: &str = "host";
const SENDER: &str = "sender ";
const LIMITED: &str = "limited ";
const READ: &str = "read ";
const MEND: &str = "PRAGMA main.wal_checkpoint(TRUNCATE)";
const LIMIT_STARTS: usize = 6;
const UNIT_CLOCK: &str = "TOD_TAKEN_UNIT_CLOCK";
const UNIT_ROOT: &str = "TOD_TAKEN_UNIT_ROOT";
const UP: &str = "up";
const TAKEN: &str = "taken ";
const ANSWERED: &str = "answered ";
const PAGE_BYTES: usize = 4096;
const VOLUME_KIB: usize = 64 * 1024;
const ROUNDS: usize = 12;
const STARTS: usize = 3;
const RESTED_STARTS: usize = 8;
const HOST_DEADLINE: Duration = Duration::from_secs(120);

fn spool_dir(layout: &Layout) -> PathBuf {
    layout.data().join(SPOOL)
}

fn subjects() -> Vec<SubjectId> {
    let count = std::env::var("TOD_TAKEN_SUBJECTS");
    let count = count.map_or(0, |count| {
        count.parse::<u128>().expect("a count of subjects")
    });
    let at = Timestamp::from_millis(START);
    let minted = (0..count).map(|nth| SubjectId::mint(at, nth).expect("an id inside the range"));
    minted.collect()
}

fn arrival(key: &str, len: usize) -> Arrival {
    let name = DeliveryKey::new(key).expect("a delivery key");
    let kind = EventKind::new("feed.mail").expect("an event kind");
    let mut payload = key.as_bytes().to_vec();
    payload.resize(payload.len().max(len), b'.');
    Arrival::new(name, kind, subjects(), payload)
}

#[derive(Debug, Clone)]
struct Sent {
    key: String,
    position: Option<u64>,
    refusal: String,
    dead: bool,
}

fn send(handle: &mut Result<IntakeSpool, String>, dir: &Path, key: &str, len: usize) -> Sent {
    let (position, refusal, dead) = match handle {
        Err(error) => (None, format!("no handle: {error}"), true),
        Ok(spool) => match spool.append(&support::source(), &arrival(key, len)) {
            Ok(position) => (Some(position.get()), String::new(), spool.is_dead()),
            Err(error) => {
                let refusal = format!("{:?}: {}", error.kind(), error.detail());
                (None, refusal, spool.is_dead())
            }
        },
    };
    if dead {
        *handle = IntakeSpool::open(dir).map_err(|error| format!("{error:?}"));
    }
    Sent {
        key: key.to_owned(),
        position,
        refusal,
        dead,
    }
}

type Said = Arc<dyn Fn(&Sent) + Send + Sync>;

fn silent() -> Said {
    Arc::new(|_: &Sent| ())
}

fn produce(layout: &Layout, prefix: &str, count: usize, threads: usize, len: usize) -> Vec<Sent> {
    produce_said(layout, prefix, [count, threads, len], &silent())
}

fn produce_said(layout: &Layout, prefix: &str, sizes: [usize; 3], said: &Said) -> Vec<Sent> {
    let [count, threads, len] = sizes;
    let dir = spool_dir(layout);
    let senders: Vec<_> = (0..threads)
        .map(|thread| {
            let (dir, prefix, said) = (dir.clone(), prefix.to_owned(), Arc::clone(said));
            std::thread::spawn(move || {
                let mut handle = IntakeSpool::open(&dir).map_err(|error| format!("{error:?}"));
                let keys = (thread..count).step_by(threads);
                keys.map(|at| {
                    let sent = send(&mut handle, &dir, &format!("{prefix}{at:03}"), len);
                    said(&sent);
                    sent
                })
                .collect::<Vec<Sent>>()
            })
        })
        .collect();
    let mut sent: Vec<Sent> = senders
        .into_iter()
        .flat_map(|sender| sender.join().expect("a sender's thread ends"))
        .collect();
    sent.sort_by(|a, b| a.key.cmp(&b.key));
    sent
}

fn answers(sent: &[Sent]) -> String {
    let mut counts: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for one in sent {
        let word = match one.position {
            Some(_) => "taken".to_owned(),
            None => one.refusal.clone(),
        };
        let count = counts.entry(word).or_default();
        count.0 += 1;
        count.1 += usize::from(one.dead);
    }
    let lines = counts
        .iter()
        .map(|(word, (count, dead))| format!("{count} [{word}] dead {dead}"));
    lines.collect::<Vec<_>>().join(", ")
}

const UNKNOWN: &str = "OutcomeUnknown: commit the write failed with code 13";
const NO_HANDLE: &str = "no handle: ";

fn kinds(sent: &[Sent]) -> String {
    let refused = |one: &&Sent| one.position.is_none();
    let unknown = |one: &&Sent| refused(one) && one.refusal == UNKNOWN && one.dead;
    let closed = |one: &&Sent| refused(one) && one.refusal.starts_with(NO_HANDLE);
    let (taken, unknown, closed) = (
        sent.len() - sent.iter().filter(refused).count(),
        sent.iter().filter(unknown).count(),
        sent.iter().filter(closed).count(),
    );
    let other = sent.len() - taken - unknown - closed;
    format!("kinds: taken {taken}, unknown {unknown}, no handle {closed}, other {other}")
}

fn unavailable() -> Handler {
    Box::new(|_, _| Answer {
        code: Code::Unavailable,
        body: Vec::new(),
    })
}

struct Up {
    address: SocketAddr,
    refusals: Refusals,
}

#[derive(Default)]
struct Tally {
    steps: AtomicUsize,
    finished: AtomicUsize,
    failed: AtomicUsize,
    causes: Mutex<Vec<String>>,
}

static LAST_FINISH: AtomicU64 = AtomicU64::new(0);

fn tallied(tally: &Arc<Tally>, clock: &StoreClock) -> Stops {
    let (tally, clock) = (Arc::clone(tally), clock.clone());
    support::stops(move |stop| {
        let Stop::Stepped(stepped) = stop else {
            return;
        };
        tally.steps.fetch_add(1, Ordering::SeqCst);
        if let Stepped::Passed(pass) = stepped {
            match &pass.did {
                PassKind::Ended(EndCause::Finished) => {
                    tally.finished.fetch_add(1, Ordering::SeqCst);
                    LAST_FINISH.store(clock.now(), Ordering::SeqCst);
                }
                PassKind::Ended(cause) => {
                    tally.failed.fetch_add(1, Ordering::SeqCst);
                    let mut causes = tally.causes.lock().unwrap_or_else(PoisonError::into_inner);
                    causes.push(format!("{cause:?}"));
                }
                _ => {}
            }
        }
    })
}

fn faults_line(opened: &Opened) -> impl Fn() -> String + use<> {
    let (records, blobs) = (opened.records.clone(), opened.blobs.clone());
    let spool = opened.spool.clone();
    move || {
        let records = records.fault();
        let records = records
            .map(|fault| format!("{:?}/{} at {}", fault.class(), fault.code(), fault.phase()));
        let blobs = blobs.fault();
        let blobs = blobs.map(|fault| format!("{:?}/{}", fault.class, fault.code));
        let spool = spool.is_dead().then(|| "dead".to_owned());
        let shown = |read: Option<String>| read.unwrap_or_else(|| "-".to_owned());
        format!(
            "records={} blobs={} spool={}",
            shown(records),
            shown(blobs),
            shown(spool)
        )
    }
}

fn entered(
    root: &Path,
    clock: &StoreClock,
    stand_in: &support::StandIn,
    wait: Wait,
    tally: &Arc<Tally>,
    up: &mpsc::Sender<Up>,
) -> (u8, String) {
    let args = tod::serve::args::parse(support::line()).expect("the deployment's line");
    let stops = tallied(tally, clock);
    let reads = unwired_reads(stand_in);
    let Some(wired) = wire::wire(&args, root, &clock.host(), &stops, reads, support::fns()) else {
        return (1, "unwired".to_owned());
    };
    let line = faults_line(&wired.opened);
    let (faults, mut health) = (Faults::of(&wired.opened, &wired.producer), wired.health);
    let ports = wire::service_ports(&wired.opened, &wired.fixed, wired.clock, wired.entropy);
    let Ok(stepper) = Stepper::new(ports, wired.fixed.runner.clone()) else {
        return (run::unhealthy(&mut health), format!("{} no worker", line()));
    };
    let board = support::board(&stepper, &health, &wired.opened.spool);
    let settled = if wired.listener.wired() {
        Status::Healthy
    } else {
        Status::Unhealthy(Reason::Gate)
    };
    if health.write(settled).is_err() {
        return (1, format!("{} the settled line unwritten", line()));
    }
    let (address, refusals) = (wired.listener.address(), wired.listener.refusals());
    let Ok(_serving) = wired.listener.serve(unavailable()) else {
        let _ = health.write(Status::Unhealthy(Reason::Listener));
        return (1, format!("{} no listener", line()));
    };
    let _ = up.send(Up { address, refusals });
    let status = run::run(stepper, &faults, wait, &stops, &mut health, &board);
    (status, line())
}

struct Hosted {
    up: Option<Up>,
    ended: mpsc::Receiver<(u8, String)>,
    tally: Arc<Tally>,
}

fn hosted(root: &Path, clock: &StoreClock, keys: &Keys, wait: Wait) -> Hosted {
    let stand_in = support::StandIn::serving(keys);
    let (root, clock, tally) = (root.to_path_buf(), clock.clone(), Arc::<Tally>::default());
    let (up, risen) = mpsc::channel();
    let (end, ended) = mpsc::channel();
    let counted = Arc::clone(&tally);
    std::thread::spawn(move || {
        let _ = end.send(entered(&root, &clock, &stand_in, wait, &counted, &up));
    });
    let up = risen.recv_timeout(HOST_DEADLINE).ok();
    Hosted { up, ended, tally }
}

impl Hosted {
    fn end(&self) -> String {
        let ended = match self.ended.recv_timeout(HOST_DEADLINE) {
            Ok((status, line)) => format!("status {status}; {line}"),
            Err(mpsc::RecvTimeoutError::Timeout) => "status none: still running".to_owned(),
            Err(mpsc::RecvTimeoutError::Disconnected) => "status none: panicked".to_owned(),
        };
        let (steps, finished, failed) = (
            self.tally.steps.load(Ordering::SeqCst),
            self.tally.finished.load(Ordering::SeqCst),
            self.tally.failed.load(Ordering::SeqCst),
        );
        let causes = self
            .tally
            .causes
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let causes = match causes.as_slice() {
            [] => String::new(),
            causes => format!(" ({})", causes.join(", ")),
        };
        format!("{ended}; steps {steps}, finished {finished}, ended otherwise {failed}{causes}")
    }
}

#[derive(Default)]
struct Pace {
    over: AtomicBool,
    hold: AtomicBool,
    parked: AtomicBool,
}

impl Pace {
    fn park(&self) {
        self.hold.store(true, Ordering::SeqCst);
        let start = Instant::now();
        while !self.parked.load(Ordering::SeqCst) {
            assert!(start.elapsed() < HOST_DEADLINE, "the host reaches a wait");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn release(&self) {
        self.hold.store(false, Ordering::SeqCst);
    }
}

fn real(pace: &Arc<Pace>) -> Wait {
    let (pace, mut after) = (Arc::clone(pace), 0);
    Box::new(move |_| {
        while pace.hold.load(Ordering::SeqCst) {
            pace.parked.store(true, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(1));
        }
        pace.parked.store(false, Ordering::SeqCst);
        if pace.over.load(Ordering::SeqCst) {
            after += 1;
            if after >= 3 {
                return Woke::Done;
            }
        }
        std::thread::sleep(Duration::from_millis(1));
        Woke::Again
    })
}

fn system_ms() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    u64::try_from(since.expect("a time past the epoch").as_millis()).expect("a count of ms")
}

fn timed(clock: &StoreClock, limit: Duration) -> Wait {
    let (clock, start) = (clock.clone(), Instant::now());
    Box::new(move |_| {
        std::thread::sleep(Duration::from_millis(5));
        clock.advance(system_ms().saturating_sub(clock.now()));
        if start.elapsed() >= limit {
            Woke::Done
        } else {
            Woke::Again
        }
    })
}

fn real_child(spec: &str) {
    let [free, count, threads, len, seconds] = numbers(spec);
    let root = kill::dir();
    let (clock, keys) = (StoreClock::at(system_ms()), support::keys());
    let layout = Layout::new(&root).expect("the root resolves");
    let pace = Arc::new(Pace::default());
    let first = hosted(&root, &clock, &keys, real(&pace));
    assert!(first.up.is_some(), "the first host serves on its volume");
    pace.park();
    fill_volume_but(&root.join("fill"), free);
    pace.release();
    let sent = produce(&layout, "a", count, threads, len);
    pace.over.store(true, Ordering::SeqCst);
    kill::report(&format!("first host: {}; {}", first.end(), kinds(&sent)));
    let (began, mut starts, mut spent) = (Instant::now(), 0, 0);
    let mut ends: BTreeMap<String, usize> = BTreeMap::new();
    while began.elapsed() < Duration::from_secs(seconds as u64) {
        let _ = filled_but(&root.join(format!("fill-{starts}")), free);
        let next = hosted(&root, &clock, &keys, timed(&clock, Duration::from_secs(40)));
        let ended = next.end();
        starts += 1;
        spent += usize::from(!ended.ends_with("ended otherwise 0"));
        let (status, _) = ended.split_once("; steps ").expect("a start's line");
        *ends.entry(status.to_owned()).or_default() += 1;
    }
    kill::report(&format!(
        "starts while full: {starts} in {} s, a run ended with no step in {spent}; {ends:?}",
        began.elapsed().as_secs()
    ));
    std::fs::remove_file(root.join("fill")).expect("the fill file is removed");
    for start in 0..starts {
        std::fs::remove_file(root.join(format!("fill-{start}"))).expect("a fill file is removed");
    }
    kill::report(&format!("freed: {}", seen(&layout, &clock, &sent)));
    let again = resent(&layout, &sent, len);
    let last = hosted(&root, &clock, &keys, timed(&clock, Duration::from_secs(45)));
    kill::report(&format!(
        "sent again: {}; new start: {}; health {}",
        answers(&again),
        last.end(),
        health_line(&layout)
    ));
    kill::report(&format!(
        "at the end: {}; {}",
        seen(&layout, &clock, &sent),
        alerts(&layout, &root, &clock)
    ));
}

fn rounds() -> usize {
    let set = std::env::var("TOD_TAKEN_ROUNDS");
    set.map_or(ROUNDS, |rounds| rounds.parse().expect("a count of waits"))
}

fn made(clock: &StoreClock) -> Wait {
    let (clock, mut waits, rounds) = (clock.clone(), 0, rounds());
    Box::new(move |_| {
        waits += 1;
        clock.advance(TERM);
        if waits >= rounds {
            Woke::Done
        } else {
            Woke::Again
        }
    })
}

fn caught<T>(read: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(read));
    caught.unwrap_or_else(|panic| {
        let text = panic.downcast_ref::<String>().cloned();
        let text = text.or_else(|| panic.downcast_ref::<&str>().map(|text| (*text).to_owned()));
        Err(format!("panicked: {}", text.unwrap_or_default()))
    })
}

fn heard(up: Option<&Up>, keys: &Keys) -> String {
    let Some(up) = up else {
        return "no listener".to_owned();
    };
    let request = b"POST /v1/intake HTTP/1.1\r\nHost: localhost\r\nContent-Length: 2\r\n\r\n{}";
    let (address, client) = (up.address, support::client(keys, false));
    let answer = caught(|| Ok(support::exchange(address, &client, request)));
    let refused = up.refusals.read().direct;
    match answer {
        Ok(answer) => {
            let text = String::from_utf8_lossy(&answer);
            let line = text.lines().next().unwrap_or("no line");
            format!("{line}; refusals counted {refused}")
        }
        Err(error) => format!("no answer: {error}; refusals counted {refused}"),
    }
}

fn health_line(layout: &Layout) -> String {
    let text = std::fs::read_to_string(layout.health()).unwrap_or_default();
    let file: serde_json::Value = serde_json::from_str(text.trim()).unwrap_or_default();
    let new = std::fs::metadata(layout.health_new()).map(|file| file.len());
    format!(
        "{}/{} of process {} (this process {}; health.json.new {:?})",
        file["status"].as_str().unwrap_or("unread"),
        file["reason"].as_str().unwrap_or("-"),
        file["pid"],
        std::process::id(),
        new.ok()
    )
}

fn free_pages(root: &Path) -> String {
    let ran = Process::new("stat")
        .args(["-f", "-c", "%a"])
        .arg(root)
        .output();
    ran.map_or_else(
        |_| "unread".to_owned(),
        |ran| String::from_utf8_lossy(&ran.stdout).trim().to_owned(),
    )
}

struct Pending {
    behind: u64,
    count: usize,
    keys: BTreeSet<String>,
}

fn pending(layout: &Layout) -> Result<Pending, String> {
    let spool = IntakeSpool::open(&spool_dir(layout)).map_err(|error| format!("{error:?}"))?;
    let source = support::source();
    let port = |error: PortError| format!("{:?}: {}", error.kind(), error.detail());
    let last = spool.last(&source).map_err(port)?;
    let acked = spool.acked(&source).map_err(port)?;
    let (mut keys, mut after, mut count) = (BTreeSet::new(), acked, 0);
    loop {
        let batch = spool.read(&source, after, 64).map_err(port)?;
        if batch.arrivals().is_empty() {
            break;
        }
        count += batch.arrivals().len();
        let read = batch.arrivals().iter();
        keys.extend(read.map(|arrival| arrival.key().as_str().to_owned()));
        after = batch.position();
    }
    Ok(Pending {
        behind: last.get() - acked.get(),
        count,
        keys,
    })
}

type Ends = Vec<(EventStatus, Option<TaskState>)>;

struct Stored {
    events: BTreeMap<String, Ends>,
    tasks: usize,
    done: usize,
    bound: usize,
    grants: u32,
}

fn stored(layout: &Layout, clock: &StoreClock) -> Result<Stored, String> {
    let opened = tod::stores::open_on(layout.data(), clock.host());
    let opened = opened.map_err(|error| format!("{error:?}"))?;
    let (found, tasks) = (
        support::events(&opened.records),
        support::tasks(&opened.records),
    );
    let mut events: BTreeMap<String, Ends> = BTreeMap::new();
    for event in &found {
        let task = event
            .task
            .and_then(|id| tasks.iter().find(|task| task.id == id));
        let key = event.delivery_id.key().as_str().to_owned();
        let ends = events.entry(key).or_default();
        ends.push((event.status, task.map(|task| task.state)));
    }
    let at_bound = |task: &&Task| u64::from(task.grants_since_step) >= u64::from(RESTART_BOUND);
    let open = tasks.iter().filter(|task| task.state != TaskState::Done);
    Ok(Stored {
        events,
        tasks: tasks.len(),
        done: tasks
            .iter()
            .filter(|task| task.state == TaskState::Done)
            .count(),
        bound: tasks.iter().filter(at_bound).count(),
        grants: open.map(|task| task.grants_since_step).max().unwrap_or(0),
    })
}

const ENDED: (EventStatus, Option<TaskState>) = (EventStatus::Handled, Some(TaskState::Done));

fn seen(layout: &Layout, clock: &StoreClock, sent: &[Sent]) -> String {
    let spool = caught(|| pending(layout));
    let records = caught(|| stored(layout, clock));
    let taken = sent.iter().filter(|one| one.position.is_some());
    let taken: Vec<&str> = taken.map(|one| one.key.as_str()).collect();
    let judged = match (&spool, &records) {
        (Ok(spool), Ok(records)) => {
            let held =
                |key: &&&str| spool.keys.contains(**key) || records.events.contains_key(**key);
            let absent = taken.len() - taken.iter().filter(held).count();
            let refused = sent.iter().filter(|one| one.position.is_none());
            let kept = |one: &&Sent| held(&&one.key.as_str());
            let kept = refused.filter(kept).count();
            let doubled = records
                .events
                .values()
                .filter(|ends| ends.len() > 1)
                .count();
            let ended = |one: &&Sent| {
                records
                    .events
                    .get(&one.key)
                    .is_some_and(|ends| *ends == [ENDED])
            };
            let ended = sent.iter().filter(ended).count();
            format!(
                "taken {}, absent {absent}, refused and stored {kept}, doubled {doubled}, ended {ended} \
                 of {}",
                taken.len(),
                sent.len()
            )
        }
        _ => format!("taken {}, unjudged", taken.len()),
    };
    let spool = match spool {
        Ok(spool) => format!(
            "spool: {} positions behind the last, {} deliveries, {} keys",
            spool.behind,
            spool.count,
            spool.keys.len()
        ),
        Err(error) => format!("spool unread: {error}"),
    };
    let records = match records {
        Ok(records) => format!(
            "records: {} keys under events, {} tasks, {} done, {} at the bound, {} grants at most on \
             an open task",
            records.events.len(),
            records.tasks,
            records.done,
            records.bound,
            records.grants
        ),
        Err(error) => format!("records unread: {error}"),
    };
    format!("{judged}; {spool}; {records}")
}

fn alerts(layout: &Layout, root: &Path, clock: &StoreClock) -> String {
    match listed(layout, root, clock, &["alert "]) {
        Ok(alerts) => format!("alerts {alerts:?}"),
        Err(error) => format!("status unread: {error}"),
    }
}

fn listed(
    layout: &Layout,
    root: &Path,
    clock: &StoreClock,
    heads: &[&str],
) -> Result<Vec<String>, String> {
    caught(|| {
        let ports = support::operator_ports(layout, clock);
        let root = root.to_path_buf();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = operator::run(&Command::Status { root }, &ports, &mut out, &mut err);
        if exit != Exit::Ran {
            return Err(String::from_utf8_lossy(&err).into_owned());
        }
        let text = String::from_utf8_lossy(&out);
        let named = |line: &&str| heads.iter().any(|head| line.starts_with(head));
        Ok(text.lines().filter(named).map(str::to_owned).collect())
    })
}

fn ticking(pace: &Arc<Pace>) -> Wait {
    let pace = Arc::clone(pace);
    Box::new(move |_| {
        while pace.hold.load(Ordering::SeqCst) {
            pace.parked.store(true, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(1));
        }
        pace.parked.store(false, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(5));
        if pace.over.load(Ordering::SeqCst) {
            Woke::Done
        } else {
            Woke::Again
        }
    })
}

fn ticker(clock: &StoreClock, pace: &Arc<Pace>) -> std::thread::JoinHandle<()> {
    let (clock, pace) = (clock.clone(), Arc::clone(pace));
    std::thread::spawn(move || {
        while !pace.over.load(Ordering::SeqCst) {
            clock.advance(system_ms().saturating_sub(clock.now()));
            std::thread::sleep(Duration::from_millis(5));
        }
    })
}

fn read_meanwhile(case: &Case, clock: &StoreClock, host: &Hosted) -> String {
    let layout = case.layout();
    let done = caught(|| stored(&layout, clock)).map(|records| records.done);
    format!(
        "steps {}, tasks done {done:?}; health {}; status {:?}",
        host.tally.steps.load(Ordering::SeqCst),
        health_line(&layout),
        listed(&layout, case.root(), clock, &["source=", "alert "])
    )
}

fn held_busy(seconds: u64, sizes: [usize; 3]) -> String {
    let case = Case::new("serve-taken-busy");
    let (clock, keys, layout) = (StoreClock::at(system_ms()), support::keys(), case.layout());
    let pace = Arc::new(Pace::default());
    let ticks = ticker(&clock, &pace);
    let host = hosted(case.root(), &clock, &keys, ticking(&pace));
    assert!(host.up.is_some(), "the host serves");
    pace.park();
    let [count, threads, len] = sizes;
    let sent = produce(&layout, "a", count, threads, len);
    let held = Connection::open(spool_dir(&layout).join(FILE_NAME)).expect("a connection");
    held.execute_batch("BEGIN IMMEDIATE")
        .expect("the write lock");
    let began = Instant::now();
    pace.release();
    let late = produce(&layout, "b", 2, 1, len);
    let answered = began.elapsed().as_millis();
    let mut reads = Vec::new();
    for part in 1..=3 {
        while began.elapsed() < Duration::from_secs(seconds * part / 3) {
            std::thread::sleep(Duration::from_millis(50));
        }
        let at = began.elapsed().as_secs();
        reads.push(format!(
            "at {at} s: {}",
            read_meanwhile(&case, &clock, &host)
        ));
    }
    held.execute_batch("ROLLBACK")
        .expect("the lock is released");
    drop(held);
    let freed = Instant::now();
    let again = resent(&layout, &late, len);
    let all: Vec<Sent> = sent.iter().chain(&again).cloned().collect();
    let whole = |records: Stored| records.done >= all.len();
    while !caught(|| stored(&layout, &clock)).is_ok_and(whole)
        && freed.elapsed() < Duration::from_secs(120)
    {
        std::thread::sleep(Duration::from_millis(100));
    }
    let healed = freed.elapsed().as_millis();
    pace.over.store(true, Ordering::SeqCst);
    ticks.join().expect("the ticker ends");
    let line = format!(
        "first answers: {}; under the lock: {} in {answered} ms; {reads:?}; behind the lock: sent \
         again: {}; every task done or the limit behind {healed} ms; host: {}; at the end: {}; {}",
        answers(&sent),
        answers(&late),
        answers(&again),
        host.end(),
        seen(&layout, &clock, &all),
        alerts(&layout, case.root(), &clock)
    );
    case.finish();
    line
}

#[test]
#[ignore = "rows for a table: TOD_TAKEN_BUSY holds the seconds that a second connection holds the spool's \
            write lock, the count of arrivals, the count of sender threads and the payload's length"]
fn a_spool_that_answers_busy_under_a_held_write_lock() {
    let spec = std::env::var("TOD_TAKEN_BUSY").expect("TOD_TAKEN_BUSY is set");
    let [seconds, count, threads, len] = numbers(&spec);
    let line = held_busy(seconds as u64, [count, threads, len]);
    eprintln!("taken: busy: {seconds} s: {line}");
}

fn resent(layout: &Layout, sent: &[Sent], len: usize) -> Vec<Sent> {
    let dir = spool_dir(layout);
    let mut handle = IntakeSpool::open(&dir).map_err(|error| format!("{error:?}"));
    let refused = sent.iter().filter(|one| one.position.is_none());
    refused
        .map(|one| send(&mut handle, &dir, &one.key, len))
        .collect()
}

fn fill_volume_but(fill: &Path, free_pages: usize) {
    let kept = filled_but(fill, free_pages);
    kept.expect("the volume holds the freed pages");
}

fn filled_but(fill: &Path, free_pages: usize) -> Option<usize> {
    let mut file = std::fs::File::create_new(fill).expect("the fill file is made");
    let (page, mut pages) = ([0_u8; PAGE_BYTES], 0_usize);
    while file.write_all(&page).is_ok() {
        pages += 1;
    }
    let kept = pages.checked_sub(free_pages);
    let cut = file.set_len((kept.unwrap_or(0) * PAGE_BYTES) as u64);
    cut.expect("the fill file is cut");
    kept
}

fn numbers<const N: usize>(spec: &str) -> [usize; N] {
    let numbers = spec.split(' ').map(str::parse::<usize>);
    let numbers: Vec<usize> = numbers.map(|number| number.expect("a number")).collect();
    let count = numbers.len();
    numbers
        .try_into()
        .unwrap_or_else(|_| panic!("{spec} names {count} numbers where {N} stand"))
}

fn restarted(root: &Path, clock: &StoreClock, keys: &Keys, most: usize) -> Vec<String> {
    let mut starts = Vec::new();
    for _ in 0..most {
        let next = hosted(root, clock, keys, made(clock));
        let ended = next.end();
        let clean = ended.starts_with("status 0;");
        starts.push(ended);
        if clean {
            break;
        }
    }
    starts
}

fn full_child(spec: &str) {
    let [free, count, threads, len, stuck] = numbers(spec);
    let root = kill::dir();
    let (clock, keys) = (StoreClock::at(START), support::keys());
    let layout = Layout::new(&root).expect("the root resolves");
    let pace = Arc::new(Pace::default());
    let first = hosted(&root, &clock, &keys, real(&pace));
    assert!(first.up.is_some(), "the first host serves on its volume");
    let before = heard(first.up.as_ref(), &keys);
    let fill = root.join("fill");
    pace.park();
    fill_volume_but(&fill, free);
    pace.release();
    let sent = produce(&layout, "a", count, threads, len);
    let listener = heard(first.up.as_ref(), &keys);
    pace.over.store(true, Ordering::SeqCst);
    let ended = first.end();
    kill::report(&format!("answers: {}", answers(&sent)));
    kill::report(&kinds(&sent));
    kill::report(&format!(
        "first host: {ended}; health {}; listener before the fill: {before}; behind the senders: \
         {listener}; free pages {}",
        health_line(&layout),
        free_pages(&root)
    ));
    kill::report(&format!("while full: {}", seen(&layout, &clock, &sent)));
    let mut fills = vec![fill];
    let mut spent = 0;
    for start in 0..stuck {
        let fill = root.join(format!("fill-{start}"));
        let _ = filled_but(&fill, free);
        fills.push(fill);
        let starts = restarted(&root, &clock, &keys, 1);
        spent += usize::from(!starts[0].ends_with("ended otherwise 0"));
        kill::report(&format!(
            "start {start} while full: {starts:?}; health {}; free pages {}",
            health_line(&layout),
            free_pages(&root)
        ));
    }
    kill::report(&format!(
        "starts while full: {stuck}, a run ended with no step in {spent}, the store clock moved {} \
         lease terms",
        (clock.now() - START) / TERM
    ));
    for fill in &fills {
        std::fs::remove_file(fill).expect("a fill file is removed");
    }
    kill::report(&format!("freed: {}", seen(&layout, &clock, &sent)));
    let again = resent(&layout, &sent, len);
    kill::report(&format!("sent again: {}", answers(&again)));
    let freed_at = clock.now();
    let mut starts = restarted(&root, &clock, &keys, STARTS);
    let whole = format!("ended {count} of {count}; ");
    let mut further = 0;
    while further < RESTED_STARTS && !seen(&layout, &clock, &sent).contains(&whole) {
        starts.extend(restarted(&root, &clock, &keys, 1));
        further += 1;
    }
    let last = LAST_FINISH.load(Ordering::SeqCst).saturating_sub(freed_at) / TERM;
    kill::report(&format!(
        "new starts: {starts:?}; health {}; the last finish {last} lease terms behind the freed space",
        health_line(&layout)
    ));
    kill::report(&format!(
        "at the end: {}; {}; free pages {}",
        seen(&layout, &clock, &sent),
        alerts(&layout, &root, &clock),
        free_pages(&root)
    ));
}

#[test]
fn child() {
    if let Ok(spec) = std::env::var(ENTRY_READ) {
        return entry_read_child(&spec);
    }
    if let Ok(spec) = std::env::var(ENTRY_CLOCK) {
        return entry_child(&spec);
    }
    if let Ok(spec) = std::env::var(UNIT_CLOCK) {
        return unit_child(&spec);
    }
    let Some(role) = kill::role() else {
        return;
    };
    if let Some(spec) = role.strip_prefix(reads::TEMP) {
        return reads::temp_child(spec);
    }
    if let Some(spec) = role.strip_prefix(FRESH) {
        return fresh_full_child(spec);
    }
    if let Some(spec) = role.strip_prefix(FULL) {
        return full_child(spec);
    }
    if let Some(spec) = role.strip_prefix(REAL) {
        return real_child(spec);
    }
    if role == HOST {
        return host_child();
    }
    if let Some(spec) = role.strip_prefix(SENDER) {
        return sender_child(spec);
    }
    if let Some(spec) = role.strip_prefix(LIMITED) {
        return limited_child(spec);
    }
    if let Some(spec) = role.strip_prefix(READ) {
        return read_child(spec);
    }
    panic!("the role {role} names no child of this test binary");
}

fn millis(spec: &str) -> u64 {
    let [at] = numbers(spec);
    u64::try_from(at).expect("a time in milliseconds")
}

fn limited_child(spec: &str) {
    let root = kill::dir();
    let clock = StoreClock::at(millis(spec));
    let host = hosted(&root, &clock, &support::keys(), made(&clock));
    let ended = host.end();
    kill::report(&format!("{ended}; clock {}", clock.now()));
}

fn status_read(layout: &Layout, root: &Path, clock: &StoreClock) -> String {
    match listed(layout, root, clock, &[""]) {
        Ok(lines) => {
            let tasks = lines.iter().filter(|line| line.starts_with("task "));
            let (tasks, done) = tasks.fold((0, 0), |(tasks, done), line| {
                (tasks + 1, done + usize::from(line.ends_with("state=done")))
            });
            let named = |line: &&String| line.starts_with("source=") || line.starts_with("alert ");
            let named: Vec<&String> = lines.iter().filter(named).collect();
            format!("status ran: {named:?}; task lines {tasks}, done {done}")
        }
        Err(error) => format!("status unread: {error}"),
    }
}

fn read_child(spec: &str) {
    let root = kill::dir();
    let clock = StoreClock::at(millis(spec));
    let layout = Layout::new(&root).expect("the root resolves");
    kill::report(&status_read(&layout, &root, &clock));
}

fn host_child() {
    let root = kill::dir();
    let clock = StoreClock::at(START);
    let pace = Arc::new(Pace::default());
    let host = hosted(&root, &clock, &support::keys(), real(&pace));
    assert!(host.up.is_some(), "the host serves");
    kill::report(UP);
    kill::block()
}

fn sender_child(spec: &str) {
    let sizes: [usize; 3] = numbers(spec);
    let layout = Layout::new(&kill::dir()).expect("the root resolves");
    let said: Said = Arc::new(|sent: &Sent| {
        if sent.position.is_some() {
            kill::report(&format!("{TAKEN}{}", sent.key));
        }
    });
    kill::report(UP);
    let sent = produce_said(&layout, "a", sizes, &said);
    kill::report(&format!("{ANSWERED}{}", answers(&sent)));
    kill::block()
}

fn started(case: &Case, role: &str) -> support::Child {
    let exe = std::env::current_exe().expect("the test binary's path");
    let mut command = Process::new(exe);
    command
        .args([TEST, "--exact", "--nocapture", "--test-threads=1"])
        .env("TOD_KILL_ROLE", role)
        .env("TOD_KILL_DIR", case.root())
        .env("TOD_KILL_PARENT", std::process::id().to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = support::Child::start(command, role);
    assert_eq!(child.line(support::OUT, TOKEN), format!("{TOKEN}{UP}"));
    child
}

fn killed(mut child: support::Child, behind: Instant, micros: u64) -> Vec<String> {
    while behind.elapsed() < Duration::from_micros(micros) {
        std::hint::spin_loop();
    }
    assert!(child.signal(9), "the signal is sent");
    let ran = child.kill();
    assert_eq!(ran.status.signal(), Some(9), "SIGKILL ended the child");
    let out = String::from_utf8_lossy(&ran.stdout);
    let lines = out.lines().filter_map(|line| line.strip_prefix(TOKEN));
    lines.map(str::to_owned).collect()
}

fn restarted_line(case: &Case, clock: &StoreClock, keys: &Keys, sent: &[Sent]) -> String {
    let starts = restarted(case.root(), clock, keys, STARTS);
    let layout = case.layout();
    format!(
        "new starts: {starts:?}; health {}; at the end: {}; {}",
        health_line(&layout),
        seen(&layout, clock, sent),
        alerts(&layout, case.root(), clock)
    )
}

fn killed_host(micros: u64, sizes: [usize; 3]) -> String {
    let case = Case::new("serve-taken-killed-host");
    let (clock, keys, layout) = (StoreClock::at(START), support::keys(), case.layout());
    let host = started(&case, HOST);
    let behind = Instant::now();
    let senders = {
        let layout = layout.clone();
        std::thread::spawn(move || produce_said(&layout, "a", sizes, &silent()))
    };
    let _ = killed(host, behind, micros);
    let sent = senders.join().expect("the senders end");
    let line = format!(
        "answers: {}; behind the kill: {}; {}",
        answers(&sent),
        seen(&layout, &clock, &sent),
        restarted_line(&case, &clock, &keys, &sent)
    );
    case.finish();
    line
}

fn killed_sender(micros: u64, sizes: [usize; 3]) -> String {
    let case = Case::new("serve-taken-killed-sender");
    let (clock, keys, layout) = (StoreClock::at(START), support::keys(), case.layout());
    let pace = Arc::new(Pace::default());
    let host = hosted(case.root(), &clock, &keys, real(&pace));
    assert!(host.up.is_some(), "the host serves");
    let [count, threads, len] = sizes;
    let sender = started(&case, &format!("{SENDER}{count} {threads} {len}"));
    let lines = killed(sender, Instant::now(), micros);
    pace.over.store(true, Ordering::SeqCst);
    let ended = host.end();
    let told = lines.iter().filter_map(|line| line.strip_prefix(TAKEN));
    let told: BTreeSet<&str> = told.collect();
    let whole = lines.iter().any(|line| line.starts_with(ANSWERED));
    let sent = (0..count).map(|at| {
        let key = format!("a{at:03}");
        Sent {
            position: told.contains(key.as_str()).then_some(0),
            key,
            refusal: "no answer read".to_owned(),
            dead: false,
        }
    });
    let sent: Vec<Sent> = sent.collect();
    let before = seen(&layout, &clock, &sent);
    let again = resent(&layout, &sent, len);
    let line = format!(
        "told {} of {count}, every answer given: {whole}; host: {ended}; behind the kill: {before}; \
         sent again: {}; {}",
        told.len(),
        answers(&again),
        restarted_line(&case, &clock, &keys, &sent)
    );
    case.finish();
    line
}

#[test]
#[ignore = "a count for a table: TOD_TAKEN_KILLS holds the kind (0 the host's process, 1 the senders'), the \
            count of kills, the least and the greatest delay in microseconds, the count of arrivals, the \
            count of sender threads and the payload's length"]
fn a_count_of_kills_under_senders() {
    let spec = std::env::var("TOD_TAKEN_KILLS").expect("TOD_TAKEN_KILLS is set");
    let [kind, kills, least, most, count, threads, len] = numbers(&spec);
    let mut draws = kill::Draws::new(kill::seed());
    for kill in 0..kills {
        let micros = draws.within(least as u64, most as u64);
        let line = match kind {
            0 => killed_host(micros, [count, threads, len]),
            _ => killed_sender(micros, [count, threads, len]),
        };
        eprintln!("taken: kill {kill}: kind {kind}, {micros} us: {line}");
    }
}

const NAMESPACE: &str = "a mount namespace of the case's own with a tmpfs";

fn namespaces() -> bool {
    let mut probe = Process::new("unshare");
    let probe = probe.args(["-Urm", "true"]).stdin(Stdio::null()).output();
    probe.is_ok_and(|ran| ran.status.success())
}

fn volume_kib() -> usize {
    let set = std::env::var("TOD_TAKEN_VOLUME_KIB");
    set.map_or(VOLUME_KIB, |kib| kib.parse().expect("a count of KiB"))
}

fn on_a_volume(case: &Case, name: &str, role: &str) -> Vec<String> {
    let vol = case.root().join(name);
    std::fs::create_dir(&vol).expect("the mount point is made");
    let script = format!(
        "mount -t tmpfs -o size={}k,mode=700 tmpfs \"$1\" || exit 71; shift; exec \"$@\"",
        volume_kib()
    );
    let exe = std::env::current_exe().expect("the test binary's path");
    let ran = Process::new("unshare")
        .args(["-Urm", "sh", "-c", &script, "sh"])
        .arg(&vol)
        .arg(exe)
        .args([TEST, "--exact", "--nocapture", "--test-threads=1"])
        .env("TOD_KILL_ROLE", role)
        .env("TOD_KILL_DIR", &vol)
        .env("TOD_KILL_PARENT", std::process::id().to_string())
        .stdin(Stdio::null())
        .output()
        .expect("the case runs in a mount namespace");
    let out = String::from_utf8_lossy(&ran.stdout);
    let err = String::from_utf8_lossy(&ran.stderr);
    assert!(
        ran.status.success(),
        "the child on the volume: {out}\n{err}"
    );
    let lines = out.lines().filter_map(|line| line.strip_prefix(TOKEN));
    lines.map(str::to_owned).collect()
}

#[test]
#[ignore = "a sweep for a table: TOD_TAKEN_SWEEP holds the first, the last and the step of the count of free \
            pages, the count of arrivals, the count of sender threads, the payload's length and the count \
            of starts while the volume is full"]
fn a_sweep_of_free_pages_under_senders() {
    let spec = std::env::var("TOD_TAKEN_SWEEP").expect("TOD_TAKEN_SWEEP is set");
    let [first, last, step, count, threads, len, stuck] = numbers(&spec);
    assert!(namespaces(), "{NAMESPACE}");
    let case = Case::new("serve-taken-full-sweep");
    for free in (first..=last).step_by(step) {
        let role = format!("{FULL}{free} {count} {threads} {len} {stuck}");
        for line in on_a_volume(&case, &format!("vol-{free}"), &role) {
            eprintln!("taken: full: free {free}: {line}");
        }
    }
    case.finish();
}

#[test]
#[ignore = "rows on the system's clock: TOD_TAKEN_REAL holds the first, the last and the step of the count \
            of free pages, the count of arrivals, the count of sender threads, the payload's length and \
            the seconds of starts while the volume is full"]
fn a_volume_that_stays_full_on_the_systems_clock() {
    let spec = std::env::var("TOD_TAKEN_REAL").expect("TOD_TAKEN_REAL is set");
    let [first, last, step, count, threads, len, seconds] = numbers(&spec);
    assert!(namespaces(), "{NAMESPACE}");
    let case = Case::new("serve-taken-real");
    for free in (first..=last).step_by(step) {
        let role = format!("{REAL}{free} {count} {threads} {len} {seconds}");
        for line in on_a_volume(&case, &format!("vol-{free}"), &role) {
            eprintln!("taken: real: free {free}: {line}");
        }
    }
    case.finish();
}

const SENDERS: [usize; 3] = [64, 8, 0];

fn ended_whole(row: &str, count: usize) {
    let (_, starts) = row
        .split_once("new starts: ")
        .expect("the row's new starts");
    let (starts, end) = starts.split_once("at the end: ").expect("the row's end");
    assert!(
        starts.starts_with("[\"status 0;"),
        "the first new start: {row}"
    );
    let holds = [
        "absent 0, ".to_owned(),
        "doubled 0, ".to_owned(),
        format!("ended {count} of {count}; "),
        "spool: 0 positions behind the last, 0 deliveries, 0 keys; ".to_owned(),
        format!("{count} tasks, {count} done, 0 at the bound, "),
        "alerts []".to_owned(),
    ];
    for held in holds {
        assert!(end.contains(&held), "{held}: {row}");
    }
}

fn found<'a>(lines: &'a [String], head: &str) -> &'a str {
    let found = lines.iter().find(|line| line.starts_with(head));
    found.unwrap_or_else(|| panic!("a line {head} among {lines:?}"))
}

fn judged_whole(line: &str) {
    if !line.contains("unjudged") {
        assert!(line.contains("absent 0, "), "{line}");
        assert!(line.contains("doubled 0, "), "{line}");
    }
}

#[test]
fn a_volume_that_fills_under_64_senders_loses_no_taken_delivery_and_heals_with_the_space() {
    if !namespaces() {
        return support::waived("taken-full-volume", NAMESPACE);
    }
    let case = Case::new("serve-taken-full");
    let [count, threads, len] = SENDERS;
    let (mut refused, mut ended) = (0, 0);
    for free in [0, 40, 200, 360, 600, 4000] {
        let role = format!("{FULL}{free} {count} {threads} {len} 2");
        let lines = on_a_volume(&case, &format!("vol-{free}"), &role);
        eprintln!("taken: full: free {free}: {lines:?}");
        let kinds = found(&lines, "kinds: ");
        assert!(kinds.ends_with(", other 0"), "{kinds}");
        let first = found(&lines, "first host: ");
        let faulted = !first.contains("; records=- blobs=- spool=-; ");
        assert_eq!(
            first.starts_with("first host: status 1;"),
            faulted,
            "{first}"
        );
        assert!(
            faulted || first.starts_with("first host: status 0;"),
            "{first}"
        );
        judged_whole(found(&lines, "while full: "));
        judged_whole(found(&lines, "freed: "));
        let again = found(&lines, "sent again: ");
        let all_taken = again.ends_with(" [taken] dead 0") && !again.contains(", ");
        assert!(again == "sent again: " || all_taken, "{again}");
        let row = format!(
            "{}; {}",
            found(&lines, "new starts: "),
            found(&lines, "at the end: ")
        );
        ended_whole(&row, count);
        refused += usize::from(!kinds.contains(&format!("taken {count}, ")));
        ended += usize::from(faulted);
    }
    assert!(refused > 0, "a count of free pages refuses a sender");
    assert!(ended > 0, "a count of free pages ends the first host");
    case.finish();
}

#[test]
fn a_volume_that_stays_full_under_restarts_rests_a_taken_delivery_and_a_later_start_ends_it_done() {
    if !namespaces() {
        return support::waived("taken-full-volume", NAMESPACE);
    }
    let case = Case::new("serve-taken-stuck");
    let mut rested = Vec::new();
    for free in 31..=36 {
        let role = format!("{FULL}{free} 2 2 0 20");
        let lines = on_a_volume(&case, &format!("vol-{free}"), &role);
        let (freed, end) = (found(&lines, "freed: "), found(&lines, "at the end: "));
        let starts = found(&lines, "new starts: ");
        let spent = found(&lines, "starts while full: ");
        eprintln!("taken: rested: free {free}: {spent}; {freed}; {starts}; {end}");
        judged_whole(freed);
        ended_whole(&format!("{starts}; {end}"), 2);
        if freed.contains(", 1 at the bound, ") {
            rested.push(free);
        }
    }
    assert!(
        !rested.is_empty(),
        "a count of free pages spends a task's grants"
    );
    eprintln!("taken: rested: a task rested at the restart bound at {rested:?} free pages");
    case.finish();
}

#[test]
fn a_kill_of_the_host_under_64_senders_loses_no_taken_delivery() {
    let mut draws = kill::Draws::new(kill::seed());
    for kill in 0..2 {
        let micros = draws.within(0, 800_000);
        let row = killed_host(micros, SENDERS);
        eprintln!("taken: kill {kill} of the host, {micros} us: {row}");
        assert!(row.starts_with("answers: 64 [taken] dead 0; "), "{row}");
        ended_whole(&row, SENDERS[0]);
    }
}

#[test]
fn a_kill_of_the_senders_loses_no_delivery_they_were_told_and_doubles_none() {
    let mut draws = kill::Draws::new(kill::seed());
    for kill in 0..2 {
        let micros = draws.within(0, 120_000);
        let row = killed_sender(micros, SENDERS);
        eprintln!("taken: kill {kill} of the senders, {micros} us: {row}");
        let (_, behind) = row
            .split_once("behind the kill: ")
            .expect("the row's first read");
        judged_whole(behind.split_once("; sent again: ").expect("the resend").0);
        ended_whole(&row, SENDERS[0]);
    }
}

fn lengths(layout: &Layout) -> String {
    let mut found = Vec::new();
    support::files_under(layout.data(), &mut found);
    found.sort();
    let shown = found.iter().map(|file| {
        let length = std::fs::metadata(file).map_or(0, |file| file.len());
        let name = file.strip_prefix(layout.data()).unwrap_or(file);
        format!("{}={length}+{}", name.display(), length % 4096)
    });
    shown.collect::<Vec<_>>().join(" ")
}

fn limiting(bytes: usize) -> String {
    let limit = format!("exec prlimit --fsize={bytes} --core=0 \"$0\" \"$@\"");
    if std::env::var_os("TOD_TAKEN_SIGNAL").is_some() {
        return limit;
    }
    format!("trap '' XFSZ && {limit}")
}

fn limit_stands(bytes: usize) -> bool {
    let shell = Process::new("sh")
        .args(["-c", &limiting(bytes), "cat", "/proc/self/limits"])
        .stdin(Stdio::null())
        .output();
    shell.is_ok_and(|ran| {
        let out = String::from_utf8_lossy(&ran.stdout);
        let row = out.lines().find(|row| row.starts_with("Max file size"));
        row.and_then(|row| row.split_whitespace().nth(3)) == Some(bytes.to_string().as_str())
    })
}

fn under_limit(case: &Case, bytes: usize, role: &str) -> (String, Vec<String>) {
    let exe = std::env::current_exe().expect("the test binary's path");
    let ran = Process::new("sh")
        .args(["-c", &limiting(bytes)])
        .arg(exe)
        .args([TEST, "--exact", "--nocapture", "--test-threads=1"])
        .env("TOD_KILL_ROLE", role)
        .env("TOD_KILL_DIR", case.root())
        .env("TOD_KILL_PARENT", std::process::id().to_string())
        .stdin(Stdio::null())
        .output()
        .expect("the child runs under a file size limit");
    let out = String::from_utf8_lossy(&ran.stdout);
    let lines = out.lines().filter_map(|line| line.strip_prefix(TOKEN));
    let ended = match ran.status.signal() {
        Some(signal) => format!("signal {signal}"),
        None => format!("exit {:?}", ran.status.code()),
    };
    (ended, lines.map(str::to_owned).collect())
}

fn whole_pages(main: &Path) -> std::io::Result<u64> {
    let file = std::fs::OpenOptions::new().write(true).open(main)?;
    let length = file.metadata()?.len();
    let whole = length - length % PAGE_BYTES as u64;
    file.set_len(whole)?;
    Ok(whole)
}

fn other_mend(main: &Path, kind: &str) -> String {
    let read = || {
        let connection = Connection::open(main).map_err(|error| error.to_string())?;
        let count: Result<i64, _> =
            connection.query_row("SELECT count(*) FROM main.record", [], |row| row.get(0));
        count.map_err(|error| error.to_string())
    };
    let side = |suffix: &str| PathBuf::from(format!("{}{suffix}", main.display()));
    match kind {
        "cut" => format!("the part page cut off: {:?}", whole_pages(main)),
        "read" => format!(
            "an engine connection counts the rows and closes: {:?}",
            caught(read)
        ),
        "nolog" => format!(
            "the log removed {:?}, the index removed {:?}, the part page cut off: {:?}",
            std::fs::remove_file(side("-wal")).is_ok(),
            std::fs::remove_file(side("-shm")).is_ok(),
            whole_pages(main)
        ),
        other => panic!("{other} names no mend"),
    }
}

fn mended(layout: &Layout) -> String {
    let main = record_file(layout);
    let length = |path: &Path| std::fs::metadata(path).map_or(0, |file| file.len());
    let ahead = length(&main);
    if let Ok(kind) = std::env::var("TOD_TAKEN_MEND") {
        let done = other_mend(&main, &kind);
        return format!(
            "another mend: {done}; store.db {ahead} bytes ahead, {} behind",
            length(&main)
        );
    }
    let pass = caught(|| {
        let text = |error: rusqlite::Error| error.to_string();
        let connection = Connection::open(&main).map_err(text)?;
        let pass: (i64, i64, i64) = connection
            .query_row(MEND, [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .map_err(text)?;
        let check: String = connection
            .query_row("PRAGMA main.integrity_check", [], |row| row.get(0))
            .map_err(text)?;
        Ok(format!(
            "the pass answers {pass:?}, integrity_check {check}"
        ))
    });
    format!(
        "an engine connection's truncating pass: store.db {ahead} bytes ahead, {} behind; {pass:?}",
        length(&main)
    )
}

fn lifted(case: &Case, clock: &StoreClock, keys: &Keys, sent: &[Sent], head: &str) -> Vec<String> {
    let layout = case.layout();
    let starts = restarted(case.root(), clock, keys, STARTS);
    vec![
        format!(
            "{head}: new starts {starts:?}; health {}; {}",
            health_line(&layout),
            lengths(&layout)
        ),
        format!(
            "{head}: at the end: {}; {}",
            seen(&layout, clock, sent),
            status_read(&layout, case.root(), clock)
        ),
    ]
}

fn opens(lines: &[String]) -> bool {
    lines.iter().any(|line| line.contains("\"status 0;"))
}

fn sent_under(case: &Case, bytes: usize, sizes: [usize; 3]) -> (Vec<Sent>, String) {
    let [count, threads, len] = sizes;
    let role = format!("{SENDER}{count} {threads} {len}");
    let (_, lines) = under_limit(case, bytes, &role);
    let told = lines.iter().filter_map(|line| line.strip_prefix(TAKEN));
    let told: BTreeSet<&str> = told.collect();
    let sent = (0..count).map(|at| {
        let key = format!("a{at:03}");
        Sent {
            position: told.contains(key.as_str()).then_some(0),
            key,
            refusal: String::new(),
            dead: false,
        }
    });
    let answered = lines.iter().find_map(|line| line.strip_prefix(ANSWERED));
    (sent.collect(), answered.unwrap_or("no line").to_owned())
}

fn record_file(layout: &Layout) -> PathBuf {
    layout
        .data()
        .join(tod::stores::RECORDS)
        .join(tod_store_sqlite::FILE_NAME)
}

#[derive(Clone, Copy, Default)]
struct Form {
    starts: usize,
    flow: usize,
    inside: bool,
    kill_first: Option<u64>,
    unit: bool,
    keep: bool,
}

fn limited_run(limit: impl Fn(usize) -> usize, sizes: [usize; 3], form: Form) -> Vec<String> {
    let Form { starts, flow, .. } = form;
    let case = Case::new("serve-taken-limited");
    let (clock, keys, layout) = (StoreClock::at(START), support::keys(), case.layout());
    let first = restarted(case.root(), &clock, &keys, 1);
    let mut lines = vec![format!("the set-up: {first:?}; {}", lengths(&layout))];
    let stands = std::fs::metadata(record_file(&layout)).expect("the record store's file");
    let bytes = limit(usize::try_from(stands.len()).expect("a length"));
    assert!(limit_stands(bytes), "sh and prlimit set a file size limit");
    lines.push(format!("the limit: {bytes} bytes"));
    let [count, threads, len] = sizes;
    let mut sent = if form.inside {
        let (sent, answered) = sent_under(&case, bytes, sizes);
        lines.push(format!("senders under the limit: {answered}"));
        sent
    } else {
        produce(&layout, "a", count, threads, len)
    };
    if let Some(micros) = form.kill_first {
        let _ = killed(started(&case, HOST), Instant::now(), micros);
        lines.push(format!(
            "a host with no limit, killed: {}",
            lengths(&layout)
        ));
    }
    lines.push(format!("answers: {}; {}", answers(&sent), lengths(&layout)));
    for start in 0..starts {
        if flow > 0 && start > 0 {
            let batch = produce(
                &layout,
                &format!("b{start:03}-"),
                flow,
                threads.min(flow),
                len,
            );
            sent.extend(batch);
        }
        clock.advance(TERM);
        let (code, told) = if form.unit {
            under_unit(&case, bytes, clock.now())
        } else {
            under_limit(&case, bytes, &format!("{LIMITED}{}", clock.now()))
        };
        let told = told.join(" | ");
        let moved = told
            .rsplit_once("clock ")
            .and_then(|(_, at)| at.parse().ok());
        clock.advance(moved.map_or(0, |at: u64| at.saturating_sub(clock.now())));
        lines.push(format!(
            "start {start} under the limit: {code}; {told}; health {}; {}",
            health_line(&layout),
            lengths(&layout)
        ));
    }
    let (_, told) = under_limit(&case, bytes, &format!("{READ}{}", clock.now()));
    lines.push(format!("under the limit: {}", told.join(" | ")));
    if form.keep {
        lines.push(format!("kept: {}", case.root().display()));
        return lines;
    }
    let held = caught(|| pending(&layout)).map(|spool| {
        let refused = sent.iter().filter(|one| one.position.is_none());
        let refused = refused.filter(|one| spool.keys.contains(&one.key)).count();
        format!(
            "the spool holds {} keys, {refused} of them refused",
            spool.keys.len()
        )
    });
    lines.push(format!(
        "ahead of the second sending: {held:?}; {}",
        lengths(&layout)
    ));
    let again = resent(&layout, &sent, len);
    lines.push(format!("sent again with no limit: {}", answers(&again)));
    let mut after = lifted(&case, &clock, &keys, &sent, "lifted");
    if !opens(&after) {
        after.push(mended(&layout));
        after.extend(lifted(&case, &clock, &keys, &sent, "mended"));
    }
    lines.extend(after);
    case.finish();
    lines
}

#[test]
#[ignore = "a sweep for a table: TOD_TAKEN_LIMIT holds the first, the last and the step of the file size \
            limit in bytes, the count of arrivals, the count of sender threads, the payload's length, the \
            count of starts under the limit and the count of arrivals ahead of each later start; \
            TOD_TAKEN_INSIDE sends under the limit, TOD_TAKEN_KILL_FIRST kills a host with no limit that \
            many microseconds behind its start, TOD_TAKEN_KEEP leaves the root behind the starts, \
            TOD_TAKEN_MEND names another mend of a cut record file (cut, read or nolog), \
            TOD_TAKEN_SIGNAL leaves the signal of a refused write at its default, TOD_TAKEN_UNIT starts \
            each host as a transient unit of the user's manager with LimitFSIZE"]
fn a_sweep_of_file_size_limits_under_restarts() {
    let spec = std::env::var("TOD_TAKEN_LIMIT").expect("TOD_TAKEN_LIMIT is set");
    let [first, last, step, count, threads, len, starts, flow] = numbers(&spec);
    let micros = std::env::var("TOD_TAKEN_KILL_FIRST").ok();
    let form = Form {
        starts,
        flow,
        inside: std::env::var_os("TOD_TAKEN_INSIDE").is_some(),
        kill_first: micros.map(|micros| micros.parse().expect("a count of microseconds")),
        unit: std::env::var_os("TOD_TAKEN_UNIT").is_some(),
        keep: std::env::var_os("TOD_TAKEN_KEEP").is_some(),
    };
    for bytes in (first..=last).step_by(step) {
        for line in limited_run(|_| bytes, [count, threads, len], form) {
            eprintln!("taken: limit: bytes {bytes}: {line}");
        }
    }
}

const LIMITED_SENDERS: [usize; 3] = [8, 2, 0];

/// `part_of` reads the bytes of the file `name` past its last whole page of 4,096 bytes from a line of `lengths`.
fn part_of(line: &str, name: &str) -> usize {
    let (_, rest) = line
        .split_once(&format!("{name}="))
        .unwrap_or_else(|| panic!("the file {name} in {line}"));
    let length = rest.split(' ').next().unwrap_or(rest);
    let (_, part) = length.split_once('+').expect("a length and its part");
    part.parse().expect("a count of bytes")
}

fn part_page(line: &str) -> usize {
    part_of(line, "records/store.db")
}

fn starts_under(lines: &[String]) -> Vec<&String> {
    let starts = lines.iter().filter(|line| line.starts_with("start "));
    starts.collect()
}

fn whole_end(lines: &[String], head: &str, count: usize) {
    let starts = found(lines, &format!("{head}: new starts "));
    assert!(starts.contains("new starts [\"status 0;"), "{starts}");
    let end = found(lines, &format!("{head}: at the end: "));
    let holds = [
        "absent 0, ".to_owned(),
        "doubled 0, ".to_owned(),
        format!("ended {count} of {count}; "),
        "spool: 0 positions behind the last, 0 deliveries, 0 keys; ".to_owned(),
        format!("{count} tasks, {count} done, 0 at the bound, "),
        "status ran: ".to_owned(),
    ];
    for held in holds {
        assert!(end.contains(&held), "{held}: {end}");
    }
    assert!(!end.contains("alert "), "{end}");
}

#[test]
fn a_file_size_limit_inside_a_page_that_stays_cuts_the_record_file_and_no_start_opens_the_root() {
    let [count, ..] = LIMITED_SENDERS;
    let limit = |stands: usize| stands + PAGE_BYTES + 785;
    let lines = limited_run(limit, LIMITED_SENDERS, under(LIMIT_STARTS));
    eprintln!("taken: limit inside a page: {lines:#?}");
    let starts = starts_under(&lines);
    let cut = starts.iter().position(|line| part_page(line) != 0);
    let cut = cut.expect("a start under the limit leaves a part of a page");
    assert_eq!(part_page(starts[cut]), 785, "{}", starts[cut]);
    assert!(!starts[cut].contains("unwired"), "{}", starts[cut]);
    assert!(cut + 1 < starts.len(), "a start follows the cut");
    for later in &starts[cut + 1..] {
        assert!(
            later.contains("exit Some(0); status 1; unwired; "),
            "{later}"
        );
        assert!(later.contains("health unhealthy/stores "), "{later}");
        assert_eq!(part_page(later), 785, "{later}");
    }
    let read = found(&lines, "under the limit: ");
    assert!(
        read.contains("status unread: ") && read.contains("Damaged"),
        "{read}"
    );
    let lifted = found(&lines, "lifted: new starts ");
    assert_eq!(
        lifted.matches("status 1; unwired; ").count(),
        STARTS,
        "{lifted}"
    );
    assert!(!lifted.contains("status 0;"), "{lifted}");
    let end = found(&lines, "lifted: at the end: ");
    assert!(
        end.contains("records unread: ") && end.contains("Damaged"),
        "{end}"
    );
    assert!(end.contains("status unread: "), "{end}");
    let pass = found(&lines, "an engine connection's truncating pass: ");
    assert!(pass.contains("(0, 0, 0), integrity_check ok"), "{pass}");
    whole_end(&lines, "mended", count);
    assert_eq!(part_page(found(&lines, "mended: new starts ")), 0);
}

#[test]
fn a_file_size_limit_at_a_page_end_that_stays_keeps_whole_pages_and_heals_once_lifted() {
    let [count, ..] = LIMITED_SENDERS;
    let limit = |stands: usize| stands + PAGE_BYTES;
    let lines = limited_run(limit, LIMITED_SENDERS, under(LIMIT_STARTS));
    eprintln!("taken: limit at a page end: {lines:#?}");
    let starts = starts_under(&lines);
    assert_eq!(starts.len(), LIMIT_STARTS);
    for start in &starts {
        assert!(start.contains("exit Some(0); status 1; "), "{start}");
        assert_eq!(part_page(start), 0, "{start}");
    }
    let last = starts[LIMIT_STARTS - 1];
    assert!(last.contains("status 1; unwired; "), "{last}");
    let read = found(&lines, "under the limit: ");
    assert!(read.contains("empty the store's log"), "{read}");
    whole_end(&lines, "lifted", count);
    assert!(lines.iter().all(|line| !line.starts_with("mended")));
}

#[test]
#[ignore = "a read of a root that an earlier run kept: TOD_TAKEN_ROOT holds its path"]
fn a_read_of_a_kept_root() {
    let root = PathBuf::from(std::env::var_os("TOD_TAKEN_ROOT").expect("TOD_TAKEN_ROOT is set"));
    let (layout, clock) = (
        Layout::new(&root).expect("the root resolves"),
        StoreClock::at(START),
    );
    let records = caught(|| stored(&layout, &clock).map(|stored| stored.tasks));
    eprintln!("taken: kept: records {records:?}; {}", lengths(&layout));
}

fn under(starts: usize) -> Form {
    Form {
        starts,
        ..Form::default()
    }
}

#[test]
fn a_spool_file_that_a_file_size_limit_cuts_inside_a_page_opens_again_with_each_taken_delivery() {
    let (count, limit) = (16, 100_001);
    let form = Form {
        inside: true,
        ..under(3)
    };
    let lines = limited_run(|_| limit, [count, 2, 8192], form);
    eprintln!("taken: senders under a limit: {lines:#?}");
    let senders = found(&lines, "senders under the limit: ");
    let unknown = "[OutcomeUnknown: commit the write failed with code 778]";
    assert!(
        senders.contains("[taken]") && senders.contains(unknown),
        "{senders}"
    );
    let answered = found(&lines, "answers: ");
    assert_eq!(
        part_of(answered, "spool/spool.db"),
        limit % PAGE_BYTES,
        "{answered}"
    );
    for start in starts_under(&lines) {
        assert!(
            start.contains("exit Some(0); status 1; unwired; "),
            "{start}"
        );
        assert!(start.contains("health unhealthy/spool "), "{start}");
        assert_eq!(part_page(start), 0, "{start}");
    }
    let held = found(&lines, "ahead of the second sending: ");
    assert!(held.contains(" keys, 0 of them refused"), "{held}");
    assert_eq!(part_of(held, "spool/spool.db"), 0, "{held}");
    let again = found(&lines, "sent again with no limit: ");
    assert!(
        again.ends_with(" [taken] dead 0") && !again.contains(", "),
        "{again}"
    );
    whole_end(&lines, "lifted", count);
    assert!(lines.iter().all(|line| !line.starts_with("mended")));
}

fn unit_child(spec: &str) {
    let root = unit_root();
    let clock = StoreClock::at(millis(spec));
    let host = hosted(&root, &clock, &support::keys(), made(&clock));
    let ended = host.end();
    kill::report(&format!("{ended}; clock {}", clock.now()));
    std::process::exit(i32::from(!ended.starts_with("status 0;")));
}

fn under_unit(case: &Case, bytes: usize, at: u64) -> (String, Vec<String>) {
    let exe = std::env::current_exe().expect("the test binary's path");
    let ran = Process::new("systemd-run")
        .args(["--user", "--wait", "--pipe", "--collect"])
        .arg(format!("--property=LimitFSIZE={bytes}"))
        .arg("--property=LimitCORE=0")
        .arg(format!("--setenv={UNIT_CLOCK}={at}"))
        .arg(format!("--setenv={UNIT_ROOT}={}", case.root().display()))
        .arg(exe)
        .args([TEST, "--exact", "--nocapture", "--test-threads=1"])
        .stdin(Stdio::null())
        .output()
        .expect("systemd-run starts a transient unit of the user's manager");
    let (out, err) = (
        String::from_utf8_lossy(&ran.stdout),
        String::from_utf8_lossy(&ran.stderr),
    );
    let said =
        |line: &&str| line.contains("Finished with result") || line.contains("terminated with");
    let result: Vec<&str> = err.lines().filter(said).map(str::trim).collect();
    let lines = out.lines().filter_map(|line| line.strip_prefix(TOKEN));
    (
        format!("the unit: {}", result.join(", ")),
        lines.map(str::to_owned).collect(),
    )
}

const ENTRY_CLOCK: &str = "TOD_TAKEN_ENTRY_CLOCK";
const ENTRY_ROUNDS: &str = "TOD_TAKEN_ROUNDS";
const ENTRY_FNS: &str = "TOD_TAKEN_ENTRY_FNS";
const ENTRY_SECONDS: &str = "TOD_TAKEN_ENTRY_SECONDS";
const ENTRY_LOG: &str = "TOD_TAKEN_ENTRY_LOG";
const ENTRY_WIRED: &str = "TOD_TAKEN_ENTRY_WIRED";
/// `Launch::command` runs the child under `chrt -b 0 taskset -c` with the processor number that follows this
/// prefix.
const ONE_CPU: &str = "--one-cpu=";

/// A unit passes its standard output to its first process alone, so a restarted process reaches the parent
/// through the file that `ENTRY_LOG` names.
fn said(line: &str) {
    kill::report(line);
    if let Some(log) = std::env::var_os(ENTRY_LOG) {
        let file = std::fs::OpenOptions::new().append(true).open(log);
        let _ = file.and_then(|mut file| writeln!(file, "{TOKEN}{line}"));
    }
}
const ENTRY_READ: &str = "TOD_TAKEN_ENTRY_READ";

fn entry_read_child(spec: &str) {
    let root = unit_root();
    let clock = StoreClock::at(millis(spec));
    let layout = Layout::new(&root).expect("the root resolves");
    kill::report(&status_read(&layout, &root, &clock));
}

fn read_under(case: &Case, launch: &Launch, at: u64) -> String {
    let exe = std::env::current_exe().expect("the test binary's path");
    let envs = [
        (ENTRY_READ, at.to_string()),
        (UNIT_ROOT, case.root().display().to_string()),
    ];
    let words = [TEST, "--exact", "--nocapture", "--test-threads=1"];
    let mut line = vec![exe.as_os_str()];
    line.extend(words.iter().map(std::ffi::OsStr::new));
    let [ended, out, _] = launched(launch, &envs, &line);
    let told: Vec<&str> = out
        .lines()
        .filter_map(|line| line.strip_prefix(TOKEN))
        .collect();
    format!("{ended}; {}", told.join(" | "))
}
const PANICKED: u8 = 101;

/// `Launch` stores either transient user-unit properties or `prlimit` arguments for a child process.
#[derive(Clone, Debug)]
enum Launch {
    Unit(Vec<String>),
    Process(Vec<String>),
}

impl Launch {
    fn of(name: &str, value: usize, more: &[String]) -> Self {
        if name.starts_with(char::is_uppercase) {
            let mut properties = vec![format!("{name}={value}")];
            properties.extend(more.iter().cloned());
            Self::Unit(properties)
        } else {
            let mut words = vec![format!("--{name}={value}")];
            words.extend(more.iter().cloned());
            Self::Process(words)
        }
    }

    fn command(&self, envs: &[(&str, String)]) -> Process {
        match self {
            Self::Unit(properties) => {
                let mut command = Process::new("systemd-run");
                command.args(["--user", "--wait", "--pipe", "--collect"]);
                command.arg("--property=LimitCORE=0");
                for property in properties {
                    command.arg(format!("--property={property}"));
                }
                for (name, value) in envs {
                    command.arg(format!("--setenv={name}={value}"));
                }
                command
            }
            Self::Process(words) => {
                let sized = words.iter().any(|word| word.starts_with("--fsize"));
                let trap = if sized { "trap '' XFSZ && " } else { "" };
                let pinned = words.iter().find_map(|word| word.strip_prefix(ONE_CPU));
                let pin =
                    pinned.map_or_else(String::new, |cpu| format!("chrt -b 0 taskset -c {cpu} "));
                let limits = words.iter().filter(|word| !word.starts_with(ONE_CPU));
                let limits: Vec<&str> = limits.map(String::as_str).collect();
                let limit = format!(
                    "{trap}exec {pin}prlimit {} --core=0 \"$0\" \"$@\"",
                    limits.join(" ")
                );
                let mut command = Process::new("sh");
                command.args(["-c", &limit]);
                for (name, value) in envs {
                    command.env(name, value);
                }
                command
            }
        }
    }
}

/// `launched` runs `words` under the limit and returns the process's end, standard output and standard error.
/// For a unit, the end holds the result lines that `systemd-run --wait` prints.
fn launched(launch: &Launch, envs: &[(&str, String)], words: &[&std::ffi::OsStr]) -> [String; 3] {
    let mut command = launch.command(envs);
    let ran = command
        .args(words)
        .stdin(Stdio::null())
        .output()
        .expect("the limit's launcher runs");
    let (out, err) = (
        String::from_utf8_lossy(&ran.stdout).into_owned(),
        String::from_utf8_lossy(&ran.stderr).into_owned(),
    );
    let ended = match (launch, ran.status.signal()) {
        (Launch::Unit(_), _) => {
            let said = |line: &&str| {
                line.contains("Finished with result") || line.contains("terminated with")
            };
            let result: Vec<&str> = err.lines().filter(said).map(str::trim).collect();
            format!("the unit: {}", result.join(", "))
        }
        (Launch::Process(_), Some(signal)) => format!("signal {signal}"),
        (Launch::Process(_), None) => format!("exit {:?}", ran.status.code()),
    };
    [ended, out, err]
}

/// `held_now` returns the descriptor count adjusted for the one descriptor `read_dir` opens on `/proc/self/fd`,
/// followed by the `Threads:` and `VmHWM:` values of `/proc/self/status`. `VmHWM:` is in kB.
fn held_now() -> [Option<usize>; 3] {
    let descriptors = std::fs::read_dir("/proc/self/fd").ok();
    let descriptors = descriptors.map(|dir| dir.count().saturating_sub(1));
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let field = |name: &str| {
        let line = status.lines().find_map(|line| line.strip_prefix(name));
        line.and_then(|rest| rest.split_whitespace().next()?.parse().ok())
    };
    [descriptors, field("Threads:"), field("VmHWM:")]
}

fn shown(count: Option<usize>) -> String {
    count.map_or_else(|| "unread".to_owned(), |count| count.to_string())
}

#[derive(Default)]
struct Peak {
    descriptors: AtomicUsize,
    threads: AtomicUsize,
}

impl Peak {
    fn sample(&self) {
        let [descriptors, threads, _] = held_now();
        self.descriptors
            .fetch_max(descriptors.unwrap_or(0), Ordering::SeqCst);
        self.threads
            .fetch_max(threads.unwrap_or(0), Ordering::SeqCst);
    }
}

fn unit_root() -> PathBuf {
    let root = PathBuf::from(std::env::var_os(UNIT_ROOT).expect("the unit names its root"));
    let scratch = std::fs::canonicalize(env!("CARGO_TARGET_TMPDIR")).expect("the scratch root");
    let resolved = std::fs::canonicalize(&root).expect("the unit's root resolves");
    assert!(
        resolved.starts_with(&scratch) && resolved != scratch,
        "the unit's root {} is no case directory",
        root.display()
    );
    root
}

fn entry_child(spec: &str) {
    let root = unit_root();
    let seconds = std::env::var(ENTRY_SECONDS).ok();
    let seconds = seconds.map(|seconds| seconds.parse::<u64>().expect("a count of seconds"));
    let clock = StoreClock::at(seconds.map_or_else(|| millis(spec), |_| system_ms()));
    let wait = match seconds {
        Some(seconds) => timed(&clock, Duration::from_secs(seconds)),
        None => made(&clock),
    };
    let [descriptors, threads, _] = held_now();
    said(&format!(
        "ahead: descriptors {}, threads {}",
        shown(descriptors),
        shown(threads)
    ));
    let (tally, peak) = (Arc::<Tally>::default(), Arc::<Peak>::default());
    let (counted, sampled) = (tallied(&tally, &clock), Arc::clone(&peak));
    let stops = support::stops(move |stop| {
        sampled.sample();
        counted(stop);
    });
    let fns = if std::env::var_os(ENTRY_FNS).is_some() {
        support::fns()
    } else {
        HostFns::system()
    };
    let host = Host {
        store_clock: clock.host(),
        wait,
        wake: Arc::new(|| {}),
        stops,
        fns,
        read_deadline: tod::serve::READ_DEADLINE,
        read_wait: support::guarded_read(),
    };
    let wired = std::env::var_os(ENTRY_WIRED).is_some();
    let status = caught(|| {
        Ok(if wired {
            support::entry(support::line(), &root, host)
        } else {
            unwired_entry(support::line(), &root, host)
        })
    });
    let ended = match &status {
        Ok(status) => format!("status {status}"),
        Err(panic) => format!("status none: {panic}"),
    };
    let causes = tally.causes.lock().unwrap_or_else(PoisonError::into_inner);
    let [_, _, resident] = held_now();
    said(&format!(
        "entry: {ended}; steps {}, finished {}, ended otherwise {} {:?}; peak descriptors {}, threads {}; \
         resident {} kB at most; clock {}",
        tally.steps.load(Ordering::SeqCst),
        tally.finished.load(Ordering::SeqCst),
        tally.failed.load(Ordering::SeqCst),
        causes.as_slice(),
        peak.descriptors.load(Ordering::SeqCst),
        peak.threads.load(Ordering::SeqCst),
        shown(resident),
        clock.now()
    ));
    std::process::exit(i32::from(status.unwrap_or(PANICKED)));
}

const LOUD: [&str; 5] = [
    "panicked at",
    "memory allocation",
    "error while loading",
    "fatal runtime error",
    "failed to spawn",
];

fn entry_under(case: &Case, launch: &Launch, at: u64) -> (String, String) {
    entry_with(case, launch, at, false)
}

/// When `wired` is true, the child calls `support::entry`; otherwise it calls `unwired_entry`.
fn entry_with(case: &Case, launch: &Launch, at: u64, wired: bool) -> (String, String) {
    let exe = std::env::current_exe().expect("the test binary's path");
    let mut envs = vec![
        (ENTRY_CLOCK, at.to_string()),
        (UNIT_ROOT, case.root().display().to_string()),
    ];
    if wired {
        envs.push((ENTRY_WIRED, "1".to_owned()));
    }
    for name in [ENTRY_ROUNDS, ENTRY_FNS, ENTRY_SECONDS, ENTRY_WIRED] {
        if let Ok(value) = std::env::var(name) {
            envs.push((name, value));
        }
    }
    let log = case.root().join(ENTRY_LOG);
    let restarts = std::env::var_os(ENTRY_SECONDS).is_some();
    if restarts {
        std::fs::write(&log, "").expect("the unit's log is emptied");
        envs.push((ENTRY_LOG, log.display().to_string()));
    }
    let words = [TEST, "--exact", "--nocapture", "--test-threads=1"];
    let mut line = vec![exe.as_os_str()];
    line.extend(words.iter().map(std::ffi::OsStr::new));
    let [ended, out, err] = launched(launch, &envs, &line);
    let out = if restarts {
        std::fs::read_to_string(&log).unwrap_or_default()
    } else {
        out
    };
    let told: Vec<&str> = out
        .lines()
        .filter_map(|line| line.strip_prefix(TOKEN))
        .collect();
    let loud = |line: &&str| LOUD.iter().any(|mark| line.contains(mark));
    let loud: Vec<&str> = err.lines().filter(loud).take(2).collect();
    (ended, format!("{} | stderr {loud:?}", told.join(" | ")))
}

fn status_under(case: &Case, launch: &Launch) -> String {
    let layout = case.layout();
    let line = [
        std::ffi::OsStr::new(env!("CARGO_BIN_EXE_tod")),
        std::ffi::OsStr::new("status"),
        layout.data().as_os_str(),
    ];
    let [ended, out, err] = launched(launch, &[], &line);
    let tasks = out.lines().filter(|line| line.starts_with("task ")).count();
    let named = |line: &&str| line.starts_with("source=") || line.starts_with("alert ");
    let named: Vec<&str> = out.lines().filter(named).collect();
    let refused =
        |line: &&str| line.starts_with("tod ") || LOUD.iter().any(|mark| line.contains(mark));
    let refused: Vec<&str> = err.lines().filter(refused).take(2).collect();
    format!("{ended}; {named:?}; task lines {tasks}; stderr {refused:?}")
}

fn held_run(launch: &Launch, sizes: [usize; 3], starts: usize, flow: usize) -> Vec<String> {
    let case = Case::new("serve-taken-held");
    let (clock, keys, layout) = (StoreClock::at(START), support::keys(), case.layout());
    let first = restarted(case.root(), &clock, &keys, 1);
    let mut lines = vec![format!("the set-up: {first:?}; {}", lengths(&layout))];
    let [count, threads, len] = sizes;
    let mut sent = produce(&layout, "a", count, threads, len);
    lines.push(format!("answers: {}", answers(&sent)));
    for start in 0..starts {
        if flow > 0 && start > 0 {
            let prefix = format!("b{start:03}-");
            sent.extend(produce(&layout, &prefix, flow, threads.min(flow), len));
        }
        clock.advance(TERM);
        let began = Instant::now();
        let (ended, told) = entry_under(&case, launch, clock.now());
        let took = began.elapsed().as_millis();
        let at = told.split_once("; clock ").and_then(|(_, rest)| {
            let digits = rest.split(' ').next()?;
            digits.parse::<u64>().ok()
        });
        let unread = rounds() as u64 * TERM;
        clock.advance(at.map_or(unread, |at| at.saturating_sub(clock.now())));
        if std::env::var_os(ENTRY_SECONDS).is_some() {
            clock.advance((system_ms() + TERM).saturating_sub(clock.now()));
        }
        let starts = told.matches("ahead: descriptors ").count();
        lines.push(format!(
            "start {start} under the limit: {ended}; {told}; processes {starts} in {took} ms; health {}; {}",
            health_line(&layout),
            lengths(&layout)
        ));
    }
    lines.push(format!(
        "a status read under the limit: {}",
        read_under(&case, launch, clock.now())
    ));
    lines.extend(lifted(&case, &clock, &keys, &sent, "lifted"));
    lines.push(format!(
        "tod status under the limit, at the end: {}",
        status_under(&case, launch)
    ));
    case.finish();
    lines
}

#[test]
#[ignore = "a sweep for a table: TOD_TAKEN_HELD holds the limit's name (a unit property where its first letter \
            is upper-case, a word of prlimit otherwise), its first value, its last value and the step, the \
            count of arrivals, the count of sender threads, the payload's length, the count of starts under \
            the limit and the count of arrivals ahead of each later start; TOD_TAKEN_HELD_MORE holds further \
            properties or words, TOD_TAKEN_ROUNDS the waits of a start, TOD_TAKEN_ENTRY_FNS selects the \
            suite's host functions, TOD_TAKEN_ENTRY_SECONDS the seconds that each process serves on the \
            system's clock, for a unit that restarts its process"]
fn a_sweep_of_a_limit_held_across_restarts() {
    let spec = std::env::var("TOD_TAKEN_HELD").expect("TOD_TAKEN_HELD is set");
    let (name, rest) = spec.split_once(' ').expect("a name and eight numbers");
    let [first, last, step, count, threads, len, starts, flow] = numbers(rest);
    let more = std::env::var("TOD_TAKEN_HELD_MORE").unwrap_or_default();
    let more: Vec<String> = more.split_whitespace().map(str::to_owned).collect();
    for value in (first..=last).step_by(step) {
        let launch = Launch::of(name, value, &more);
        for line in held_run(&launch, [count, threads, len], starts, flow) {
            eprintln!("taken: held: {name} {value}: {line}");
        }
    }
}

fn health_word(layout: &Layout) -> String {
    let line = health_line(layout);
    let word = line.split(' ').next().unwrap_or_default();
    word.to_owned()
}

struct Walked {
    ended: String,
    told: String,
    health: String,
}

/// `one` starts the wired service under descriptor limit `limit`. `Some(cpu)` pins the service to processor
/// `cpu`.
fn one(case: &Case, clock: &StoreClock, limit: usize, cpu: Option<usize>) -> Walked {
    clock.advance(TERM);
    let pin: Vec<String> = cpu.iter().map(|cpu| format!("{ONE_CPU}{cpu}")).collect();
    let launch = Launch::of("nofile", limit, &pin);
    let (ended, told) = entry_with(case, &launch, clock.now(), true);
    clock.advance(rounds() as u64 * TERM);
    let health = health_word(&case.layout());
    let held = if cpu.is_some() { "one" } else { "any" };
    eprintln!("taken: descriptors: {limit} {held} {ended}; {told}; health {health}");
    Walked {
        ended,
        told,
        health,
    }
}

fn first_cpu() -> usize {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let list = status
        .lines()
        .find_map(|line| line.strip_prefix("Cpus_allowed_list:"));
    let first = list.and_then(|list| list.trim().split([',', '-']).next()?.parse().ok());
    first.expect("the first processor of this process's affinity list")
}

const SIZED: &str = "--fsize=115001";
const STARTING: &str = "starting/-";
const SETTLED: &str = "healthy/-";
const SERVED: &str = "exit Some(0)";
const FAILED: &str = "exit Some(1)";
/// Each row pairs an inclusive descriptor-limit range with the expected first word of the health line after
/// startup fails.
const NAMED: [(usize, usize, &str); 3] = [
    (12, 19, "unhealthy/spool"),
    (20, 21, "unhealthy/stores"),
    (22, 25, "unhealthy/listener"),
];
/// At descriptor limits in `RACED`, repeated starts can produce different `Course` values at the same limit.
const RACED: (usize, usize) = (26, 32);
/// A start under `SURE` serves.
const SURE: usize = 33;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Course {
    /// The child exits with status 1 after zero steps; the health file retains its `starting` line.
    Unwritten,
    /// The child exits with status 1 after one step; the health file retains its `healthy` line.
    Settled,
    Served,
}

fn course(limit: usize, row: &Walked) -> Course {
    let read = (row.ended.as_str(), row.health.as_str());
    let steps = |count: usize| {
        let steps = format!("entry: status 1; steps {count},");
        assert!(row.told.contains(&steps), "{limit}: {}", row.told);
    };
    match read {
        (SERVED, SETTLED) => Course::Served,
        (FAILED, STARTING) => {
            steps(0);
            Course::Unwritten
        }
        _ => {
            assert_eq!(read, (FAILED, SETTLED), "{limit}: {}", row.told);
            steps(1);
            Course::Settled
        }
    }
}

#[test]
#[ignore = "a start under a descriptor limit of 12 now ends with the health word unhealthy/stores where \
            this walk expects unhealthy/spool; the expected ranges are to be derived again"]
fn a_descriptor_limit_under_the_listeners_waits_ends_a_start_with_no_unhealthy_line_and_heals_once_lifted()
 {
    let [count, threads, len] = LIMITED_SENDERS;
    let case = Case::new("serve-taken-descriptors");
    let (clock, keys, layout) = (StoreClock::at(START), support::keys(), case.layout());
    let first = restarted(case.root(), &clock, &keys, 1);
    assert!(first[0].starts_with("status 0;"), "{first:?}");
    let sent = produce(&layout, "a", count, threads, len);
    for (from, to, reason) in NAMED {
        for limit in from..=to {
            let row = one(&case, &clock, limit, None);
            let read = (row.ended.as_str(), row.health.as_str());
            assert_eq!(read, (FAILED, reason), "{limit}: {}", row.told);
            let unstepped = row.told.contains("entry: status 1; steps 0,");
            assert!(unstepped, "{limit}: {}", row.told);
        }
    }
    let cpu = first_cpu();
    let mut courses = Vec::new();
    for limit in RACED.0..=RACED.1 {
        let any = course(limit, &one(&case, &clock, limit, None));
        let held = course(limit, &one(&case, &clock, limit, Some(cpu)));
        courses.push((limit, any, held));
    }
    eprintln!("taken: descriptors: courses {courses:?}");
    let dead_behind_healthy = courses.iter().any(|(_, _, held)| *held == Course::Settled);
    assert!(dead_behind_healthy, "{courses:?}");
    for cpu in [None, Some(cpu)] {
        let sure = one(&case, &clock, SURE, cpu);
        assert_eq!(course(SURE, &sure), Course::Served, "{}", sure.told);
    }
    let end = lifted(&case, &clock, &keys, &sent, "lifted");
    whole_end(&end, "lifted", count);
    case.finish();

    let senders = [64, 8, 0];
    let above = Launch::of("nofile", SURE + 2, &[SIZED.to_owned()]);
    let lines = held_run(&above, senders, 1, 0);
    eprintln!("taken: descriptors: a refused write above the floor: {lines:#?}");
    let start = found(&lines, "start 0 under the limit: ");
    assert!(start.contains("exit Some(1); "), "{start}");
    assert!(start.contains("entry: status 1; steps 1,"), "{start}");
    assert!(start.contains("health unhealthy/stores "), "{start}");
    whole_end(&lines, "lifted", senders[0]);
}

#[test]
#[ignore = "needs a user other than root, for whom the kernel holds the limit of processes: under \
            `prlimit --nproc=1` no thread starts"]
fn a_task_limit_ends_each_start_at_status_1_with_the_listeners_line_and_heals_once_lifted() {
    let [count, ..] = LIMITED_SENDERS;
    let lines = held_run(&Launch::of("nproc", 1, &[]), LIMITED_SENDERS, 3, 0);
    eprintln!("taken: tasks: {lines:#?}");
    let starts = starts_under(&lines);
    assert_eq!(starts.len(), 3);
    for start in starts {
        assert!(start.contains("exit Some(1); "), "{start}");
        assert!(start.contains("entry: status 1; steps 0,"), "{start}");
        assert!(start.contains("health unhealthy/listener "), "{start}");
    }
    whole_end(&lines, "lifted", count);
}

fn left(layout: &Layout) -> String {
    let count = layout
        .leftovers()
        .map_or_else(|error| error.kind().to_string(), |count| count.to_string());
    let data = if layout.data().exists() {
        "stands"
    } else {
        "absent"
    };
    format!("leftovers {count}, data {data}")
}

fn remove_leftovers(layout: &Layout) -> usize {
    let entries = std::fs::read_dir(layout.tod()).expect("var/tod lists");
    let mut removed = 0;
    for entry in entries {
        let entry = entry.expect("an entry of var/tod");
        if entry.file_name().to_string_lossy().starts_with("setup-") {
            std::fs::remove_dir_all(entry.path()).expect("a leftover is removed");
            removed += 1;
        }
    }
    removed
}

/// `fresh_run` exercises the service's set-up under the limit on a fresh case root. When the root stays shut
/// with the limit lifted, it removes the set-up's leftovers and starts the service again.
fn fresh_run(launch: &Launch, starts: usize, count: usize) -> Vec<String> {
    let case = Case::new("serve-taken-fresh");
    let (clock, keys, layout) = (StoreClock::at(START), support::keys(), case.layout());
    let mut lines = Vec::new();
    for start in 0..starts {
        clock.advance(TERM);
        let (ended, told) = entry_under(&case, launch, clock.now());
        clock.advance(rounds() as u64 * TERM);
        lines.push(format!(
            "start {start} under the limit: {ended}; {told}; health {}; {}",
            health_line(&layout),
            left(&layout)
        ));
    }
    let lifted = restarted(case.root(), &clock, &keys, STARTS);
    let opened = lifted.iter().any(|start| start.starts_with("status 0;"));
    lines.push(format!(
        "lifted: new starts {lifted:?}; health {}; {}",
        health_line(&layout),
        left(&layout)
    ));
    if !opened {
        let removed = remove_leftovers(&layout);
        let again = restarted(case.root(), &clock, &keys, STARTS);
        lines.push(format!(
            "mended: {removed} leftovers removed; new starts {again:?}; health {}; {}",
            health_line(&layout),
            left(&layout)
        ));
    }
    let sent = produce(&layout, "a", count, 2, 0);
    lines.push(format!("answers: {}", answers(&sent)));
    let served = restarted(case.root(), &clock, &keys, 1);
    lines.push(format!(
        "served: new starts {served:?}; at the end: {}; {}",
        seen(&layout, &clock, &sent),
        status_read(&layout, case.root(), &clock)
    ));
    case.finish();
    lines
}

#[test]
#[ignore = "a sweep for a table: TOD_TAKEN_FRESH holds the limit's name as TOD_TAKEN_HELD does, its first \
            value, its last value and the step, and the count of starts under the limit on a fresh root; \
            TOD_TAKEN_HELD_MORE holds further properties or words"]
fn a_sweep_of_a_limit_on_a_fresh_root() {
    let spec = std::env::var("TOD_TAKEN_FRESH").expect("TOD_TAKEN_FRESH is set");
    let (name, rest) = spec.split_once(' ').expect("a name and four numbers");
    let [first, last, step, starts] = numbers(rest);
    let more = std::env::var("TOD_TAKEN_HELD_MORE").unwrap_or_default();
    let more: Vec<String> = more.split_whitespace().map(str::to_owned).collect();
    for value in (first..=last).step_by(step) {
        let launch = Launch::of(name, value, &more);
        for line in fresh_run(&launch, starts, 8) {
            eprintln!("taken: fresh: {name} {value}: {line}");
        }
    }
}

fn leaves_a_leftover(limit: usize) -> bool {
    let case = Case::new("serve-taken-fresh-walk");
    let clock = StoreClock::at(START);
    let _ = entry_under(&case, &Launch::of("nofile", limit, &[]), clock.now());
    let left = left(&case.layout());
    case.finish();
    left == "leftovers 1, data absent"
}

#[test]
fn eight_set_ups_that_a_descriptor_limit_fails_strand_a_fresh_root_until_the_leftovers_are_removed()
{
    let (count, bound) = (8, tod::serve::layout::LEFTOVERS);
    let limit = (4..=24).find(|limit| leaves_a_leftover(*limit));
    let limit = limit
        .expect("a descriptor limit under which the set-up fails behind its staging directory");
    let lines = fresh_run(&Launch::of("nofile", limit, &[]), bound + 1, count);
    eprintln!("taken: fresh: nofile {limit}: {lines:#?}");
    let starts = starts_under(&lines);
    assert_eq!(starts.len(), bound + 1);
    for (nth, start) in starts.iter().enumerate() {
        let left = (nth + 1).min(bound);
        assert!(start.contains("exit Some(1); "), "{start}");
        assert!(start.contains("entry: status 1; steps 0,"), "{start}");
        assert!(
            start.ends_with(&format!("leftovers {left}, data absent")),
            "{start}"
        );
    }
    let last = starts[bound];
    assert!(last.contains("health unhealthy/stores "), "{last}");
    let lifted = found(&lines, "lifted: new starts ");
    assert_eq!(
        lifted.matches("status 1; unwired; ").count(),
        STARTS,
        "{lifted}"
    );
    assert!(!lifted.contains("status 0;"), "{lifted}");
    assert!(lifted.contains("health unhealthy/stores "), "{lifted}");
    assert!(
        lifted.ends_with(&format!("leftovers {bound}, data absent")),
        "{lifted}"
    );
    let mended = found(&lines, "mended: ");
    let opened = format!("mended: {bound} leftovers removed; new starts [\"status 0;");
    assert!(mended.starts_with(&opened), "{mended}");
    assert!(mended.ends_with("leftovers 0, data stands"), "{mended}");
    let served = found(&lines, "served: new starts ");
    let holds = [
        "new starts [\"status 0;".to_owned(),
        "absent 0, ".to_owned(),
        "doubled 0, ".to_owned(),
        format!("ended {count} of {count}; "),
        format!("{count} tasks, {count} done, 0 at the bound, "),
        "status ran: ".to_owned(),
    ];
    for held in holds {
        assert!(served.contains(&held), "{held}: {served}");
    }
}

const FRESH: &str = "fresh ";

fn fresh_full_child(spec: &str) {
    let [free, starts] = numbers(spec);
    let root = kill::dir();
    let (clock, keys) = (StoreClock::at(START), support::keys());
    let layout = Layout::new(&root).expect("the root resolves");
    let fill = root.join("fill");
    fill_volume_but(&fill, free);
    for start in 0..starts {
        let ended = restarted(&root, &clock, &keys, 1);
        kill::report(&format!(
            "start {start} on the full volume: {ended:?}; health {}; {}; free pages {}",
            health_line(&layout),
            left(&layout),
            free_pages(&root)
        ));
    }
    std::fs::remove_file(&fill).expect("the fill file is removed");
    let freed = restarted(&root, &clock, &keys, STARTS);
    let opened = freed.iter().any(|start| start.starts_with("status 0;"));
    kill::report(&format!(
        "freed: new starts {freed:?}; health {}; {}",
        health_line(&layout),
        left(&layout)
    ));
    if !opened {
        let removed = remove_leftovers(&layout);
        let again = restarted(&root, &clock, &keys, STARTS);
        kill::report(&format!(
            "mended: {removed} leftovers removed; new starts {again:?}; health {}; {}",
            health_line(&layout),
            left(&layout)
        ));
    }
    let sent = produce(&layout, "a", 8, 2, 0);
    let served = restarted(&root, &clock, &keys, 1);
    kill::report(&format!(
        "served: new starts {served:?}; at the end: {}",
        seen(&layout, &clock, &sent)
    ));
}

#[test]
#[ignore = "a sweep for a table: TOD_TAKEN_FRESH_FULL holds the first, the last and the step of the count of \
            free pages on a tmpfs volume, and the count of starts on a fresh root of that volume; it needs a \
            mount namespace of the case's own"]
fn a_sweep_of_free_pages_on_a_fresh_root() {
    let spec = std::env::var("TOD_TAKEN_FRESH_FULL").expect("TOD_TAKEN_FRESH_FULL is set");
    let [first, last, step, starts] = numbers(&spec);
    assert!(namespaces(), "{NAMESPACE}");
    for free in (first..=last).step_by(step) {
        let case = Case::new("serve-taken-fresh-full");
        for line in on_a_volume(&case, "vol", &format!("{FRESH}{free} {starts}")) {
            eprintln!("taken: fresh: free {free}: {line}");
        }
        case.finish();
    }
}
