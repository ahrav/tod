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
    let (asked, raised) = (Arc::clone(&steps), Arc::clone(&ended));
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
        }
        raised.store(true, Ordering::SeqCst);
    });
    let wait: Wait = Box::new(move |_| {
        std::thread::sleep(WAIT);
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
    code: i32,
    out: String,
    err: String,
    took: Duration,
    log: (Vec<u8>, Vec<u8>),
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
    }

    fn merge(&mut self, other: Self) {
        for (key, took) in other.took {
            self.took.entry(key).or_default().extend(took);
        }
        self.held += other.held;
        self.restarted += other.restarted;
    }

    fn count(&self, holds: &str) -> usize {
        let matching = self.took.iter().filter(|(key, _)| key.contains(holds));
        matching.map(|(_, took)| took.len()).sum()
    }

    fn show(&self) {
        let (held, restarted) = (self.held, self.restarted);
        println!("log: found_bytes={held} started_again={restarted}");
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
    mut paused: bool,
) -> JoinHandle<Answers> {
    let data = data.to_path_buf();
    looped(stop, move |answers| {
        let word = if paused { "resume" } else { "pause" };
        let said = say(word, &data, None);
        let shown = format!("{word} paused={}", field(&said.out, "paused="));
        answers.add(&shown, &said, None);
        if said.code == 0 {
            paused = !paused;
        }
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

fn resumed(data: &Path, answers: &mut Answers) -> bool {
    for _ in 0..20 {
        let said = say("resume", data, None);
        answers.add("resume-at-the-end", &said, None);
        if said.code == 0 {
            return true;
        }
    }
    false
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
        note("tod pause holds the tasks");
        let said = say("pause", &data, None);
        answers.add("pause-at-the-start", &said, None);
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
    let mut loops = Vec::new();
    if words.status {
        for _ in 0..knob(STATUS_LOOPS) {
            loops.push(status_loop(&stop, &data, gap));
        }
    }
    if words.toggle {
        loops.push(toggle_loop(&stop, &data, millis(TOGGLE_GAP_MS), paused));
    }
    if words.cancel {
        loops.push(cancel_loop(&stop, &data, tasks.clone(), &cancels));
    }
    let producer = Producer::start(&layout, count, pace, body);
    let source = support::source();
    let spool = IntakeSpool::open(&data.join(SPOOL)).expect("the case's spool handle");
    let stays_paused = paused && !words.toggle;
    let mut early = false;
    loop {
        let Some((_, _, finished)) = live.streak() else {
            early = true;
            break;
        };
        let tried = cancels.tried.load(Ordering::SeqCst) == tasks.len();
        let ends = (spool.last(&source), spool.acked(&source));
        let taken = matches!(ends, (Ok(last), Ok(acked)) if last == acked);
        let worked = if stays_paused {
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
    for looped in loops {
        answers.merge(looped.join().expect("a word's loop ends"));
    }
    let lasted = began.elapsed();
    let resumed = !(words.toggle || paused) || resumed(&data, &mut answers);

    note(
        "the loops have ended; the root comes to rest and the service stops at the end of its wait",
    );
    let (rested, rest_took) = rest(&mut live, &data);
    let running = live.running();
    let (status, reason, pid) = health(&layout);
    let named = pid == u64::from(live.id());
    let exit = ended(&live.stop());
    let answered = cancels.answered.lock().expect("the cancels").clone();
    let ids = (1..=held).map(held_id).chain((1..=sent).map(live_id));
    let ids: Vec<String> = ids.collect();
    let rows = rows(&data, &ids, &answered);
    answers.show();

    let lines = [
        (early, "the service ended beside the words"),
        (refused.is_some(), "the spool refused an append"),
        (!resumed, "no resume at the end answered 0"),
        (!rested, "the root did not come to rest"),
        (!running, "no service process stood at the end"),
        (
            (status.as_str(), reason.as_str()) != ("unhealthy", "gate") || !named,
            "the health line",
        ),
        (exit != Some(0), "the service's exit status"),
        (!rows.whole(ids.len()), "the rows"),
    ];
    let failed: Vec<&str> = lines
        .iter()
        .filter(|line| line.0)
        .map(|line| line.1)
        .collect();
    let said = answers.count("");
    let odd = said - answers.count(" status=0 ");
    println!(
        "run: case={name} sent={sent} held={held} cancelled={} lasted_ms={} rest_ms={} health={status}/{reason} \
         exit={exit:?} words={said} failed={failed:?} refused={refused:?} odd={odd} worked_ms={}",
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

#[test]
fn a_service_started_and_stopped_in_turn_beside_tod_status_in_loops_starts_each_time() {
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

    note("a service starts, takes three arrivals and stops, in turn");
    let spool = IntakeSpool::open(&data.join(SPOOL)).expect("the case's spool handle");
    let mut ids = Vec::new();
    let mut ends: BTreeMap<String, usize> = BTreeMap::new();
    for nth in 1..=starts {
        for part in 1..=3 {
            let id = format!("start-{nth:04}-{part}");
            let appended = spool.append(&support::source(), &arrival(&id, body));
            appended.expect("the append returns");
            ids.push(id);
        }
        let end = match Live::start(case.root()) {
            Err(stopped) => {
                let (status, reason, _) = health(&layout);
                format!("no start: {} health={status}/{reason}", stopped.status)
            }
            Ok(mut live) => {
                let (rested, _) = rest(&mut live, &data);
                format!("started rested={rested} {}", live.stop().status)
            }
        };
        *ends.entry(end).or_default() += 1;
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
    let good = ends.get("started rested=true exit status: 0").copied();
    let (good, said) = (good.unwrap_or(0), answers.count(""));
    let odd = said - answers.count(" status=0 ");
    println!("run: case=beside-starts starts={starts} good={good} words={said} odd={odd}");
    assert!(
        rested && exit == Some(0),
        "the last start: {rested} {exit:?}"
    );
    assert!(rows.whole(ids.len()), "the rows");
    assert_eq!(good, starts, "{ends:?}");
    case.finish();
}
