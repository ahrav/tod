#![cfg(all(
    target_os = "linux",
    feature = "intake-spool",
    feature = "host-os",
    feature = "destination-file",
    feature = "listener-https"
))]

#[path = "service/support.rs"]
mod support;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use tod::serve::Host;
use tod::serve::layout::{Layout, SPOOL};
use tod::serve::run::{LIMITS, Wait, Woke};
use tod::serve::wire::{self, Fixed};
use tod::stores;
use tod_core::ports::blob_store::BlobStore;
use tod_core::records::{EventStatus, TaskState, Timestamp, WorkerId};
use tod_core::verbs::{LEASE_TERM_MS, RESTART_BOUND};
use tod_host_os::{OsClock, OsEntropy};
use tod_intake_spool::IntakeSpool;
use tod_kernel::{Kernel, KernelError, Worker};

use support::{Case, Child, OUT, Ran, Stopped};

const TOD: &str = env!("CARGO_BIN_EXE_tod");

const CHILD: &str = "child";

const CHILD_DEADLINE: Duration = Duration::from_secs(900);

const REST: Duration = Duration::from_secs(120);

const CARRIED: &str = "TOD_WALK_ROOT";

const STEP: &str = "TOD_WALK_STEP";

const STEM: &str = "TOD_WALK_STEM";

const EVENTS: &str = "TOD_WALK_EVENTS";

const OTHER: &str = "TOD_WALK_OTHER";

const OLDER: &str = "TOD_WALK_OLDER_TOD";

const FILLED: &str = "TOD_WALK_FILLED";

const OLDER_TOD: &str = "older-tod";

fn note(text: &str) {
    println!("# {text}");
}

fn said(tod: &str, name: &str, word: &str, data: &Path, id: Option<&str>) -> (i32, String) {
    let output = Command::new(tod).arg(word).arg(data).args(id).output();
    let output = output.expect("the built binary runs");
    let code = output.status.code().expect("an exit status");
    let shown = data.to_str().expect("a UTF-8 case path");
    let out = String::from_utf8_lossy(&output.stdout).into_owned();
    let err = String::from_utf8_lossy(&output.stderr).replace(shown, "<data>");
    println!("$ {name} {word} <data> {}", id.unwrap_or(""));
    println!("status={code}");
    for line in out.lines() {
        println!("stdout: {line}");
    }
    for line in err.lines() {
        println!("stderr: {line}");
    }
    (code, out)
}

fn word(word: &str, data: &Path) -> (i32, String) {
    said(TOD, "tod", word, data, None)
}

type Bytes = BTreeMap<String, Vec<u8>>;

fn bytes(dir: &Path) -> Bytes {
    let mut found = Vec::new();
    support::files_under(dir, &mut found);
    let read = |path: &std::path::PathBuf| {
        let name = path.strip_prefix(dir).expect("a path under the directory");
        let held = fs::read(path).expect("the file reads");
        (name.display().to_string(), held)
    };
    found.iter().map(read).collect()
}

fn changed(dir: &Path, before: &mut Bytes) {
    let after = bytes(dir);
    let moved = after
        .iter()
        .filter(|(name, held)| before.get(*name) != Some(held));
    let names: Vec<&str> = moved.map(|(name, _)| name.as_str()).collect();
    match names.is_empty() {
        true => println!("changed: no file"),
        false => println!("changed: {}", names.join(" ")),
    }
    *before = after;
}

fn cp(from: &Path, to: &Path) {
    let status = Command::new("cp").arg("-a").arg(from).arg(to).status();
    assert!(status.expect("cp runs").success(), "cp -a");
}

#[test]
fn child() {
    let Some((_, words)) = support::role() else {
        return;
    };
    let root = std::env::current_dir().expect("the child's working directory");
    let mut ended: Option<Arc<AtomicBool>> = None;
    let wait: Wait = Box::new(move |_| {
        let ended = ended.get_or_insert_with(|| {
            let flag = Arc::new(AtomicBool::new(false));
            let raised = Arc::clone(&flag);
            std::thread::spawn(move || {
                let mut rest = Vec::new();
                let _ = std::io::stdin().read_to_end(&mut rest);
                raised.store(true, Ordering::SeqCst);
            });
            flag
        });
        std::thread::sleep(Duration::from_millis(50));
        if ended.load(Ordering::SeqCst) {
            Woke::Done
        } else {
            Woke::Again
        }
    });
    let tls = support::read_tls();
    let host = Host {
        store_clock: tod::load::host_clock(),
        wait,
        stops: support::no_stops(),
    };
    let status = tod::serve::entry(words, &root, host, tls);
    std::process::exit(i32::from(status));
}

struct Live(Child);

impl Live {
    fn start(root: &Path) -> Result<Self, Stopped> {
        let mut command = support::rerun(CHILD, "up", root, &support::LINE);
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = Child::within(command, "up", CHILD_DEADLINE);
        child.feed(support::keys().text().as_bytes());
        loop {
            let line = child.read_line(OUT, "")?;
            if support::started(&line).is_some() {
                return Ok(Self(child));
            }
        }
    }

    fn id(&self) -> u32 {
        self.0.id()
    }

    fn stop(mut self) -> Ran {
        self.0.close_input();
        self.0.ended()
    }
}

fn up(root: &Path) -> Live {
    Live::start(root).unwrap_or_else(|stopped| panic!("{}", stopped.why))
}

fn ids(stem: &str, count: usize) -> Vec<String> {
    (1..=count).map(|nth| format!("{stem}-{nth}")).collect()
}

fn append(layout: &Layout, ids: &[String]) {
    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    support::append(layout, &ids);
}

fn files(data: &Path) {
    let mut found = Vec::new();
    support::files_under(data, &mut found);
    let mut listed: Vec<(String, u64)> = found
        .iter()
        .map(|path| {
            let name = path.strip_prefix(data).expect("a path under the root");
            let len = fs::metadata(path).expect("the file reads").len();
            (name.display().to_string(), len)
        })
        .collect();
    listed.sort();
    for (name, len) in listed {
        println!("file: {len:>9} {name}");
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Held {
    last: u64,
    acked: u64,
    events: usize,
    pending: usize,
    tasks: usize,
}

fn held(data: &Path) -> Held {
    let source = support::source();
    let spool = IntakeSpool::open(&data.join(SPOOL)).expect("the spool opens");
    let last = spool.last(&source).expect("the spool's last position");
    let acked = spool.acked(&source);
    let acked = acked.expect("the spool's acknowledged position");
    drop(spool);
    let opened = stores::open_on(data, tod::load::host_clock()).expect("the stores open");
    let events = support::events(&opened.records);
    let pending = events
        .iter()
        .filter(|event| event.status == EventStatus::Pending);
    Held {
        last: last.get(),
        acked: acked.get(),
        events: events.len(),
        pending: pending.count(),
        tasks: support::tasks(&opened.records).len(),
    }
}

/// `settled` returns the first reading that four readings in a row, 250 ms apart, agree on.
fn settled(data: &Path) -> Held {
    let end = Instant::now() + REST;
    let (mut seen, mut same) = (held(data), 0);
    while same < 3 {
        assert!(Instant::now() < end, "the root settles within {REST:?}");
        std::thread::sleep(Duration::from_millis(250));
        let next = held(data);
        same = if next == seen { same + 1 } else { 0 };
        seen = next;
    }
    println!(
        "held: last-acked={} events={} pending={} tasks={}",
        seen.last - seen.acked,
        seen.events,
        seen.pending,
        seen.tasks
    );
    seen
}

fn ended(state: TaskState) -> bool {
    matches!(state, TaskState::Done | TaskState::Cancelled)
}

fn rests(data: &Path) -> bool {
    let end = Instant::now() + REST;
    let mut seen = None;
    loop {
        let now = held(data);
        let opened = stores::open_on(data, tod::load::host_clock()).expect("the stores open");
        let tasks = support::tasks(&opened.records);
        drop(opened);
        let done = tasks.iter().all(|task| ended(task.state));
        let quiet = now.last == now.acked && now.pending == 0 && done;
        if quiet && seen == Some(now.events) {
            return true;
        }
        seen = quiet.then_some(now.events);
        if Instant::now() > end {
            println!("rest: none within {REST:?}: {now:?}");
            return false;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

#[derive(Default)]
struct Ledger {
    keys: BTreeMap<String, usize>,
    bound: BTreeSet<String>,
    unhandled: usize,
    unfinished: usize,
    no_payload: usize,
    tasks: usize,
}

impl Ledger {
    fn events(&self) -> usize {
        self.keys.values().sum()
    }

    fn whole(&self, ids: &[String]) -> bool {
        let once = ids.iter().all(|id| self.keys.get(id) == Some(&1));
        let counts = (self.events(), self.tasks, self.bound.len());
        let rest = (self.unhandled, self.unfinished, self.no_payload);
        once && counts == (ids.len(), ids.len(), ids.len()) && rest == (0, 0, 0)
    }
}

fn ledger(data: &Path) -> Ledger {
    let opened = stores::open_on(data, tod::load::host_clock()).expect("the stores open");
    let events = support::events(&opened.records);
    let tasks = support::tasks(&opened.records);
    let states: BTreeMap<String, TaskState> = tasks
        .iter()
        .map(|task| (task.id.to_string(), task.state))
        .collect();
    let mut ledger = Ledger {
        tasks: tasks.len(),
        ..Ledger::default()
    };
    let mut lines = Vec::new();
    for event in &events {
        let key = event.delivery_id.key().as_str().to_owned();
        let task = event.task.map(|id| id.to_string());
        let state = task.as_ref().and_then(|id| states.get(id));
        let stored = opened.blobs.get(event.compartment, &event.payload_hash);
        let payload = matches!(stored, Ok(Some(_)));
        lines.push(format!(
            "event: {key} {:?} task={state:?} payload={payload}",
            event.status
        ));
        *ledger.keys.entry(key).or_default() += 1;
        ledger.unhandled += usize::from(event.status != EventStatus::Handled);
        ledger.unfinished += usize::from(!state.is_some_and(|state| ended(*state)));
        ledger.no_payload += usize::from(!payload);
        ledger.bound.extend(task);
    }
    lines.sort();
    for line in lines {
        println!("{line}");
    }
    println!(
        "rows: events={} tasks={} bound={} unhandled={} unfinished={} no_payload={}",
        ledger.events(),
        ledger.tasks,
        ledger.bound.len(),
        ledger.unhandled,
        ledger.unfinished,
        ledger.no_payload
    );
    ledger
}

fn health(layout: &Layout, live: &Live) {
    let text = fs::read_to_string(layout.health()).expect("the health file reads");
    println!("health.json: {}", text.trim_end());
    let (status, reason) = support::status(layout);
    let pid = support::health(layout)["pid"].as_u64();
    assert_eq!(
        (status.as_str(), reason.as_str()),
        ("unhealthy", Some("gate"))
    );
    assert_eq!(
        pid,
        Some(u64::from(live.id())),
        "the line names the live process"
    );
}

fn take_in(root: &Path) -> (usize, usize) {
    let opened = tod::load::set_up(root, &tod::load::host_clock()).ok();
    let opened = opened.expect("the standing root opens");
    let fixed = Fixed::default();
    let entropy = Arc::new(OsEntropy::system().expect("the random device opens"));
    let ports = wire::service_ports(&opened, &fixed, Arc::new(OsClock::system()), entropy);
    let sources = vec![support::source()];
    let worker = Worker::new(ports, fixed.runner.clone(), sources, LIMITS);
    let took = worker.expect("a worker of the case").take_in();
    println!("take-in: {took:?}");
    (took.stored, took.bound)
}

fn tasks(data: &Path) {
    let opened = stores::open_on(data, tod::load::host_clock()).expect("the stores open");
    let mut lines: Vec<String> = support::tasks(&opened.records)
        .iter()
        .map(|task| format!("task: {} {:?}", task.id, task.state))
        .collect();
    lines.sort();
    for line in lines {
        println!("{line}");
    }
}

fn make(root: &Path) -> Vec<String> {
    let layout = Layout::new(root).expect("the root resolves");
    let data = layout.data().to_path_buf();
    note("a service of this build starts over a new root and takes five arrivals");
    let live = up(root);
    health(&layout, &live);
    let taken = ids("taken", 5);
    append(&layout, &taken);
    assert!(rests(&data), "the root comes to rest");
    note("the service's wait answers done");
    let ran = live.stop();
    println!("child: {}", ran.status);
    assert_eq!(ran.status.code(), Some(0));
    note("two arrivals are appended, and a worker of the case takes them in and runs no task");
    let ready = ids("ready", 2);
    append(&layout, &ready);
    assert_eq!(take_in(root), (2, 2), "two events stored and bound");
    note("tod pause, a start under the pause, then two arrivals");
    assert_eq!(word("pause", &data).0, 0);
    let live = up(root);
    health(&layout, &live);
    let paused = ids("paused", 2);
    append(&layout, &paused);
    settled(&data);
    assert_eq!(word("status", &data).0, 0);
    note("the service's wait answers done");
    let ran = live.stop();
    println!("child: {}", ran.status);
    assert_eq!(ran.status.code(), Some(0));
    note("three arrivals are appended while no service runs");
    let down = ids("down", 3);
    append(&layout, &down);
    settled(&data);
    tasks(&data);
    files(&data);
    [taken, ready, paused, down].concat()
}

fn bound(root: &Path) {
    let layout = Layout::new(root).expect("the root resolves");
    let data = layout.data().to_path_buf();
    note("a service of this build starts over a new root and stops");
    let live = up(root);
    health(&layout, &live);
    assert_eq!(live.stop().status.code(), Some(0));
    note("one arrival is appended, a worker of the case takes it in,");
    note("and one holder claims the task with no step between the claims");
    append(&layout, &ids("bound", 1));
    let opened = tod::load::set_up(root, &tod::load::host_clock()).ok();
    let opened = opened.expect("the standing root opens");
    let fixed = Fixed::default();
    let entropy = Arc::new(OsEntropy::system().expect("the random device opens"));
    let ports = wire::service_ports(&opened, &fixed, Arc::new(OsClock::system()), entropy);
    let sources = vec![support::source()];
    let worker = Worker::new(ports.clone(), fixed.runner.clone(), sources, LIMITS);
    let took = worker.expect("a worker of the case").take_in();
    assert_eq!((took.stored, took.bound), (1, 1));
    let task = support::tasks(&*opened.records)[0].id;
    let holder = WorkerId::mint(Timestamp::from_millis(1), 1).expect("an id inside the range");
    let kernel = Kernel::new(ports, holder);
    for _ in 1..=RESTART_BOUND {
        kernel.claim(task).expect("a grant below the bound");
    }
    let past = kernel.claim(task);
    println!("claim {}: {past:?}", RESTART_BOUND + 1);
    assert_eq!(past.err(), Some(KernelError::RestartBound));
    drop((kernel, opened));
    note("the case sleeps past the lease term");
    std::thread::sleep(Duration::from_millis(LEASE_TERM_MS + 1_500));
    let (code, out) = word("status", &data);
    let shown = out
        .lines()
        .any(|line| line.starts_with("alert kind=restarts "));
    assert!(code == 0 && shown, "status shows the task at the bound");
    tasks(&data);
}

fn start(root: &Path, stem: &str) -> Ledger {
    let layout = Layout::new(root).expect("the root resolves");
    let data = layout.data().to_path_buf();
    files(&data);
    note("a service of this build starts over the root");
    let live = up(root);
    health(&layout, &live);
    settled(&data);
    assert_eq!(word("status", &data).0, 0);
    note("tod resume of this build");
    assert_eq!(word("resume", &data).0, 0);
    assert!(rests(&data), "the root comes to rest");
    note("two arrivals are appended behind the start");
    append(&layout, &ids(stem, 2));
    assert!(rests(&data), "the root comes to rest again");
    assert_eq!(word("status", &data).0, 0);
    let ran = live.stop();
    println!("child: {}", ran.status);
    assert_eq!(ran.status.code(), Some(0));
    files(&data);
    ledger(&data)
}

fn read(root: &Path) {
    let layout = Layout::new(root).expect("the root resolves");
    let data = layout.data().to_path_buf();
    files(&data);
    settled(&data);
    word("status", &data);
    tasks(&data);
    ledger(&data);
}

#[test]
fn a_root_with_handled_paused_and_pending_work_starts_twice_with_each_arrival_once() {
    let case = Case::new("twice");
    let mut all = make(case.root());
    for stem in ["first", "second"] {
        let rows = start(case.root(), stem);
        all.extend(ids(stem, 2));
        assert!(rows.whole(&all), "each arrival is one handled event");
    }
    case.finish();
}

fn scan(data: &Path) {
    let opened = stores::open_on(data, tod::load::host_clock()).expect("the stores open");
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for event in support::events(&opened.records) {
        let (status, by) = (event.status, event.delivered_by);
        let group = format!("{status:?} {by:?} version={}", event.schema_version.get());
        *counts.entry(group).or_default() += 1;
    }
    for (group, count) in counts {
        println!("events: {count} {group}");
    }
}

#[test]
fn step() {
    let (Ok(carried), Ok(step)) = (std::env::var(CARRIED), std::env::var(STEP)) else {
        return;
    };
    if step == "scan" {
        return scan(Path::new(&carried));
    }
    let carried = Path::new(&carried).join("var");
    let case = Case::new("step");
    let var = case.root().join("var");
    if !matches!(step.as_str(), "make" | "bound") {
        fs::rename(&carried, &var).expect("the carried root moves into the case");
    }
    let ran = std::panic::catch_unwind(|| match step.as_str() {
        "make" => drop(make(case.root())),
        "bound" => bound(case.root()),
        "start" => {
            let stem = std::env::var(STEM).expect("a stem");
            let rows = start(case.root(), &stem);
            let rest = (rows.unhandled, rows.unfinished, rows.no_payload);
            assert_eq!(rest, (0, 0, 0), "every event is handled");
            assert!(rows.keys.values().all(|count| *count == 1), "no key twice");
            if let Ok(count) = std::env::var(EVENTS) {
                assert_eq!(rows.events().to_string(), count, "the count of events");
            }
        }
        "read" => read(case.root()),
        other => panic!("{other} is no step"),
    });
    fs::rename(&var, &carried).expect("the root moves back");
    if let Err(panic) = ran {
        std::panic::resume_unwind(panic);
    }
    case.finish();
}

fn turn(binary: &Path, carried: &Path, step: &str, stem: &str, events: Option<usize>) -> bool {
    let mut command = Command::new(binary);
    command
        .args(["step", "--exact", "--nocapture", "--test-threads=1"])
        .env(CARRIED, carried)
        .env(STEP, step)
        .env(STEM, stem)
        .env_remove(EVENTS);
    if let Some(count) = events {
        command.env(EVENTS, count.to_string());
    }
    let output = command.output().expect("the step's binary runs");
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        println!("  {line}");
    }
    for line in String::from_utf8_lossy(&output.stderr).lines() {
        println!("  stderr: {line}");
    }
    output.status.success()
}

#[test]
fn two_builds_take_one_root_in_turn() {
    let Ok(other) = std::env::var(OTHER) else {
        return;
    };
    let here = std::env::current_exe().expect("the test binary's path");
    let other = std::path::PathBuf::from(other);
    let orders = [
        ("the other build first", &other, &here),
        ("this build first", &here, &other),
    ];
    for (order, first, second) in orders {
        let case = Case::new("turns");
        let turns = [
            (first, "make", None),
            (second, "read", None),
            (second, "start", Some(14)),
            (first, "start", Some(16)),
            (second, "start", Some(18)),
            (first, "read", None),
        ];
        for (nth, (binary, step, events)) in turns.into_iter().enumerate() {
            let by = if binary == &here {
                "this build"
            } else {
                "the other build"
            };
            note(&format!("{order}: turn {}, {step} by {by}", nth + 1));
            let stem = format!("turn{}", nth + 1);
            let passed = turn(binary, case.root(), step, &stem, events);
            assert!(passed, "{order}: turn {} passes", nth + 1);
        }
        case.finish();
    }
}

fn pending_task(data: &Path) -> String {
    let opened = stores::open_on(data, tod::load::host_clock()).expect("the stores open");
    let tasks = support::tasks(&opened.records);
    let pending = tasks.iter().filter(|task| task.state == TaskState::Pending);
    let mut ids: Vec<String> = pending.map(|task| task.id.to_string()).collect();
    ids.sort();
    ids.swap_remove(0)
}

#[test]
fn an_older_build_s_words_run_over_a_root_of_this_build() {
    let Ok(older) = std::env::var(OLDER) else {
        return;
    };
    let case = Case::new("older");
    let mut all = make(case.root());
    let data = case.layout().data().to_path_buf();
    let pending = pending_task(&data);
    let mut held = bytes(&data);
    let words = [
        ("status", None),
        ("cancel", Some(pending.as_str())),
        ("resume", None),
    ];
    for (word, id) in words {
        let (code, _) = said(&older, OLDER_TOD, word, &data, id);
        println!("older {word}: status={code}");
        changed(&data, &mut held);
    }
    tasks(&data);
    let rows = start(case.root(), "after");
    all.extend(ids("after", 2));
    let once = all.iter().all(|id| rows.keys.get(id) == Some(&1));
    assert!(
        once && rows.events() == all.len(),
        "each arrival is one event"
    );
    let rest = (rows.unhandled, rows.unfinished, rows.no_payload);
    assert_eq!(rest, (0, 0, 0), "every event is handled");
    case.finish();
}

#[test]
fn an_older_build_s_status_reads_a_root_that_holds_a_task_at_the_restart_bound() {
    let Ok(older) = std::env::var(OLDER) else {
        return;
    };
    let case = Case::new("older-bound");
    bound(case.root());
    let data = case.layout().data().to_path_buf();
    let mut held = bytes(&data);
    let (code, out) = said(&older, OLDER_TOD, "status", &data, None);
    changed(&data, &mut held);
    let restarts = |out: &str| {
        let lines = out.lines();
        lines
            .filter(|line| line.starts_with("alert kind=restarts "))
            .count()
    };
    println!("older status: status={code} restarts={}", restarts(&out));
    let (code, out) = word("status", &data);
    assert_eq!((code, restarts(&out)), (0, 1), "this build shows the task");
    case.finish();
}

#[test]
fn a_store_of_an_older_build_is_raised_by_this_build_s_first_word() {
    let (Ok(older), Ok(filled)) = (std::env::var(OLDER), std::env::var(FILLED)) else {
        return;
    };
    let case = Case::new("raise");
    let (dir, kept) = (case.root().join("dir"), case.root().join("kept"));
    cp(Path::new(&filled), &dir);
    let data = dir.join("stores");
    let mut held = bytes(&data);
    let (code, _) = said(&older, OLDER_TOD, "status", &data, None);
    assert_eq!(code, 0, "the older build reads its own store");
    changed(&data, &mut held);
    note("a copy of the store is taken while no process holds it");
    cp(&dir, &kept);
    assert_eq!(word("status", &data).0, 0);
    changed(&data, &mut held);
    let (code, _) = said(&older, OLDER_TOD, "status", &data, None);
    println!("older status behind this build's word: status={code}");
    changed(&data, &mut held);
    scan(&data);
    note("the store moves aside and the copy takes its place");
    fs::rename(&dir, case.root().join("raised")).expect("the store moves aside");
    cp(&kept, &dir);
    let (code, _) = said(&older, OLDER_TOD, "status", &data, None);
    assert_eq!(code, 0, "the older build reads the copy");
    case.finish();
}
