#![cfg(all(
    target_os = "linux",
    feature = "intake-spool",
    feature = "host-os",
    feature = "destination-file",
    feature = "listener-https"
))]

#[path = "service/support.rs"]
mod support;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use tod::serve::Host;
use tod::serve::layout::{Layout, SPOOL};
use tod::serve::run::{LIMITS, Stepped, Wait, Woke};
use tod::serve::stop::Stop;
use tod::serve::wire::{self, Fixed};
use tod::stores;
use tod_core::ports::intake::Arrival;
use tod_core::records::{DeliveryKey, EventKind, EventStatus, TaskId, TaskState, Timestamp};
use tod_host_os::{OsClock, OsEntropy};
use tod_intake_spool::IntakeSpool;
use tod_kernel::{PassKind, Worker};

use support::{Case, Child, OUT, Ran, Stopped};

const TOD: &str = env!("CARGO_BIN_EXE_tod");

const CHILD: &str = "child";

const CHILD_DEADLINE: Duration = Duration::from_secs(900);

const WAIT: Duration = Duration::from_millis(50);

const STREAK: u64 = 10;

const REST: Duration = Duration::from_secs(180);

const LIVE: Duration = Duration::from_secs(400);

const REST_WORD: &str = "rest";

const HOLD_WORD: &str = "hold";

const GO_WORD: &str = "go";

const HELD_LINE: &str = "the service holds the root";

const ARRIVALS: (&str, usize) = ("TOD_BESIDE_ARRIVALS", 40);

const PACE_MS: (&str, usize) = ("TOD_BESIDE_PACE_MS", 5);

const BODY: (&str, usize) = ("TOD_BESIDE_BODY", 64);

const HELD: (&str, usize) = ("TOD_BESIDE_HELD", 4);

const GAP_MS: (&str, usize) = ("TOD_BESIDE_GAP_MS", 0);

const TOGGLE_GAP_MS: (&str, usize) = ("TOD_BESIDE_TOGGLE_GAP_MS", 100);

const STATUS_LOOPS: (&str, usize) = ("TOD_BESIDE_STATUS_LOOPS", 1);

const CANCEL_GAP_MS: (&str, usize) = ("TOD_BESIDE_CANCEL_GAP_MS", 20);

fn knob((name, default): (&str, usize)) -> usize {
    let set = std::env::var(name).ok();
    set.and_then(|text| text.parse().ok()).unwrap_or(default)
}

fn millis(setting: (&str, usize)) -> Duration {
    Duration::from_millis(knob(setting) as u64)
}

fn note(text: &str) {
    println!("# {text}");
}

#[derive(Default)]
struct Steps {
    counts: BTreeMap<String, u64>,
    streak: u64,
    total: u64,
    ended: u64,
}

fn step_name(stepped: &Stepped) -> String {
    let name = match stepped {
        Stepped::Unread => "unread".to_owned(),
        Stepped::Paused(took) if took.stored == 0 => "paused".to_owned(),
        Stepped::Paused(_) => "paused-stored".to_owned(),
        Stepped::Passed(pass) => match &pass.did {
            PassKind::Idle => "idle".to_owned(),
            PassKind::Quiet => "quiet".to_owned(),
            PassKind::Claimed => "claimed".to_owned(),
            PassKind::Started => "started".to_owned(),
            PassKind::Relayed(turn) => match &turn.refused {
                None => "relayed".to_owned(),
                Some(refused) => format!("relayed-refused-{refused:?}"),
            },
            PassKind::Ended(cause) => format!("ended-{cause:?}"),
        },
    };
    name.replace(' ', "")
}
#[test]
fn child() {
    let Some((_, words)) = support::role() else {
        return;
    };
    let root = std::env::current_dir().expect("the child's working directory");
    let tls = support::read_tls();
    let steps = Arc::new(Mutex::new(Steps::default()));
    let ended = Arc::new(AtomicBool::new(false));
    let (hold, parked) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    let (asked, raised) = (Arc::clone(&steps), Arc::clone(&ended));
    let (holds, parks) = (Arc::clone(&hold), Arc::clone(&parked));
    std::thread::spawn(move || {
        for line in std::io::stdin().lines() {
            let Ok(line) = line else {
                break;
            };
            if line == REST_WORD {
                let steps = asked.lock().expect("the steps");
                let (streak, total, ended) = (steps.streak, steps.total, steps.ended);
                println!("rest s={streak} t={total} e={ended}");
            }
            if line == HOLD_WORD || line == GO_WORD {
                let on = line == HOLD_WORD;
                holds.store(on, Ordering::SeqCst);
                while parks.load(Ordering::SeqCst) != on {
                    std::thread::sleep(Duration::from_millis(1));
                }
                println!("{}", if on { "parked" } else { "going" });
            }
        }
        raised.store(true, Ordering::SeqCst);
    });
    let wait: Wait = Box::new(move |_| {
        std::thread::sleep(WAIT);
        while hold.load(Ordering::SeqCst) && !ended.load(Ordering::SeqCst) {
            parked.store(true, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(1));
        }
        parked.store(false, Ordering::SeqCst);
        if ended.load(Ordering::SeqCst) {
            Woke::Done
        } else {
            Woke::Again
        }
    });
    let counted = Arc::clone(&steps);
    let stops = support::stops(move |stop| {
        if let Stop::Stepped(stepped) = stop {
            let mut steps = counted.lock().expect("the steps");
            steps.total += 1;
            steps.streak = if stepped.idle() { steps.streak + 1 } else { 0 };
            let name = step_name(stepped);
            steps.ended += u64::from(name.starts_with("ended-"));
            *steps.counts.entry(name).or_default() += 1;
        }
    });
    let host = Host {
        store_clock: tod::load::host_clock(),
        wait,
        stops,
        fns: tod::serve::host::HostFns::system(),
    };
    let status = tod::serve::entry(words, &root, host, tls);
    let steps = steps.lock().expect("the steps");
    let counts = steps.counts.iter();
    let counts: Vec<String> = counts
        .map(|(name, count)| format!("{name}={count}"))
        .collect();
    println!("steps total={} {}", steps.total, counts.join(" "));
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

    fn running(&mut self) -> bool {
        self.0.running()
    }

    fn streak(&mut self) -> Option<(u64, u64, u64)> {
        if !self.0.running() {
            return None;
        }
        self.0.write_input(b"rest\n").ok()?;
        let line = self.0.read_line(OUT, "rest ").ok()?;
        let read = |name: &str| field(&line, name).parse().ok();
        Some((read("s=")?, read("t=")?, read("e=")?))
    }

    fn stop(mut self) -> Ran {
        self.0.close_input();
        self.0.ended()
    }

    fn park(&mut self, word: &str, answer: &str) {
        let asked = self.0.write_input(format!("{word}\n").as_bytes());
        asked.unwrap_or_else(|stopped| panic!("{}", stopped.why));
        self.0.line(OUT, answer);
    }

    fn term(mut self) -> (Ran, Duration) {
        let began = Instant::now();
        assert!(self.0.signal(support::SIGTERM), "the stop signal is sent");
        let ran = self.0.ended();
        (ran, began.elapsed())
    }
}

fn up(root: &Path) -> Live {
    Live::start(root).unwrap_or_else(|stopped| panic!("{}", stopped.why))
}
fn live_id(nth: usize) -> String {
    format!("live-{nth:06}")
}

fn held_id(nth: usize) -> String {
    format!("held-{nth:06}")
}

fn arrival(id: &str, body: usize) -> Arrival {
    let text = "b".repeat(body);
    let envelope = format!(
        r#"{{"v":1,"feed":"mail","port":"p","source":"s","id":"{id}","at":1,"body":"{text}"}}"#
    );
    let key = DeliveryKey::new(id).expect("a delivery key");
    let kind = EventKind::new("feed.mail").expect("an event kind");
    Arrival::new(key, kind, Vec::new(), envelope.into_bytes())
}

struct Producer {
    sent: Arc<AtomicUsize>,
    thread: JoinHandle<Option<String>>,
}

impl Producer {
    fn start(layout: &Layout, count: usize, pace: Duration, body: usize) -> Self {
        let dir = layout.data().join(SPOOL);
        let sent = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&sent);
        let thread = std::thread::spawn(move || {
            let spool = IntakeSpool::open(&dir).expect("the producer's handle");
            for nth in 1..=count {
                let arrival = arrival(&live_id(nth), body);
                if let Err(refused) = spool.append(&support::source(), &arrival) {
                    return Some(format!("{}: {refused:?}", live_id(nth)));
                }
                counted.store(nth, Ordering::SeqCst);
                std::thread::sleep(pace);
            }
            None
        });
        Self { sent, thread }
    }

    fn done(&self) -> bool {
        self.thread.is_finished()
    }

    /// If `end` returns `(n, _)`, the spool accepted `live_id(1)` through `live_id(n)`.
    fn end(self) -> (usize, Option<String>) {
        let refused = self.thread.join().expect("the producer ends");
        (self.sent.load(Ordering::SeqCst), refused)
    }
}

struct Said {
    word: String,
    code: i32,
    out: String,
    err: String,
    took: Duration,
    log: (Vec<u8>, Vec<u8>),
}

impl Said {
    fn held(&self) -> bool {
        let line = format!("tod {}: {HELD_LINE}\n", self.word);
        self.code == 3 && self.out.is_empty() && self.err == line
    }
}

fn log_head(data: &Path) -> Vec<u8> {
    use std::io::Read;

    let log = data.join(stores::RECORDS).join("store.db-wal");
    let mut head = Vec::new();
    if let Ok(log) = std::fs::File::open(log) {
        let _ = log.take(32).read_to_end(&mut head);
    }
    head
}

fn say(word: &str, data: &Path, id: Option<&str>) -> Said {
    let before = log_head(data);
    let began = Instant::now();
    let mut command = Command::new(TOD);
    command.arg(word).arg(data).args(id).stdin(Stdio::null());
    let output = command.output().expect("the built binary runs");
    let took = began.elapsed();
    let shown = data.to_str().expect("a UTF-8 case path");
    Said {
        word: word.to_owned(),
        code: output.status.code().expect("an exit status"),
        out: String::from_utf8_lossy(&output.stdout).into_owned(),
        err: String::from_utf8_lossy(&output.stderr).replace(shown, "<data>"),
        took,
        log: (before, log_head(data)),
    }
}

#[derive(Default)]
struct Answers {
    took: BTreeMap<String, Vec<u128>>,
    held: usize,
    restarted: usize,
    refused: usize,
    ran: usize,
}

impl Answers {
    fn add(&mut self, word: &str, said: &Said, id: Option<&str>) {
        let line = said.err.lines().next().unwrap_or("-");
        let line = id.map_or_else(|| line.to_owned(), |id| line.replace(id, "<id>"));
        let key = format!("{word} status={} stderr={line}", said.code);
        self.took
            .entry(key)
            .or_default()
            .push(said.took.as_micros());
        let (before, after) = &said.log;
        self.held += usize::from(!before.is_empty());
        self.restarted += usize::from(!before.is_empty() && before != after);
        self.refused += usize::from(said.held());
        self.ran += usize::from(!said.held());
    }

    fn merge(&mut self, other: Self) {
        for (key, took) in other.took {
            self.took.entry(key).or_default().extend(took);
        }
        self.held += other.held;
        self.restarted += other.restarted;
        self.refused += other.refused;
        self.ran += other.ran;
    }

    fn count(&self, holds: &str) -> usize {
        let matching = self.took.iter().filter(|(key, _)| key.contains(holds));
        matching.map(|(_, took)| took.len()).sum()
    }

    fn show(&self) {
        let (held, restarted) = (self.held, self.restarted);
        println!("log: found_bytes={held} started_again={restarted}");
        let (refused, ran) = (self.refused, self.ran);
        println!("answers: held_status_3={refused} other={ran}");
        for (key, took) in &self.took {
            let mut took = took.clone();
            took.sort_unstable();
            let at = |nth: usize| took[nth.min(took.len() - 1)] / 1_000;
            let (median, last) = (at(took.len() / 2), at(took.len()));
            let count = took.len();
            println!(
                "word: {key} count={count} min_ms={} median_ms={median} max_ms={last}",
                at(0)
            );
        }
    }
}
fn field<'a>(text: &'a str, name: &str) -> &'a str {
    let found = text
        .split_whitespace()
        .find_map(|word| word.strip_prefix(name));
    found.unwrap_or("-")
}

fn looped(
    stop: &Arc<AtomicBool>,
    mut turn: impl FnMut(&mut Answers) -> Duration + Send + 'static,
) -> JoinHandle<Answers> {
    let stop = Arc::clone(stop);
    std::thread::spawn(move || {
        let mut answers = Answers::default();
        while !stop.load(Ordering::SeqCst) {
            let gap = turn(&mut answers);
            std::thread::sleep(gap);
        }
        answers
    })
}

fn status_loop(stop: &Arc<AtomicBool>, data: &Path, gap: Duration) -> JoinHandle<Answers> {
    let data = data.to_path_buf();
    looped(stop, move |answers| {
        let root = if data.exists() {
            ""
        } else {
            " ahead-of-the-root"
        };
        let said = say("status", &data, None);
        let alerts = said.out.lines().filter(|line| line.starts_with("alert "));
        let mut alerts: Vec<&str> = alerts.map(|line| field(line, "kind=")).collect();
        alerts.dedup();
        let state = field(&said.out, "state=");
        let word = format!("status{root} state={state} alerts={}", alerts.join("+"));
        answers.add(&word, &said, None);
        gap
    })
}

fn toggle_loop(
    stop: &Arc<AtomicBool>,
    data: &Path,
    gap: Duration,
    landed: &Arc<AtomicUsize>,
) -> JoinHandle<Answers> {
    let (data, landed) = (data.to_path_buf(), Arc::clone(landed));
    let mut pause = true;
    looped(stop, move |answers| {
        let word = if pause { "pause" } else { "resume" };
        let said = say(word, &data, None);
        let shown = format!("{word} paused={}", field(&said.out, "paused="));
        answers.add(&shown, &said, None);
        landed.fetch_add(usize::from(said.code == 0), Ordering::SeqCst);
        pause = !pause;
        gap
    })
}

struct Cancels {
    tried: AtomicUsize,
    answered: Mutex<Vec<String>>,
}

fn cancel_loop(
    stop: &Arc<AtomicBool>,
    data: &Path,
    tasks: Vec<String>,
    cancels: &Arc<Cancels>,
) -> JoinHandle<Answers> {
    let (data, cancels) = (data.to_path_buf(), Arc::clone(cancels));
    let gap = millis(CANCEL_GAP_MS);
    let absent = TaskId::mint(Timestamp::from_millis(1), 2).expect("an id inside the range");
    let absent = absent.to_string();
    let mut next = 0;
    looped(stop, move |answers| {
        let (id, word) = match tasks.get(next) {
            Some(id) => (id.as_str(), "cancel"),
            None => (absent.as_str(), "cancel-absent"),
        };
        let said = say("cancel", &data, Some(id));
        answers.add(word, &said, Some(id));
        if next < tasks.len() {
            if said.code == 0 {
                let mut answered = cancels.answered.lock().expect("the cancels");
                answered.push(id.to_owned());
            }
            next += 1;
            cancels.tried.store(next, Ordering::SeqCst);
        }
        gap
    })
}

fn bind(root: &Path, layout: &Layout, count: usize, body: usize) -> Vec<String> {
    let spool = IntakeSpool::open(&layout.data().join(SPOOL)).expect("the case's spool handle");
    for nth in 1..=count {
        let arrival = arrival(&held_id(nth), body);
        let appended = spool.append(&support::source(), &arrival);
        appended.expect("the append returns");
    }
    drop(spool);
    let opened = tod::load::set_up(root, &tod::load::host_clock()).ok();
    let opened = opened.expect("the standing root opens");
    let fixed = Fixed::default();
    let entropy = Arc::new(OsEntropy::system().expect("the random device opens"));
    let ports = wire::service_ports(&opened, &fixed, Arc::new(OsClock::system()), entropy);
    let sources = vec![support::source()];
    let worker = Worker::new(ports, fixed.runner.clone(), sources, LIMITS);
    let mut worker = worker.expect("a worker of the case");
    let mut bound = 0;
    for _ in 0..count.max(8) {
        let took = worker.take_in();
        println!("take-in: {took:?}");
        bound += took.bound;
        if bound >= count {
            break;
        }
    }
    assert_eq!(bound, count, "the take-ins bind one task for each arrival");
    let tasks = support::tasks(&*opened.records);
    assert_eq!(tasks.len(), count, "one task for each arrival");
    tasks.iter().map(|task| task.id.to_string()).collect()
}
#[derive(Debug, Default)]
struct Rows {
    events: usize,
    tasks: usize,
    done: usize,
    cancelled: usize,
    open: usize,
    unhandled: usize,
    unbound: usize,
    doubled: usize,
    missing: usize,
    no_payload: usize,
    stray_cancels: usize,
    lost_cancels: usize,
}

impl Rows {
    fn whole(&self, arrivals: usize) -> bool {
        let counts = (self.events, self.tasks, self.done + self.cancelled);
        let faults = [
            self.open,
            self.unhandled,
            self.unbound,
            self.doubled,
            self.missing,
            self.no_payload,
            self.stray_cancels,
            self.lost_cancels,
        ];
        counts == (arrivals, arrivals, arrivals) && faults.iter().all(|count| *count == 0)
    }
}

/// `whole` requires the `Cancelled` task ids to match the ids in `answered` exactly.
fn rows(data: &Path, ids: &[String], answered: &[String]) -> Rows {
    use tod_core::ports::blob_store::BlobStore;

    let opened = stores::open_on(data, tod::load::host_clock()).expect("the stores open");
    let events = support::events(&opened.records);
    let tasks = support::tasks(&opened.records);
    let mut keys: BTreeMap<&str, usize> = BTreeMap::new();
    let mut rows = Rows {
        events: events.len(),
        tasks: tasks.len(),
        ..Rows::default()
    };
    let states: BTreeMap<String, TaskState> = tasks
        .iter()
        .map(|task| (task.id.to_string(), task.state))
        .collect();
    for event in &events {
        *keys.entry(event.delivery_id.key().as_str()).or_default() += 1;
        rows.unhandled += usize::from(event.status != EventStatus::Handled);
        let task = event.task.map(|id| id.to_string());
        let bound = task.is_some_and(|id| states.contains_key(&id));
        rows.unbound += usize::from(!bound);
        let stored = opened.blobs.get(event.compartment, &event.payload_hash);
        rows.no_payload += usize::from(!matches!(stored, Ok(Some(_))));
    }
    for (id, state) in &states {
        match state {
            TaskState::Done => rows.done += 1,
            TaskState::Cancelled => {
                rows.cancelled += 1;
                rows.stray_cancels += usize::from(!answered.contains(id));
            }
            _ => rows.open += 1,
        }
    }
    let cancelled = |id: &&String| states.get(*id) == Some(&TaskState::Cancelled);
    rows.lost_cancels = answered.len() - answered.iter().filter(cancelled).count();
    rows.doubled = keys.values().filter(|count| **count > 1).count();
    let held = |id: &&String| keys.contains_key(id.as_str());
    rows.missing = ids.len() - ids.iter().filter(held).count();
    println!("rows: {rows:?}");
    rows
}

fn health(layout: &Layout) -> (String, String, u64) {
    let text = std::fs::read_to_string(layout.health()).expect("the health file reads");
    println!("health.json: {}", text.trim_end());
    let (status, reason) = support::status(layout);
    let pid = support::health(layout)["pid"].as_u64();
    let reason = reason.as_str().unwrap_or("null").to_owned();
    (status, reason, pid.expect("a process id"))
}

fn gate(layout: &Layout, live: &Live) {
    let (status, reason, pid) = health(layout);
    assert_eq!((status.as_str(), reason.as_str()), ("unhealthy", "gate"));
    assert_eq!(pid, u64::from(live.id()), "the line names the live process");
}

fn ended(ran: &Ran) -> Option<i32> {
    for line in String::from_utf8_lossy(&ran.stdout).lines() {
        if line.starts_with("steps ") {
            println!("{line}");
        }
    }
    for line in String::from_utf8_lossy(&ran.stderr).lines().take(20) {
        println!("child stderr: {line}");
    }
    println!("child: {}", ran.status);
    ran.status.code()
}
fn rest(live: &mut Live, data: &Path) -> (bool, Duration) {
    let source = support::source();
    let spool = IntakeSpool::open(&data.join(SPOOL)).expect("the case's spool handle");
    let began = Instant::now();
    let mut first = None;
    loop {
        let ends = (spool.last(&source), spool.acked(&source));
        let drained = matches!(ends, (Ok(last), Ok(acked)) if last == acked);
        let Some((streak, total, _)) = live.streak() else {
            return (false, began.elapsed());
        };
        let first = *first.get_or_insert(total);
        if drained && streak >= STREAK && total >= first + STREAK {
            return (true, began.elapsed());
        }
        if began.elapsed() > REST {
            println!("rest: none within {REST:?}: spool {ends:?}");
            return (false, began.elapsed());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[derive(Clone, Copy)]
struct Words {
    status: bool,
    toggle: bool,
    cancel: bool,
    race: bool,
}

fn on_stopped(word: &str, data: &Path, id: Option<&str>, answers: &mut Answers) -> Said {
    let said = say(word, data, id);
    answers.add(&format!("{word}-on-the-stopped-root"), &said, id);
    let out = said.out.trim_end().replace('\n', " | ");
    let took = said.took.as_millis();
    println!(
        "stopped-root: word={word} status={} took_ms={took} out=[{out}] stderr=[{}]",
        said.code,
        said.err.trim_end()
    );
    said
}

struct Road {
    stop: Duration,
    words: Duration,
    start: Duration,
    good: bool,
}

fn road(
    root: &Path,
    data: &Path,
    live: Live,
    words: &[(&str, Option<&str>)],
    answers: &mut Answers,
) -> (Live, Road, Vec<Said>) {
    use std::os::unix::process::ExitStatusExt;

    let (ran, stop) = live.term();
    let signal = ran.status.signal();
    let began = Instant::now();
    let said: Vec<Said> = words
        .iter()
        .map(|(word, id)| on_stopped(word, data, *id, answers))
        .collect();
    let words = began.elapsed();
    let began = Instant::now();
    let live = up(root);
    let good = signal == Some(support::SIGTERM) && said.iter().all(|said| said.code == 0);
    let road = Road {
        stop,
        words,
        start: began.elapsed(),
        good,
    };
    println!(
        "road: stop_ms={} signal={signal:?} words={} words_ms={} start_ms={} good={good}",
        road.stop.as_millis(),
        said.len(),
        road.words.as_millis(),
        road.start.as_millis()
    );
    (live, road, said)
}

fn beside(name: &str, words: Words) {
    let (count, pace, body) = (knob(ARRIVALS), millis(PACE_MS), knob(BODY));
    let held = if words.cancel { knob(HELD) } else { 0 };
    let gap = millis(GAP_MS);
    let case = Case::new(name);
    let layout = case.layout();
    let data: PathBuf = layout.data().to_path_buf();
    println!("set: case={name} arrivals={count} pace={pace:?} body={body} held={held} gap={gap:?}");

    note("a service starts over a new root and stops at the end of its wait");
    let live = up(case.root());
    gate(&layout, &live);
    assert_eq!(ended(&live.stop()), Some(0));
    let mut answers = Answers::default();
    let mut tasks = Vec::new();
    let paused = held > 0 && !words.race;
    if held > 0 {
        note("a worker of the case binds a task to each held arrival");
        tasks = bind(case.root(), &layout, held, body);
    }
    if paused {
        note(
            "tod pause on the stopped root holds the tasks, and the pause stands at the next start",
        );
        let said = on_stopped("pause", &data, None, &mut answers);
        assert_eq!(said.code, 0, "{}", said.err);
    }

    note("the service starts again, a producer appends beside it, and the words run in loops");
    let mut live = up(case.root());
    gate(&layout, &live);
    let began = Instant::now();
    let stop = Arc::new(AtomicBool::new(false));
    let cancels = Arc::new(Cancels {
        tried: AtomicUsize::new(0),
        answered: Mutex::new(Vec::new()),
    });
    let landed = Arc::new(AtomicUsize::new(0));
    let mut loops = Vec::new();
    if words.status {
        for _ in 0..knob(STATUS_LOOPS) {
            loops.push(status_loop(&stop, &data, gap));
        }
    }
    if words.toggle {
        loops.push(toggle_loop(&stop, &data, millis(TOGGLE_GAP_MS), &landed));
    }
    if words.cancel {
        loops.push(cancel_loop(&stop, &data, tasks.clone(), &cancels));
    }
    let producer = Producer::start(&layout, count, pace, body);
    let source = support::source();
    let spool = IntakeSpool::open(&data.join(SPOOL)).expect("the case's spool handle");
    let mut early = false;
    loop {
        let Some((_, _, finished)) = live.streak() else {
            early = true;
            break;
        };
        let tried = cancels.tried.load(Ordering::SeqCst) == tasks.len();
        let ends = (spool.last(&source), spool.acked(&source));
        let taken = matches!(ends, (Ok(last), Ok(acked)) if last == acked);
        let worked = if paused {
            taken
        } else {
            finished >= count as u64
        };
        if (tried && producer.done() && worked) || began.elapsed() > LIVE {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let worked = began.elapsed();
    drop(spool);
    let (sent, refused) = producer.end();
    stop.store(true, Ordering::SeqCst);
    let mut said_beside = Answers::default();
    for looped in loops {
        said_beside.merge(looped.join().expect("a word's loop ends"));
    }
    let lasted = began.elapsed();
    let (words_beside, other) = (said_beside.refused + said_beside.ran, said_beside.ran);
    answers.merge(said_beside);
    let landed = landed.load(Ordering::SeqCst);

    let mut road_good = true;
    if paused {
        note("the road of the tip: the stop signal, the words on the stopped root, a new start");
        let (rested, _) = rest(&mut live, &data);
        let mut said: Vec<(&str, Option<&str>)> = vec![("status", None)];
        if words.cancel {
            said.extend(tasks.iter().map(|id| ("cancel", Some(id.as_str()))));
        }
        said.push(("resume", None));
        let (again, walked, answered) = road(case.root(), &data, live, &said, &mut answers);
        live = again;
        let stood = field(&answered[0].out, "paused=") == "yes";
        let mut cancelled = cancels.answered.lock().expect("the cancels");
        for (said, (word, id)) in answered.iter().zip(&said) {
            if *word == "cancel" && said.code == 0 {
                cancelled.extend(id.map(str::to_owned));
            }
        }
        road_good = rested && stood && walked.good;
        println!("road: case={name} rested={rested} pause_stood={stood}");
    }

    note("the root comes to rest and the service stops at the end of its wait");
    let (rested, rest_took) = rest(&mut live, &data);
    let running = live.running();
    let (status, reason, pid) = health(&layout);
    let named = pid == u64::from(live.id());
    let exit = ended(&live.stop());
    note("tod status on the stopped root reads the store's pause");
    let last = on_stopped("status", &data, None, &mut answers);
    let unpaused = last.code == 0 && field(&last.out, "paused=") == "no";
    let answered = cancels.answered.lock().expect("the cancels").clone();
    let ids = (1..=held).map(held_id).chain((1..=sent).map(live_id));
    let ids: Vec<String> = ids.collect();
    let rows = rows(&data, &ids, &answered);
    answers.show();

    let gated = (status.as_str(), reason.as_str()) == ("unhealthy", "gate");
    let lines = [
        (early, "the service ended beside the words"),
        (refused.is_some(), "the spool refused an append"),
        (other > 0, "a word beside the live service"),
        (
            landed > 0,
            "a pause or a resume answered 0 beside the live service",
        ),
        (!road_good, "the road by the stopped root"),
        (!rested, "the root did not come to rest"),
        (!running, "no service process stood at the end"),
        (!gated || !named, "the health line"),
        (exit != Some(0), "the service's exit status"),
        (!unpaused, "the store's pause at the end"),
        (!rows.whole(ids.len()), "the rows"),
    ];
    let failed: Vec<&str> = lines
        .iter()
        .filter(|line| line.0)
        .map(|line| line.1)
        .collect();
    println!(
        "run: case={name} sent={sent} held={held} cancelled={} lasted_ms={} rest_ms={} health={status}/{reason} \
         exit={exit:?} words={words_beside} failed={failed:?} refused={refused:?} odd={other} worked_ms={}",
        answered.len(),
        lasted.as_millis(),
        rest_took.as_millis(),
        worked.as_millis(),
    );
    assert!(failed.is_empty(), "{failed:?}");
    case.finish();
}
const NONE: Words = Words {
    status: false,
    toggle: false,
    cancel: false,
    race: false,
};

#[test]
fn a_service_under_a_producer_with_no_word_beside_it_holds_each_arrival_as_one_event() {
    beside("beside-none", NONE);
}

#[test]
fn tod_status_in_a_loop_beside_a_service_under_a_producer_costs_no_arrival() {
    let status = true;
    beside("beside-status", Words { status, ..NONE });
}

#[test]
fn tod_pause_and_tod_resume_in_turn_beside_a_service_under_a_producer_cost_no_arrival() {
    let toggle = true;
    beside("beside-toggle", Words { toggle, ..NONE });
}

#[test]
fn tod_cancel_in_a_loop_beside_a_paused_service_under_a_producer_costs_no_arrival() {
    let cancel = true;
    beside("beside-cancel", Words { cancel, ..NONE });
}

#[test]
fn the_four_words_in_loops_beside_a_service_under_a_producer_cost_no_arrival() {
    let (status, toggle, cancel) = (true, true, true);
    let words = Words {
        status,
        toggle,
        cancel,
        ..NONE
    };
    beside("beside-four", words);
}

#[test]
fn tod_cancel_in_a_loop_beside_a_service_that_claims_the_same_tasks_costs_no_arrival() {
    let (cancel, race) = (true, true);
    let words = Words {
        cancel,
        race,
        ..NONE
    };
    beside("beside-race", words);
}

const STARTS: (&str, usize) = ("TOD_BESIDE_STARTS", 4);

const TRIES: usize = 400;

#[test]
fn a_start_that_meets_tod_status_is_refused_with_stores_and_is_good_at_a_later_try() {
    let (starts, body, gap) = (knob(STARTS), knob(BODY), millis(GAP_MS));
    let case = Case::new("beside-starts");
    let layout = case.layout();
    let data: PathBuf = layout.data().to_path_buf();
    println!("set: case=beside-starts starts={starts} body={body} gap={gap:?}");
    note("tod status runs in loops from before the root stands");
    let stop = Arc::new(AtomicBool::new(false));
    let loops = (0..knob(STATUS_LOOPS)).map(|_| status_loop(&stop, &data, gap));
    let loops: Vec<JoinHandle<Answers>> = loops.collect();
    note("a service starts over a new root and stops at the end of its wait");
    let live = up(case.root());
    gate(&layout, &live);
    assert_eq!(ended(&live.stop()), Some(0));

    note(
        "a service starts, takes three arrivals and stops, in turn; a refused start is tried again",
    );
    let spool = IntakeSpool::open(&data.join(SPOOL)).expect("the case's spool handle");
    let mut ids = Vec::new();
    let mut ends: BTreeMap<String, usize> = BTreeMap::new();
    let (mut good, mut most) = (0, 0);
    for nth in 1..=starts {
        for part in 1..=3 {
            let id = format!("start-{nth:04}-{part}");
            let appended = spool.append(&support::source(), &arrival(&id, body));
            appended.expect("the append returns");
            ids.push(id);
        }
        for tries in 1..=TRIES {
            let end = match Live::start(case.root()) {
                Err(stopped) => {
                    let (status, reason) = support::status(&layout);
                    let reason = reason.as_str().unwrap_or("null");
                    format!("no start: {} health={status}/{reason}", stopped.status)
                }
                Ok(mut live) => {
                    let (rested, _) = rest(&mut live, &data);
                    format!("started rested={rested} {}", live.stop().status)
                }
            };
            let started = end.starts_with("started");
            *ends.entry(end).or_default() += 1;
            if started {
                good += 1;
                most = most.max(tries);
                println!("start: nth={nth} tries={tries}");
                break;
            }
        }
    }
    drop(spool);
    stop.store(true, Ordering::SeqCst);
    let mut answers = Answers::default();
    for looped in loops {
        answers.merge(looped.join().expect("a word's loop ends"));
    }
    for (end, count) in &ends {
        println!("start: {end} count={count}");
    }
    answers.show();

    note("the loops have ended; one more start brings the root to rest");
    let mut live = up(case.root());
    let (rested, _) = rest(&mut live, &data);
    let exit = ended(&live.stop());
    let rows = rows(&data, &ids, &[]);
    let refused = ends.get("no start: exit status: 1 health=unhealthy/stores");
    let refused = refused.copied().unwrap_or(0);
    let whole = ends.get("started rested=true exit status: 0").copied();
    let (whole, said) = (whole.unwrap_or(0), answers.count(""));
    let held = format!(" status=3 stderr=tod status: {HELD_LINE}");
    let known = |key: &&String| {
        let absent = key.contains(" status=1 stderr=tod status: the stores did not open");
        key.contains(" status=0 ")
            || key.contains(&held)
            || (absent && key.contains("ahead-of-the-root"))
    };
    let odd: usize = answers
        .took
        .iter()
        .filter(|(key, _)| !known(key))
        .map(|(_, took)| took.len())
        .sum();
    println!(
        "run: case=beside-starts starts={starts} good={good} refused={refused} most_tries={most} words={said} \
         odd={odd}"
    );
    assert!(
        rested && exit == Some(0),
        "the last start: {rested} {exit:?}"
    );
    assert!(rows.whole(ids.len()), "the rows");
    assert_eq!((good, whole), (starts, starts), "{ends:?}");
    assert_eq!(ends.len(), 1 + usize::from(refused > 0), "{ends:?}");
    assert_eq!(
        odd, 0,
        "a status word answered outside the three known answers"
    );
    case.finish();
}

type Entries = BTreeMap<PathBuf, (String, Vec<u8>)>;

fn seen(root: &Path) -> Entries {
    use std::os::unix::fs::MetadataExt;

    let line = |meta: &std::fs::Metadata| {
        format!(
            "ino={} mode={:o} len={} mtime={}.{:09} ctime={}.{:09}",
            meta.ino(),
            meta.mode(),
            meta.len(),
            meta.mtime(),
            meta.mtime_nsec(),
            meta.ctime(),
            meta.ctime_nsec()
        )
    };
    let mut found = Entries::new();
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        let meta = std::fs::symlink_metadata(&dir).expect("a directory's metadata");
        found.insert(dir.clone(), (line(&meta), Vec::new()));
        for entry in std::fs::read_dir(&dir).expect("a directory of the root lists") {
            let path = entry.expect("an entry").path();
            let meta = std::fs::symlink_metadata(&path).expect("an entry's metadata");
            if meta.is_dir() {
                dirs.push(path);
                continue;
            }
            let mut bytes = Vec::new();
            if meta.is_file() {
                bytes = std::fs::read(&path).expect("a file of the root reads");
            }
            found.insert(path, (line(&meta), bytes));
        }
    }
    found
}

fn changed(root: &Path, before: &Entries, after: &Entries) -> Vec<String> {
    let mut lines = Vec::new();
    let names = before.keys().chain(after.keys());
    let names: std::collections::BTreeSet<&PathBuf> = names.collect();
    for name in names {
        let shown = name.strip_prefix(root).unwrap_or(name).display();
        match (before.get(name), after.get(name)) {
            (Some(was), Some(is)) if was == is => {}
            (Some(was), Some(is)) => lines.push(format!(
                "{shown}: [{}] to [{}] bytes_equal={}",
                was.0,
                is.0,
                was.1 == is.1
            )),
            (Some(_), None) => lines.push(format!("{shown}: gone")),
            (None, _) => lines.push(format!("{shown}: new")),
        }
    }
    lines
}

const ROUNDS: (&str, usize) = ("TOD_BESIDE_ROUNDS", 20);

fn fed(spool: &IntakeSpool, ids: &mut Vec<String>, id: &str, body: usize) {
    let appended = spool.append(&support::source(), &arrival(id, body));
    appended.expect("the append returns");
    ids.push(id.to_owned());
}

#[test]
fn the_words_beside_a_service_inside_its_wait_end_at_status_3_and_change_no_entry_under_the_root() {
    let (rounds, body) = (knob(ROUNDS), knob(BODY));
    let case = Case::new("beside-parked");
    let layout = case.layout();
    let data: PathBuf = layout.data().to_path_buf();
    println!("set: case=beside-parked rounds={rounds} body={body}");
    note("a service starts over a new root, takes three arrivals and comes to rest");
    let mut live = up(case.root());
    gate(&layout, &live);
    let spool = IntakeSpool::open(&data.join(SPOOL)).expect("the case's spool handle");
    let mut ids = Vec::new();
    for nth in 1..=3 {
        fed(&spool, &mut ids, &format!("parked-{nth}"), body);
    }
    let (rested, _) = rest(&mut live, &data);
    assert!(rested, "the root comes to rest");

    note("the service's wait is held open: the service stands inside its wait and writes nothing");
    live.park(HOLD_WORD, "parked");
    let before = seen(case.root());
    let absent = TaskId::mint(Timestamp::from_millis(1), 2).expect("an id inside the range");
    let absent = absent.to_string();
    let said_words = [
        ("status", None),
        ("pause", None),
        ("resume", None),
        ("cancel", Some(absent.as_str())),
    ];
    let mut answers = Answers::default();
    for _ in 0..rounds {
        for (word, id) in said_words {
            answers.add(word, &say(word, &data, id), id);
        }
    }
    let held_by = [
        holders(&data, "data", live.id()),
        holders(layout.tod(), "var/tod", live.id()),
        holders(&data.join(SPOOL), "data/spool", live.id()),
    ];
    assert!(
        held_by[0] == [live.id()] && held_by[1] == [live.id()] && held_by[2].contains(&live.id()),
        "the lock table names the service on its three directories: {held_by:?}"
    );
    note("tod status on four other directories of the root");
    let places = [
        ("root", case.root().to_path_buf()),
        ("var/tod", layout.tod().to_path_buf()),
        ("var/tod/data/spool", data.join(SPOOL)),
        ("var/tod/data/records", data.join(stores::RECORDS)),
    ];
    let mut placed = Vec::new();
    for (name, place) in &places {
        let said = say("status", place, None);
        let (code, line) = (said.code, said.err.trim_end());
        println!(
            "place: status on {name}: status={code} stderr=[{line}] out_bytes={}",
            said.out.len()
        );
        placed.push((said.code, said.held()));
    }
    let after = seen(case.root());
    let moved = changed(case.root(), &before, &after);
    for line in &moved {
        println!("changed: {line}");
    }
    println!(
        "seen: entries={} bytes={} changed={}",
        before.len(),
        before.values().map(|entry| entry.1.len()).sum::<usize>(),
        moved.len()
    );

    note("the wait goes on, the service takes a further arrival and stops at the end of its wait");
    live.park(GO_WORD, "going");
    fed(&spool, &mut ids, "parked-4", body);
    drop(spool);
    let (rested, _) = rest(&mut live, &data);
    gate(&layout, &live);
    let exit = ended(&live.stop());
    let last = on_stopped("status", &data, None, &mut Answers::default());
    let rows = rows(&data, &ids, &[]);
    answers.show();
    let (held, other) = (answers.refused, answers.ran);
    println!(
        "run: case=beside-parked words={} held={held} odd={other} changed={} places={placed:?}",
        held + other,
        moved.len()
    );
    assert_eq!(other, 0, "a word beside the live service");
    assert!(moved.is_empty(), "{moved:?}");
    assert_eq!(
        placed,
        [(1, false), (3, true), (3, true), (1, false)],
        "status on the root, on var/tod, on the spool's directory and on the record store's"
    );
    assert!(rested && exit == Some(0), "the end: {rested} {exit:?}");
    assert_eq!((last.code, field(&last.out, "paused=")), (0, "no"));
    assert!(rows.whole(ids.len()), "the rows");
    case.finish();
}

const ROADS: (&str, usize) = ("TOD_BESIDE_ROADS", 2);

const PAUSED_MS: (&str, usize) = ("TOD_BESIDE_PAUSED_MS", 500);

const SETTLE: Duration = Duration::from_secs(120);

#[test]
fn a_pause_and_a_resume_reach_a_working_service_by_the_stop_the_word_and_a_new_start() {
    let (count, pace, body) = (knob(ARRIVALS), millis(PACE_MS), knob(BODY));
    let (roads, paused_for) = (knob(ROADS), millis(PAUSED_MS));
    let case = Case::new("beside-road");
    let layout = case.layout();
    let data: PathBuf = layout.data().to_path_buf();
    println!(
        "set: case=beside-road arrivals={count} pace={pace:?} body={body} roads={roads} paused={paused_for:?}"
    );
    note("a service starts over a new root and stops at the end of its wait");
    let live = up(case.root());
    gate(&layout, &live);
    assert_eq!(ended(&live.stop()), Some(0));

    note("the service starts again and a producer appends beside it through every road");
    let mut live = up(case.root());
    let producer = Producer::start(&layout, count, pace, body);
    let mut answers = Answers::default();
    let mut failed: Vec<String> = Vec::new();
    for nth in 1..=roads {
        let mark = count * nth / (roads + 1);
        while producer.sent.load(Ordering::SeqCst) < mark && !producer.done() {
            std::thread::sleep(Duration::from_millis(5));
        }
        for (word, was, then) in [("pause", "no", "yes"), ("resume", "yes", "no")] {
            note("the word beside the working service, then its road by the stopped root");
            let beside = say(word, &data, None);
            answers.add(word, &beside, None);
            let began = Instant::now();
            let said = [("status", None), (word, None), ("status", None)];
            let (again, walked, said) = road(case.root(), &data, live, &said, &mut answers);
            live = again;
            let out = began.elapsed().as_millis();
            gate(&layout, &live);
            let paused = (
                field(&said[0].out, "paused="),
                field(&said[2].out, "paused="),
            );
            let pending = (
                field(&said[0].out, "pending="),
                field(&said[2].out, "pending="),
            );
            println!(
                "road: case=beside-road nth={nth} word={word} out_of_service_ms={out} stop_ms={} words_ms={} \
                 start_ms={} paused={paused:?} pending={pending:?} sent={}",
                walked.stop.as_millis(),
                walked.words.as_millis(),
                walked.start.as_millis(),
                producer.sent.load(Ordering::SeqCst)
            );
            if !(beside.held() && walked.good && paused == (was, then)) {
                failed.push(format!("road {nth} {word}"));
            }
            std::thread::sleep(paused_for);
        }
    }

    note("the producer ends; the service stops at rest and starts again until no task stands open");
    let (sent, refused) = producer.end();
    let ids: Vec<String> = (1..=sent).map(live_id).collect();
    let began = Instant::now();
    let mut tries = 0;
    let rows = loop {
        tries += 1;
        let (rested, _) = rest(&mut live, &data);
        let exit = ended(&live.stop());
        if !rested || exit != Some(0) {
            failed.push(format!("try {tries}: rested={rested} exit={exit:?}"));
        }
        let rows = rows(&data, &ids, &[]);
        if rows.open == 0 || began.elapsed() > SETTLE {
            break rows;
        }
        std::thread::sleep(Duration::from_secs(5));
        live = up(case.root());
    };
    let settled = began.elapsed().as_millis();
    let last = on_stopped("status", &data, None, &mut answers);
    answers.show();
    println!(
        "run: case=beside-road sent={sent} roads={roads} tries={tries} settle_ms={settled} failed={failed:?} \
         refused={refused:?}"
    );
    assert!(failed.is_empty() && refused.is_none(), "{failed:?}");
    assert_eq!(
        (
            last.code,
            field(&last.out, "paused="),
            field(&last.out, "pending=")
        ),
        (0, "no", "0")
    );
    assert!(rows.whole(ids.len()), "the rows");
    case.finish();
}

fn start_to_its_end(root: &Path, place: &str) -> (Option<i32>, String) {
    let ran = support::spawn(CHILD, "up", root, &support::LINE);
    let err = String::from_utf8_lossy(&ran.stderr).into_owned();
    let out = String::from_utf8_lossy(&ran.stdout);
    let started = out.lines().any(|line| support::started(line).is_some());
    let code = ran.status.code();
    println!(
        "start: place={place} status={code:?} start_line={started} stderr=[{}]",
        err.trim_end()
    );
    (code, err)
}

/// One read of `/proc/locks` listed no line for a held lock in a run beside the workspace's other cases, so
/// `holders` reads until the table lists `want` on `dir`, for at most two seconds.
fn holders(dir: &Path, place: &str, want: u32) -> Vec<u32> {
    use std::os::unix::fs::MetadataExt;

    let meta = std::fs::metadata(dir).expect("the directory's metadata");
    let dev = meta.dev();
    let major = ((dev >> 32) & 0xffff_f000) | ((dev >> 8) & 0xfff);
    let minor = ((dev >> 12) & 0xffff_ff00) | (dev & 0xff);
    let named = format!("{major:02x}:{minor:02x}:{}", meta.ino());
    let (mut found, mut lines) = (Vec::new(), Vec::new());
    for read in 1..=100 {
        let table = std::fs::read_to_string("/proc/locks").expect("the lock table reads");
        (found, lines) = (Vec::new(), Vec::new());
        for line in table.lines() {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if let [_, "FLOCK", _, _, pid, file, ..] = fields[..]
                && file == named
            {
                lines.push(format!(
                    "lock: place={place} read={read} {}",
                    fields[1..].join(" ")
                ));
                found.extend(pid.parse::<u32>().ok());
            }
        }
        if found.contains(&want) {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    for line in lines {
        println!("{line}");
    }
    found
}

fn health_text(layout: &Layout) -> String {
    let text = std::fs::read_to_string(layout.health()).expect("the health file reads");
    println!("health.json: {}", text.trim_end());
    text
}

#[test]
fn a_second_start_beside_a_live_service_ends_at_status_1_with_its_line_and_keeps_the_health_file() {
    let case = Case::new("beside-second-start");
    let layout = case.layout();
    let data: PathBuf = layout.data().to_path_buf();
    note("a service starts over a new root and takes one arrival");
    let mut live = up(case.root());
    gate(&layout, &live);
    let spool = IntakeSpool::open(&data.join(SPOOL)).expect("the case's spool handle");
    let mut ids = Vec::new();
    fed(&spool, &mut ids, "second-1", knob(BODY));
    let (rested, _) = rest(&mut live, &data);
    assert!(rested, "the root comes to rest");
    live.park(HOLD_WORD, "parked");
    let (before, entries) = (health_text(&layout), seen(case.root()));

    note("three further starts over the same root, each run to its end");
    let mut ends = Vec::new();
    for _ in 0..3 {
        ends.push(start_to_its_end(case.root(), "beside-the-live-service"));
    }
    let after = health_text(&layout);
    let moved = changed(case.root(), &entries, &seen(case.root()));
    for line in &moved {
        println!("changed: {line}");
    }
    println!(
        "run: case=beside-second-start starts={} changed={} health_kept={}",
        ends.len(),
        moved.len(),
        before == after
    );
    let line = "tod serve: another process holds the root\n".to_owned();
    assert!(
        ends.iter().all(|end| *end == (Some(1), line.clone())),
        "{ends:?}"
    );
    assert_eq!(before, after, "the health file keeps its bytes");
    assert!(moved.is_empty(), "{moved:?}");

    note("the first service works on and stops at the end of its wait; then a start is good");
    live.park(GO_WORD, "going");
    fed(&spool, &mut ids, "second-2", knob(BODY));
    drop(spool);
    let (rested, _) = rest(&mut live, &data);
    gate(&layout, &live);
    assert!(
        rested && ended(&live.stop()) == Some(0),
        "the first service"
    );
    let (code, err) = start_to_its_end(case.root(), "behind-the-stop");
    assert_eq!((code, err.as_str()), (Some(0), ""));
    assert!(rows(&data, &ids, &[]).whole(ids.len()), "the rows");
    case.finish();
}

#[test]
fn a_word_that_stands_inside_its_run_refuses_a_second_word_and_each_start_until_it_ends() {
    let case = Case::new("beside-held-word");
    let layout = case.layout();
    let data: PathBuf = layout.data().to_path_buf();
    note("a service starts over a new root, takes one arrival and stops at the end of its wait");
    let mut live = up(case.root());
    let spool = IntakeSpool::open(&data.join(SPOOL)).expect("the case's spool handle");
    let mut ids = Vec::new();
    fed(&spool, &mut ids, "held-word-1", knob(BODY));
    let (rested, _) = rest(&mut live, &data);
    assert!(
        rested && ended(&live.stop()) == Some(0),
        "the first service"
    );
    let good = health_text(&layout);

    note("tod status on the stopped root, its standard output a full pipe that nothing reads");
    let (reader, writer) = std::io::pipe().expect("a pipe");
    let filled = support::fill(&writer);
    let mut word = Command::new(TOD);
    word.arg("status")
        .arg(&data)
        .stdin(Stdio::null())
        .stdout(writer)
        .stderr(Stdio::piped());
    let mut word = Child::start(word, "status");
    std::thread::sleep(Duration::from_millis(500));

    note("a second word and three starts beside the word that stands");
    let second = say("status", &data, None);
    println!(
        "second word: status={} stderr=[{}] out_bytes={}",
        second.code,
        second.err.trim_end(),
        second.out.len()
    );
    let mut ends = Vec::new();
    for _ in 0..3 {
        ends.push(start_to_its_end(case.root(), "beside-the-held-word"));
    }
    let refused = health_text(&layout);
    let held_by = holders(&data, "beside-the-held-word", word.id());
    assert_eq!(held_by, [word.id()], "the lock table names the word");
    let (status, reason) = support::status(&layout);
    let began = Instant::now();
    fed(&spool, &mut ids, "held-word-2", knob(BODY));
    drop(spool);

    note("the pipe is read, the word ends, and the next start is good");
    word.attach(OUT, reader, filled + support::CAPTURE);
    let ran = word.ended();
    let out = String::from_utf8_lossy(&ran.stdout);
    let out = out.trim_start_matches('\n').trim_end().replace('\n', " | ");
    println!("held word: {} out=[{out}]", ran.status);
    let mut live = up(case.root());
    let (rested, _) = rest(&mut live, &data);
    println!(
        "run: case=beside-held-word refused_starts={} health={status}/{} waited_ms={}",
        ends.len(),
        reason.as_str().unwrap_or("null"),
        began.elapsed().as_millis()
    );
    gate(&layout, &live);
    assert!(rested && ended(&live.stop()) == Some(0), "the last service");
    assert!(second.held(), "the second word: {}", second.err);
    assert!(
        ends.iter().all(|end| *end == (Some(1), String::new())),
        "{ends:?}"
    );
    assert_eq!(
        (status.as_str(), reason.as_str()),
        ("unhealthy", Some("stores"))
    );
    assert_ne!(good, refused, "the refused start wrote the health file");
    assert_eq!(ran.status.code(), Some(0), "the held word ends at status 0");
    assert!(rows(&data, &ids, &[]).whole(ids.len()), "the rows");
    case.finish();
}

const RACES: (&str, usize) = ("TOD_BESIDE_RACES", 10);

const RACE_BURST: (&str, usize) = ("TOD_BESIDE_RACE_BURST", 0);

#[test]
fn a_word_said_at_once_behind_the_stop_signal_ends_at_status_3_or_runs_and_the_next_word_runs() {
    let (rounds, burst) = (knob(RACES), knob(RACE_BURST));
    let case = Case::new("beside-at-once");
    let layout = case.layout();
    let data: PathBuf = layout.data().to_path_buf();
    println!("set: case=beside-at-once rounds={rounds} burst={burst}");
    let (mut held, mut ran) = (0, 0);
    let mut answers = Answers::default();
    let mut ids = Vec::new();
    for nth in 1..=rounds {
        let mut live = up(case.root());
        gate(&layout, &live);
        let (rested, _) = rest(&mut live, &data);
        assert!(rested, "round {nth}: the root comes to rest");
        if burst > 0 {
            let spool = IntakeSpool::open(&data.join(SPOOL)).expect("the case's spool handle");
            for part in 1..=burst {
                fed(
                    &spool,
                    &mut ids,
                    &format!("burst-{nth:04}-{part:03}"),
                    knob(BODY),
                );
            }
            std::thread::sleep(WAIT * 3);
        }
        assert!(live.0.signal(support::SIGTERM), "the stop signal is sent");
        let at_once = say("status", &data, None);
        answers.add("status-at-once", &at_once, None);
        let ran_out = live.0.ended();
        let later = say("status", &data, None);
        answers.add("status-behind-the-exit", &later, None);
        held += usize::from(at_once.held());
        ran += usize::from(at_once.code == 0);
        assert!(
            at_once.held() || at_once.code == 0,
            "round {nth}: the word at once answered {} {:?}",
            at_once.code,
            at_once.err
        );
        assert_eq!(later.code, 0, "round {nth}: the word behind the exit");
        assert_eq!(field(&later.out, "paused="), "no", "round {nth}");
        println!("child: {}", ran_out.status);
    }
    answers.show();
    println!(
        "run: case=beside-at-once rounds={rounds} burst={burst} held_at_once={held} ran_at_once={ran}"
    );
    assert_eq!(held + ran, rounds);
    if burst > 0 {
        note("the service starts again until no task of the bursts stands open");
        let began = Instant::now();
        loop {
            let mut live = up(case.root());
            let (rested, _) = rest(&mut live, &data);
            assert!(rested && ended(&live.stop()) == Some(0), "the last service");
            let rows = rows(&data, &ids, &[]);
            if rows.open == 0 || began.elapsed() > SETTLE {
                println!(
                    "settle: case=beside-at-once settle_ms={}",
                    began.elapsed().as_millis()
                );
                assert!(rows.whole(ids.len()), "the rows");
                break;
            }
            std::thread::sleep(Duration::from_secs(5));
        }
    }
    case.finish();
}
