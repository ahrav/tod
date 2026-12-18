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
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tod::serve::Host;
use tod::serve::health::{Reason, Status};
use tod::serve::layout::{Layout, SPOOL};
use tod::serve::run::{Faults, LIMITS, Stepped, Stepper, Wait, Woke};
use tod::serve::stop::Stop;
use tod::serve::wire::{self, Fixed};
use tod::stores;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{Record, RecordKind};
use tod_core::ports::runner::{InMemoryRunner, PeerMove, ScriptedPeer};
use tod_core::records::{
    AlertKind, CancelRule, ContentHash, CorrelationId, DeliveryKey, EventKind, EventStatus,
    ScopeId, TaskState, Timestamp, Trigger, WaitState,
};
use tod_core::run::{RunReply, RunRequest};
use tod_core::verbs::{Step, StepEnd, WaitRequest};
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

const SETTLE: Duration = Duration::from_secs(240);

const REST_WORD: &str = "rest";

const UP: &str = "up";

const PARK: &str = "park";

const PARKING: &str = "parking";

const SIGINT: i32 = 2;

const SIGKILL: i32 = 9;

const SIGNALS: [(&str, i32); 3] = [
    ("int", SIGINT),
    ("term", support::SIGTERM),
    ("kill", SIGKILL),
];

const MAX_US: (&str, usize) = ("TOD_ENDED_MAX_US", 12_000);

const STEP_US: (&str, usize) = ("TOD_ENDED_STEP_US", 3_000);

const PER: (&str, usize) = ("TOD_ENDED_PER", 2);

const BODY: (&str, usize) = ("TOD_ENDED_BODY", 64);

fn knob((name, default): (&str, usize)) -> usize {
    let set = std::env::var(name).ok();
    set.and_then(|text| text.parse().ok()).unwrap_or(default)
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
    let Some((role, words)) = support::role() else {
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
        fns: tod::serve::host::HostFns::system(),
    };
    let status = if role == PARK {
        parking_entry(words, &root, host, tls)
    } else {
        tod::serve::entry(words, &root, host, tls)
    };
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
    fn start(root: &Path, role: &str) -> Result<Self, Stopped> {
        let mut command = support::rerun(CHILD, role, root, &support::LINE);
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = Child::within(command, role, CHILD_DEADLINE);
        child.feed(support::keys().text().as_bytes());
        loop {
            let line = child.read_line(OUT, "")?;
            if support::started(&line).is_some() || line.ends_with(PARKING) {
                return Ok(Self(child));
            }
        }
    }

    fn id(&self) -> u32 {
        self.0.id()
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

    fn term(mut self) -> Ran {
        assert!(self.0.signal(support::SIGTERM), "the stop signal is sent");
        self.0.ended()
    }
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

fn field<'a>(text: &'a str, name: &str) -> &'a str {
    let found = text
        .split_whitespace()
        .find_map(|word| word.strip_prefix(name));
    found.unwrap_or("-")
}

struct Said {
    code: i32,
    out: String,
    err: String,
    took: Duration,
}

fn say(word: &str, data: &Path, id: Option<&str>) -> Said {
    let began = Instant::now();
    let mut command = Command::new(TOD);
    command.arg(word).arg(data).args(id).stdin(Stdio::null());
    let output = command.output().expect("the built binary runs");
    Said {
        code: output.status.code().expect("an exit status"),
        out: String::from_utf8_lossy(&output.stdout).into_owned(),
        err: String::from_utf8_lossy(&output.stderr).into_owned(),
        took: began.elapsed(),
    }
}

struct Ended {
    signal: Option<i32>,
    code: Option<i32>,
    out: String,
    err: String,
    took: Duration,
}

/// `end_word` starts `tod <word> <data> [id]`, waits `delay` from the return of the spawn and sends `signal` to
/// the process. A command that has ended by then reads its own status, and one that has not reads the signal.
fn end_word(word: &str, data: &Path, id: Option<&str>, signal: i32, delay: Duration) -> Ended {
    use std::os::unix::process::ExitStatusExt;

    let mut command = Command::new(TOD);
    command.arg(word).arg(data).args(id);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let child = command.spawn().expect("the built binary runs");
    let began = Instant::now();
    while began.elapsed() < delay {
        std::hint::spin_loop();
    }
    assert!(support::signal(child.id(), signal), "the signal is sent");
    let output = child.wait_with_output().expect("the command's end");
    Ended {
        signal: output.status.signal(),
        code: output.status.code(),
        out: String::from_utf8_lossy(&output.stdout).into_owned(),
        err: String::from_utf8_lossy(&output.stderr).into_owned(),
        took: began.elapsed(),
    }
}

/// The record store's rows that the four commands write, read through a handle of the case.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Root {
    paused_at: Option<u64>,
    pause_notes: usize,
    stale_notes: usize,
    other_notes: usize,
    notes_without_text: usize,
    tasks: BTreeMap<String, (TaskState, u64, bool)>,
}

fn root_rows(data: &Path) -> Root {
    let opened = stores::open_on(data, tod::load::host_clock()).expect("the stores open");
    let scopes = support::rows(&opened.records, RecordKind::Scope);
    let paused_at = scopes.iter().find_map(|row| match row {
        Record::Scope(scope) if scope.id == ScopeId::STORE => {
            Some(scope.paused_at.map(|at| at.as_millis()))
        }
        _ => None,
    });
    let body = |kind: AlertKind| ContentHash::of(kind.text().as_bytes());
    let (pause, stale) = (body(AlertKind::Pause), body(AlertKind::StaleIntake));
    let mut root = Root {
        paused_at: paused_at.flatten(),
        pause_notes: 0,
        stale_notes: 0,
        other_notes: 0,
        notes_without_text: 0,
        tasks: BTreeMap::new(),
    };
    for row in support::rows(&opened.records, RecordKind::Note) {
        let Record::Note(note) = row else {
            continue;
        };
        let text = opened.blobs.get(note.compartment, &note.body);
        root.notes_without_text += usize::from(!matches!(text, Ok(Some(_))));
        if note.body == pause {
            root.pause_notes += 1;
        } else if note.body == stale {
            root.stale_notes += 1;
        } else {
            root.other_notes += 1;
        }
    }
    for task in support::tasks(&opened.records) {
        let row = (
            task.state,
            task.fencing_token.get(),
            task.lease_holder.is_some(),
        );
        root.tasks.insert(task.id.to_string(), row);
    }
    root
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
fn rows(data: &Path, ids: &[String], answered: &BTreeSet<String>) -> Rows {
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

fn gate(layout: &Layout, live: &Live) {
    let (status, reason) = support::status(layout);
    let pid = support::health(layout)["pid"].as_u64();
    let reason = reason.as_str().unwrap_or("null");
    assert_eq!(
        (status.as_str(), reason, pid),
        ("unhealthy", "gate", Some(u64::from(live.id()))),
        "the health file behind a start"
    );
}

fn rest(live: &mut Live, data: &Path) -> bool {
    let source = support::source();
    let spool = IntakeSpool::open(&data.join(SPOOL)).expect("the case's spool handle");
    let began = Instant::now();
    let mut first = None;
    loop {
        let ends = (spool.last(&source), spool.acked(&source));
        let drained = matches!(ends, (Ok(last), Ok(acked)) if last == acked);
        let Some((streak, total, _)) = live.streak() else {
            return false;
        };
        let first = *first.get_or_insert(total);
        if drained && streak >= STREAK && total >= first + STREAK {
            return true;
        }
        if began.elapsed() > REST {
            println!("rest: none within {REST:?}: spool {ends:?}");
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The names of the files under `data`, each relative to `data`.
fn names_under(data: &Path) -> BTreeSet<String> {
    let mut found = Vec::new();
    support::files_under(data, &mut found);
    let relative = |path: &PathBuf| {
        path.strip_prefix(data)
            .unwrap_or(path)
            .display()
            .to_string()
    };
    found.iter().map(relative).collect()
}

/// `bind_one` appends one arrival under `id` to the stopped root's spool and binds it through a take-in of a
/// worker of the case, so the root holds a `Pending` task for it. It returns the task's id.
fn bind_one(root: &Path, data: &Path, id: &str, body: usize) -> String {
    let spool = IntakeSpool::open(&data.join(SPOOL)).expect("the case's spool handle");
    let appended = spool.append(&support::source(), &arrival(id, body));
    appended.expect("the append returns");
    drop(spool);
    let opened = tod::load::set_up(root, &tod::load::host_clock()).ok();
    let opened = opened.expect("the standing root opens");
    let fixed = Fixed::default();
    let entropy = Arc::new(OsEntropy::system().expect("the random device opens"));
    let ports = wire::service_ports(&opened, &fixed, Arc::new(OsClock::system()), entropy);
    let sources = vec![support::source()];
    let worker = Worker::new(ports, fixed.runner.clone(), sources, LIMITS);
    let mut worker = worker.expect("a worker of the case");
    for _ in 0..64 {
        let _ = worker.take_in();
        let events = support::events(&*opened.records);
        let held = events
            .iter()
            .find(|event| event.delivery_id.key().as_str() == id);
        if let Some(task) = held.and_then(|event| event.task) {
            return task.to_string();
        }
    }
    panic!("no take-in bound a task for {id}");
}

struct Run {
    name: &'static str,
    role: &'static str,
    case: Case,
    layout: Layout,
    data: PathBuf,
    live: Option<Live>,
    spool: IntakeSpool,
    ids: Vec<String>,
    cancelled: BTreeSet<String>,
    classes: BTreeMap<String, (usize, u128, u128)>,
    lengths: BTreeMap<&'static str, Vec<u128>>,
    left: BTreeMap<String, usize>,
    links: BTreeMap<String, usize>,
    starts: usize,
    words: usize,
}

impl Run {
    fn new(name: &'static str) -> Self {
        Self::with(name, UP)
    }

    fn with(name: &'static str, role: &'static str) -> Self {
        let case = Case::new(name);
        let layout = case.layout();
        let data = layout.data().to_path_buf();
        let live = Live::start(case.root(), role);
        let live = live.unwrap_or_else(|stopped| panic!("the first start: {}", stopped.why));
        gate(&layout, &live);
        let spool = IntakeSpool::open(&data.join(SPOOL)).expect("the case's spool handle");
        Self {
            name,
            role,
            case,
            layout,
            data,
            live: Some(live),
            spool,
            ids: Vec::new(),
            cancelled: BTreeSet::new(),
            classes: BTreeMap::new(),
            lengths: BTreeMap::new(),
            left: BTreeMap::new(),
            links: BTreeMap::new(),
            starts: 1,
            words: 0,
        }
    }

    /// `whole` runs `word` on the stopped root to its own end, requires status 0 with an empty standard error
    /// and keeps the command's length.
    fn whole(&mut self, word: &'static str, id: Option<&str>) -> Said {
        let said = say(word, &self.data, id);
        assert_eq!(
            (said.code, said.err.as_str()),
            (0, ""),
            "tod {word} on the stopped root, standard output {:?}",
            said.out
        );
        let lengths = self.lengths.entry(word).or_default();
        lengths.push(said.took.as_micros());
        said
    }

    fn feed(&mut self, tag: &str, count: usize) {
        for nth in 1..=count {
            let id = format!("{tag}-{nth:03}");
            let appended = self
                .spool
                .append(&support::source(), &arrival(&id, knob(BODY)));
            appended.expect("the append returns");
            self.ids.push(id);
        }
    }

    /// `stop` sends the stop signal to the running service and waits for the end of its process.
    fn stop(&mut self, round: usize) {
        use std::os::unix::process::ExitStatusExt;

        let live = self.live.take().expect("a running service");
        let ran = live.term();
        assert_eq!(
            ran.status.signal(),
            Some(support::SIGTERM),
            "round {round}: the service's end: {}",
            ran.status
        );
    }

    /// `start` requires the start line of the first try and the health line of a started service.
    fn start(&mut self, round: usize) {
        let live = Live::start(self.case.root(), self.role);
        let live =
            live.unwrap_or_else(|stopped| panic!("round {round}: the start: {}", stopped.why));
        gate(&self.layout, &live);
        self.live = Some(live);
        self.starts += 1;
    }

    fn tally(&mut self, class: String, delay: Duration) {
        let micros = delay.as_micros();
        let entry = self.classes.entry(class).or_insert((0, micros, micros));
        *entry = (entry.0 + 1, entry.1.min(micros), entry.2.max(micros));
        self.words += 1;
    }
}

impl Run {
    /// `settle` lifts a standing pause, then starts the service until every task has ended, and requires each
    /// arrival of the case as one handled event and each task `Done` or `Cancelled` as the rounds read it.
    fn settle(mut self) {
        if self.live.is_some() {
            self.stop(0);
        }
        if root_rows(&self.data).paused_at.is_some() {
            self.whole("resume", None);
        }
        if knob(REMOVE_PRIVATE) > 0 {
            self.remove_private();
        }
        let began = Instant::now();
        loop {
            let live = Live::start(self.case.root(), self.role);
            let mut live = live.unwrap_or_else(|stopped| panic!("{}", stopped.why));
            let rested = rest(&mut live, &self.data);
            let ran = live.stop();
            assert!(
                rested && ran.status.code() == Some(0),
                "the last service: rested={rested} {}",
                ran.status
            );
            let rows = rows(&self.data, &self.ids, &self.cancelled);
            if rows.open == 0 || began.elapsed() > SETTLE {
                let name = self.name;
                println!(
                    "settle: case={name} settle_ms={}",
                    began.elapsed().as_millis()
                );
                self.show();
                assert!(rows.whole(self.ids.len()), "the rows: {rows:?}");
                break;
            }
            std::thread::sleep(Duration::from_secs(2));
        }
        self.case.finish();
    }
}

impl Run {
    /// Prints the lengths of the commands that ran to their own end, the names that ended commands left
    /// under the root, and the count and the delays of each class of ended command.
    fn show(&mut self) {
        let name = self.name;
        for (word, lengths) in &mut self.lengths {
            lengths.sort_unstable();
            let (count, median) = (lengths.len(), lengths[lengths.len() / 2]);
            let (first, last) = (lengths[0], lengths[count - 1]);
            println!(
                "length: case={name} word={word} count={count} min_us={first} \
                 median_us={median} max_us={last}"
            );
        }
        let names = names_under(&self.data);
        let private = names.iter().filter(|name| name.contains("/.new-"));
        let private: Vec<&String> = private.collect();
        let length =
            |name: &&String| std::fs::metadata(self.data.join(name)).map_or(0, |meta| meta.len());
        let bytes: u64 = private.iter().map(length).sum();
        println!(
            "private: case={name} names_under_the_root={} private_names={} private_bytes={bytes}",
            names.len(),
            private.len()
        );
        for (left, count) in &self.left {
            println!("left: case={name} name={left} count={count}");
        }
        for (class, count) in &self.links {
            println!("links: case={name} {class} count={count}");
        }
        let root = root_rows(&self.data);
        println!(
            "notes: case={name} pause={} stale={} other={}",
            root.pause_notes, root.stale_notes, root.other_notes
        );
        for (class, (count, first, last)) in &self.classes {
            println!("class: case={name} {class} count={count} delay_us={first}..{last}");
        }
        println!(
            "run: case={name} words={} starts={} arrivals={} cancelled={}",
            self.words,
            self.starts,
            self.ids.len(),
            self.cancelled.len()
        );
    }
}

const MIN_US: (&str, usize) = ("TOD_ENDED_MIN_US", 0);

struct Round {
    nth: usize,
    name: &'static str,
    signal: i32,
    delay: Duration,
}

/// A process that ignores a signal hands that on to each command it starts, which then runs to its own end.
fn ignored(signal: i32) -> bool {
    let status = std::fs::read_to_string("/proc/self/status").expect("the process's status reads");
    let line = status.lines().find_map(|line| line.strip_prefix("SigIgn:"));
    let mask = u64::from_str_radix(line.expect("the ignored set").trim(), 16);
    mask.expect("a mask") & (1 << (signal - 1)) != 0
}

/// The rounds of a sweep: at each delay one round for each signal of `SIGNALS` that this process does not
/// ignore.
fn plan() -> Vec<Round> {
    let (first, last, step) = (knob(MIN_US), knob(MAX_US), knob(STEP_US).max(1));
    let sent = SIGNALS.iter().filter(|(_, signal)| !ignored(*signal));
    let sent: Vec<(&'static str, i32)> = sent.copied().collect();
    let mut rounds = Vec::new();
    for delay in (first..=last).step_by(step) {
        for (name, signal) in &sent {
            rounds.push(Round {
                nth: rounds.len() + 1,
                name,
                signal: *signal,
                delay: Duration::from_micros(delay as u64),
            });
        }
    }
    let names: Vec<&str> = sent.iter().map(|(name, _)| *name).collect();
    println!(
        "set: rounds={} delay_us={first}..{last} step_us={step} per={} signals={}",
        rounds.len(),
        knob(PER),
        names.join(",")
    );
    rounds
}

impl Run {
    /// One round behind the stop of the service. `word` runs on the stopped root and takes the round's signal
    /// at the round's delay. An odd round then reads the root by `tod status` and the store's rows and starts
    /// the service; an even round starts the service first, stops it and reads then. `judge` names the
    /// command's effect from the rows before and after it.
    fn ended_round(
        &mut self,
        round: &Round,
        word: &'static str,
        id: Option<&str>,
        judge: impl Fn(&Root, &Root, bool) -> &'static str,
    ) -> &'static str {
        let nth = round.nth;
        let before = root_rows(&self.data);
        let names = names_under(&self.data);
        let ended = end_word(word, &self.data, id, round.signal, round.delay);
        for name in names_under(&self.data).difference(&names) {
            *self.left.entry(name.clone()).or_default() += 1;
        }
        self.count_links();
        let start_first = nth.is_multiple_of(2);
        if start_first {
            self.start(nth);
            self.stop(nth);
        }
        let status = self.whole("status", None);
        let after = root_rows(&self.data);
        assert_eq!(
            field(&status.out, "paused=") == "yes",
            after.paused_at.is_some(),
            "round {nth}: tod status and the scope's row"
        );
        assert_eq!(after.notes_without_text, 0, "round {nth}: a note's text");
        let effect = judge(&before, &after, start_first);
        let end = match (ended.signal, ended.code) {
            (Some(signal), _) if signal == round.signal => "signal",
            (None, Some(0)) => "status-0",
            other => panic!("round {nth}: tod {word} ended {other:?}: {:?}", ended.err),
        };
        let printed = !ended.out.is_empty();
        assert_eq!(ended.err, "", "round {nth}: standard error");
        assert!(
            !printed || ended.out.ends_with('\n'),
            "round {nth}: a whole line"
        );
        assert!(
            end == "signal" || printed,
            "round {nth}: a command that ended prints"
        );
        assert!(
            !printed || effect != "absent",
            "round {nth}: tod {word} printed {:?} and left no effect",
            ended.out
        );
        assert!(
            !matches!(effect, "part" | "changed"),
            "round {nth}: tod {word} left {effect}: {before:?} to {after:?}"
        );
        let (name, signal, delay) = (self.name, round.name, round.delay.as_micros());
        let first = if start_first { "start" } else { "status" };
        println!(
            "ended: case={name} round={nth} word={word} signal={signal} delay_us={delay} end={end} \
             printed={printed} effect={effect} first={first} took_us={}",
            ended.took.as_micros()
        );
        let class = format!(
            "word={word} signal={signal} end={end} printed={printed} effect={effect} first={first}"
        );
        self.tally(class, round.delay);
        self.start(nth);
        effect
    }
}

fn same_pause_and_notes(before: &Root, after: &Root) -> bool {
    let notes = |root: &Root| (root.pause_notes, root.stale_notes, root.other_notes);
    before.paused_at == after.paused_at && notes(before) == notes(after)
}

#[test]
fn tod_status_ended_by_a_signal_on_a_stopped_root_changes_no_row_and_each_start_is_good() {
    let mut run = Run::new("ended-status");
    for round in plan() {
        run.feed(&format!("status-{:05}", round.nth), knob(PER));
        run.stop(round.nth);
        let effect = run.ended_round(&round, "status", None, |before, after, start_first| {
            let same = if start_first {
                same_pause_and_notes(before, after)
            } else {
                before == after
            };
            if same { "none" } else { "changed" }
        });
        assert_eq!(effect, "none");
    }
    run.settle();
}

const REMOVE_PRIVATE: (&str, usize) = ("TOD_ENDED_REMOVE_PRIVATE", 0);

impl Run {
    fn count_links(&mut self) {
        use std::os::unix::fs::MetadataExt;

        for name in names_under(&self.data) {
            if !name.starts_with("blobs/") || !name.ends_with(".db") {
                continue;
            }
            let found = std::fs::symlink_metadata(self.data.join(&name));
            let links = found.map_or(0, |found| found.nlink());
            let kind = if name.contains("/.new-") {
                "private"
            } else {
                "published"
            };
            let class = format!("{kind} links={links}");
            *self.links.entry(class).or_default() += 1;
        }
    }

    fn remove_private(&mut self) {
        let names = names_under(&self.data);
        let private = names.iter().filter(|name| name.contains("/.new-"));
        let mut removed = 0;
        for name in private {
            std::fs::remove_file(self.data.join(name)).expect("a private name is removed");
            removed += 1;
        }
        println!("removed: case={} private_names={removed}", self.name);
        self.whole("status", None);
        self.whole("pause", None);
        let paused = root_rows(&self.data).paused_at.is_some();
        assert!(paused, "a pause behind the removal stands");
        self.whole("resume", None);
    }
}

const PAUSED_ONCE: (&str, usize) = ("TOD_ENDED_PAUSED_ONCE", 0);

#[test]
fn tod_pause_ended_by_a_signal_on_a_stopped_root_stands_whole_or_not_at_all() {
    let mut run = Run::new("ended-pause");
    if knob(PAUSED_ONCE) > 0 {
        run.stop(0);
        run.whole("pause", None);
        run.whole("resume", None);
        run.start(0);
    }
    println!("set: case=ended-pause paused_once={}", knob(PAUSED_ONCE));
    let mut whole = 0;
    for round in plan() {
        run.feed(&format!("pause-{:05}", round.nth), knob(PER));
        run.stop(round.nth);
        if root_rows(&run.data).paused_at.is_some() {
            run.whole("resume", None);
        }
        let effect = run.ended_round(&round, "pause", None, |before, after, start_first| {
            let tasks = start_first || before.tasks == after.tasks;
            let other = before.stale_notes <= after.stale_notes
                && before.other_notes <= after.other_notes
                && after.stale_notes + after.other_notes
                    <= before.stale_notes + before.other_notes + 2;
            let stands = after.paused_at.is_some();
            if stands && after.pause_notes == before.pause_notes + 1 && tasks && other {
                "whole"
            } else if !stands && after.pause_notes == before.pause_notes && tasks && other {
                "absent"
            } else {
                "part"
            }
        });
        whole += usize::from(effect == "whole");
    }
    println!("run: case=ended-pause whole={whole}");
    run.settle();
}

#[test]
fn tod_resume_ended_by_a_signal_on_a_stopped_root_lifts_the_pause_or_leaves_it_as_it_stood() {
    let mut run = Run::new("ended-resume");
    let mut whole = 0;
    for round in plan() {
        run.feed(&format!("resume-{:05}", round.nth), knob(PER));
        run.stop(round.nth);
        if root_rows(&run.data).paused_at.is_none() {
            run.whole("pause", None);
        }
        let effect = run.ended_round(&round, "resume", None, |before, after, start_first| {
            let tasks = start_first || before.tasks == after.tasks;
            let notes = before.pause_notes == after.pause_notes
                && (before.stale_notes, before.other_notes)
                    == (after.stale_notes, after.other_notes);
            if after.paused_at.is_none() && tasks && notes {
                "whole"
            } else if after.paused_at == before.paused_at && tasks && notes {
                "absent"
            } else {
                "part"
            }
        });
        whole += usize::from(effect == "whole");
    }
    println!("run: case=ended-resume whole={whole}");
    run.settle();
}

#[test]
fn tod_cancel_ended_by_a_signal_on_a_stopped_root_cancels_the_task_or_leaves_it_as_it_stood() {
    let mut run = Run::new("ended-cancel");
    for round in plan() {
        let nth = round.nth;
        run.feed(&format!("cancel-{nth:05}"), knob(PER));
        run.stop(nth);
        let held = format!("held-{nth:05}");
        let task = bind_one(run.case.root(), &run.data, &held, knob(BODY));
        run.ids.push(held);
        let target = task.clone();
        let judge = move |before: &Root, after: &Root, start_first: bool| {
            let (was, is) = (before.tasks.get(&target), after.tasks.get(&target));
            let (Some(was), Some(is)) = (was, is) else {
                return "part";
            };
            let others = |root: &Root| {
                let mut tasks = root.tasks.clone();
                tasks.remove(&target);
                (tasks, root.paused_at, root.pause_notes, root.stale_notes)
            };
            let rest = start_first || others(before) == others(after);
            let pending = *was == (TaskState::Pending, was.1, false);
            if !pending || !rest {
                "part"
            } else if *is == (TaskState::Cancelled, was.1 + 1, false) {
                "whole"
            } else if is == was || (start_first && is.0 != TaskState::Cancelled) {
                "absent"
            } else {
                "part"
            }
        };
        let effect = run.ended_round(&round, "cancel", Some(&task), judge);
        if effect == "whole" {
            run.stop(nth);
            let again = run.whole("cancel", Some(&task));
            assert_eq!(again.out, format!("task id={task} state=cancelled\n"));
            run.cancelled.insert(task);
            run.start(nth);
        }
    }
    run.settle();
}

const ONSETS: (&str, usize) = ("TOD_ENDED_ONSETS", 1);

const PAST_THE_BOUND: Duration = Duration::from_millis(500);

/// A stopped root reads `stale` once its last good check is older than the staleness bound, and the first
/// `tod status` behind that onset records the alert's note. Each onset of this case takes the sweep's signals
/// in rising order of delay until one command has recorded the note.
#[test]
fn tod_status_ended_by_a_signal_records_the_stale_alert_whole_or_not_at_all() {
    let mut run = Run::new("ended-stale");
    let bound = Duration::from_millis(tod::serve::setup::STALE_AFTER_MS);
    for onset in 1..=knob(ONSETS) {
        run.feed(&format!("stale-{onset:03}"), knob(PER));
        let live = run.live.as_mut().expect("a running service");
        assert!(
            rest(live, &run.data),
            "onset {onset}: the root comes to rest"
        );
        run.stop(onset);
        let shown = run.whole("status", None);
        let age = field(&shown.out, "last_good_check_age_ms=").parse().ok();
        let age = Duration::from_millis(age.expect("the age of the last good check"));
        std::thread::sleep(bound.saturating_sub(age) + PAST_THE_BOUND);
        let before = root_rows(&run.data);
        let mut landed = None;
        for round in plan() {
            let ended = end_word("status", &run.data, None, round.signal, round.delay);
            let after = root_rows(&run.data);
            let mut with_note = before.clone();
            with_note.stale_notes += 1;
            let effect = if after == before {
                "absent"
            } else if after == with_note {
                "whole"
            } else {
                panic!("onset {onset}: {before:?} to {after:?}");
            };
            let printed = !ended.out.is_empty();
            assert!(
                effect == "whole" || !printed,
                "onset {onset}: {:?}",
                ended.out
            );
            let end = if ended.signal.is_some() {
                "signal"
            } else {
                "status-0"
            };
            let (signal, delay) = (round.name, round.delay.as_micros());
            println!(
                "ended: case=ended-stale onset={onset} word=status signal={signal} delay_us={delay} \
                 end={end} printed={printed} effect={effect} took_us={}",
                ended.took.as_micros()
            );
            let class = format!(
                "word=status signal={signal} end={end} printed={printed} effect={effect} first=rows"
            );
            run.tally(class, round.delay);
            if effect == "whole" {
                landed = Some(delay);
                break;
            }
        }
        let shown = run.whole("status", None);
        let alert = shown
            .out
            .lines()
            .find(|line| line.starts_with("alert kind=stale "));
        let alert =
            alert.unwrap_or_else(|| panic!("onset {onset}: no stale alert: {:?}", shown.out));
        assert_eq!(field(alert, "recorded="), "yes", "onset {onset}: {alert}");
        let after = root_rows(&run.data);
        assert_eq!(
            (after.stale_notes, after.notes_without_text),
            (before.stale_notes + 1, 0),
            "onset {onset}: one note of the onset"
        );
        println!("onset: case=ended-stale onset={onset} landed_at_us={landed:?} line=[{alert}]");
        run.start(onset);
    }
    run.settle();
}

const STOPS: (&str, usize) = ("TOD_ENDED_STOPS", 6);

const BURST: (&str, usize) = ("TOD_ENDED_BURST", 30);

const LOW: (&str, usize) = ("TOD_ENDED_LOW", 15);

const LEAD_MS: (&str, usize) = ("TOD_ENDED_LEAD_MS", 100);

const SPREAD_US: (&str, usize) = ("TOD_ENDED_SPREAD_US", 300_000);

/// Each round keeps work ahead of the service, waits a delay that rises evenly over `SPREAD_US` behind
/// `LEAD_MS`, and sends the stop signal. The task rows of the stopped root then show a claim with no finish as
/// a `Running` task. A stop counts as one in a drain where the stopped process had ended a run and the root
/// holds a `Pending` task or a new `Running` one.
#[test]
fn a_stop_signal_spread_over_a_drain_leaves_at_most_one_task_claimed_and_later_starts_end_it() {
    let mut run = Run::new("ended-stood");
    let stops = knob(STOPS);
    let (lead, spread) = (knob(LEAD_MS) as u64, knob(SPREAD_US));
    println!("set: case=ended-stood stops={stops} lead_ms={lead} spread_us={spread}");
    let mut seen: BTreeSet<(String, u64)> = BTreeSet::new();
    let (mut in_a_drain, mut stood, mut outside, mut open) = (0, 0, 0, 0);
    for nth in 1..=stops {
        if open < knob(LOW) {
            run.feed(&format!("stood-{nth:05}"), knob(BURST));
        }
        let delay = Duration::from_micros((spread * (nth - 1) / stops) as u64);
        std::thread::sleep(Duration::from_millis(lead) + delay);
        let live = run.live.as_mut().expect("a running service");
        let ended = live.streak().map(|(_, _, ended)| ended);
        run.stop(nth);
        let root = root_rows(&run.data);
        let count = |state: TaskState| root.tasks.values().filter(|row| row.0 == state).count();
        let (pending, done) = (count(TaskState::Pending), count(TaskState::Done));
        let running = root
            .tasks
            .iter()
            .filter(|(_, row)| row.0 == TaskState::Running);
        let running: BTreeSet<(String, u64)> =
            running.map(|(id, row)| (id.clone(), row.1)).collect();
        let new = running.difference(&seen).count();
        assert!(new <= 1, "stop {nth}: {new} new claims with no finish");
        open = run.ids.len() - done - running.len();
        let worked = ended.is_some_and(|ended| ended > 0);
        let draining = worked && (pending > 0 || new > 0);
        in_a_drain += usize::from(draining);
        stood += if draining { new } else { 0 };
        outside += usize::from(!draining);
        println!(
            "stop: case=ended-stood nth={nth} delay_us={} ended_runs={ended:?} pending={pending} \
             running={} new={new} open={open} in_a_drain={draining}",
            delay.as_micros(),
            running.len()
        );
        seen.extend(running);
        run.start(nth);
    }
    println!(
        "run: case=ended-stood stops={stops} in_a_drain={in_a_drain} stood={stood} \
         outside_a_drain={outside}"
    );
    run.settle();
}

const WAITS: (&str, usize) = ("TOD_ENDED_WAITS", 1);

const KEEP_PARTS: (&str, usize) = ("TOD_ENDED_KEEP_PARTS", 0);

const WAIT_MS: (&str, usize) = ("TOD_ENDED_WAIT_MS", 600_000);

static DRAWS: AtomicU64 = AtomicU64::new(1);

/// The peer of the parking role. A task's first run registers `waits` waits on completion events and parks;
/// a run that finds a wait of the task or a woken task finishes.
struct ParkingPeer {
    waits: usize,
    wait_ms: u64,
}

impl ScriptedPeer for ParkingPeer {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        let Some(reply) = reply else {
            return PeerMove::Ask(RunRequest::WakeContext);
        };
        let RunReply::WakeContext(context) = reply else {
            return PeerMove::Exit;
        };
        let handled = context.pending_events.clone();
        let step = if context.waits.is_empty() && !context.task.woken {
            let now = tod::load::host_clock()();
            let deadline = Timestamp::from_millis(now.as_millis() + self.wait_ms);
            let wait = |_| {
                let draw = u128::from(DRAWS.fetch_add(1, Ordering::SeqCst));
                let draw = (u128::from(std::process::id()) << 64) | draw;
                let id = CorrelationId::mint(now, draw).expect("an id inside the range");
                WaitRequest::new(id, Trigger::CompletionEvent, deadline, CancelRule::WithTask)
            };
            let waits = (0..self.waits).map(wait).collect();
            Step::new(handled, waits, Vec::new(), StepEnd::Park)
        } else {
            Step::new(handled, Vec::new(), Vec::new(), StepEnd::Finish)
        };
        PeerMove::Ask(RunRequest::CommitStep(step))
    }
}

/// The service's loop over `root` with `ParkingPeer` as the peer of each run. It writes the health line of a
/// started service and prints `PARKING` where `tod::serve::entry` prints its start line.
fn parking_entry(words: Vec<OsString>, root: &Path, host: Host, tls: tod::serve::Tls) -> u8 {
    let args = tod::serve::args::parse(words).expect("the deployment's line");
    let wired = wire::wire(&args, root, &host.store_clock, &host.stops, tls, host.fns);
    let wired = wired.expect("the root wires");
    let (faults, mut health) = (Faults::of(&wired.opened), wired.health);
    let ports = wire::service_ports(&wired.opened, &wired.fixed, wired.clock, wired.entropy);
    let runner = InMemoryRunner::default();
    let (waits, wait_ms) = (knob(WAITS), knob(WAIT_MS) as u64);
    runner.on_submit(Box::new(move |_| Box::new(ParkingPeer { waits, wait_ms })));
    let stepper = Stepper::new(ports, Arc::new(runner)).expect("a stepper over the runner");
    let gate = Status::Unhealthy(Reason::Gate);
    health.write(gate).expect("the settled line is written");
    println!("{PARKING}");
    tod::serve::run::run(stepper, &faults, host.wait, &host.stops, &mut health)
}

/// The state of `task` and the counts of its open and its cancelled waits.
fn waits_of(data: &Path, task: &str) -> (Option<TaskState>, usize, usize) {
    let opened = stores::open_on(data, tod::load::host_clock()).expect("the stores open");
    let tasks = support::tasks(&opened.records);
    let state = tasks.iter().find(|held| held.id.to_string() == task);
    let (mut open, mut cancelled) = (0, 0);
    for row in support::rows(&opened.records, RecordKind::Wait) {
        let Record::Wait(wait) = row else {
            continue;
        };
        if wait.task.to_string() == task {
            open += usize::from(wait.state == WaitState::Open);
            cancelled += usize::from(wait.state == WaitState::Cancelled);
        }
    }
    (state.map(|held| held.state), open, cancelled)
}

/// The count of the waits of `task` that read `TimedOut`.
fn timed_out_waits(data: &Path, task: &str) -> usize {
    let opened = stores::open_on(data, tod::load::host_clock()).expect("the stores open");
    let waits = support::rows(&opened.records, RecordKind::Wait);
    let timed_out = |row: &&Record| match row {
        Record::Wait(wait) => wait.task.to_string() == task && wait.state == WaitState::TimedOut,
        _ => false,
    };
    waits.iter().filter(timed_out).count()
}

const COMPLETIONS: (&str, usize) = ("TOD_ENDED_COMPLETIONS", 0);

/// The correlation ids of the waits of `task`.
fn wait_ids(data: &Path, task: &str) -> Vec<CorrelationId> {
    let opened = stores::open_on(data, tod::load::host_clock()).expect("the stores open");
    let waits = support::rows(&opened.records, RecordKind::Wait);
    let of_task = |row: &Record| match row {
        Record::Wait(wait) if wait.task.to_string() == task => Some(wait.correlation_id),
        _ => None,
    };
    waits.iter().filter_map(of_task).collect()
}

/// The state of `task`, the states of its waits, and the status of the event delivered under `key` with
/// whether that event is bound to `task`.
fn completion_row(data: &Path, task: &str, key: &str) -> String {
    let opened = stores::open_on(data, tod::load::host_clock()).expect("the stores open");
    let tasks = support::tasks(&opened.records);
    let state = tasks.iter().find(|held| held.id.to_string() == task);
    let state = state.map(|held| held.state);
    let waits = support::rows(&opened.records, RecordKind::Wait);
    let of_task = |row: &Record| match row {
        Record::Wait(wait) if wait.task.to_string() == task => Some(wait.state),
        _ => None,
    };
    let waits: Vec<WaitState> = waits.iter().filter_map(of_task).collect();
    let events = support::events(&opened.records);
    let event = events
        .iter()
        .find(|event| event.delivery_id.key().as_str() == key);
    let bound = |event: &tod_core::records::Event| {
        let to_task = event.task.is_some_and(|id| id.to_string() == task);
        (event.status, to_task)
    };
    format!(
        "task={state:?} waits={waits:?} event_and_bound_to_the_task={:?}",
        event.map(bound)
    )
}

/// A task that waits holds its waits, and `tod cancel` commits the task's cancel and then the cancel of its
/// waits. Each round ends the command on one waiting task. A round that finds the task `Cancelled` with an open
/// wait starts and stops the service over it, says the command again and requires every wait cancelled.
#[test]
fn tod_cancel_ended_by_a_signal_on_a_task_that_waits_is_finished_by_the_command_said_again() {
    let rounds = plan();
    let waits = knob(WAITS);
    let mut run = Run::with("ended-parked", PARK);
    println!("set: case=ended-parked waits={waits}");
    for round in &rounds {
        run.feed(&format!("parked-{:05}", round.nth), 1);
    }
    let live = run.live.as_mut().expect("a running service");
    assert!(rest(live, &run.data), "the root comes to rest");
    run.stop(0);
    let root = root_rows(&run.data);
    let waiting = root
        .tasks
        .iter()
        .filter(|(_, row)| row.0 == TaskState::Waiting);
    let waiting: Vec<String> = waiting.map(|(id, _)| id.clone()).collect();
    assert_eq!(waiting.len(), rounds.len(), "one waiting task an arrival");
    let (mut parts, mut kept, mut wholes) = (0, Vec::new(), Vec::new());
    let parked = Instant::now();
    for (round, task) in rounds.iter().zip(&waiting) {
        let nth = round.nth;
        let ended = end_word("cancel", &run.data, Some(task), round.signal, round.delay);
        run.whole("status", None);
        let found = waits_of(&run.data, task);
        let effect = match found {
            (Some(TaskState::Waiting), open, 0) if open == waits => "absent",
            (Some(TaskState::Cancelled), 0, cancelled) if cancelled == waits => "whole",
            (Some(TaskState::Cancelled), _, _) => "part",
            other => panic!("round {nth}: the task and its waits read {other:?}"),
        };
        let printed = !ended.out.is_empty();
        assert!(
            !printed || effect == "whole",
            "round {nth}: {:?}",
            ended.out
        );
        let end = if ended.signal.is_some() {
            "signal"
        } else {
            "status-0"
        };
        let (signal, delay) = (round.name, round.delay.as_micros());
        println!(
            "ended: case=ended-parked round={nth} word=cancel signal={signal} delay_us={delay} end={end} \
             printed={printed} effect={effect} open_waits={} cancelled_waits={} took_us={}",
            found.1,
            found.2,
            ended.took.as_micros()
        );
        let class = format!(
            "word=cancel signal={signal} end={end} printed={printed} effect={effect} first=status"
        );
        run.tally(class, round.delay);
        parts += usize::from(effect == "part");
        if effect == "whole" {
            wholes.push(task.clone());
        }
        run.start(nth);
        run.stop(nth);
        if effect == "part" && knob(KEEP_PARTS) > 0 {
            kept.push(task.clone());
        } else if effect == "part" {
            let stood = waits_of(&run.data, task);
            println!("part: case=ended-parked round={nth} behind_a_start={stood:?}");
            let again = run.whole("cancel", Some(task));
            assert_eq!(again.out, format!("task id={task} state=cancelled\n"));
            let whole = (Some(TaskState::Cancelled), 0, waits);
            assert_eq!(waits_of(&run.data, task), whole, "round {nth}");
        }
    }
    if knob(COMPLETIONS) > 0 {
        let mut sent = Vec::new();
        for (kind, tasks) in [("part", &kept), ("whole", &wholes)] {
            for (nth, task) in tasks.iter().take(knob(COMPLETIONS)).enumerate() {
                for (place, id) in wait_ids(&run.data, task).into_iter().enumerate() {
                    let key = format!("done-{kind}-{nth:05}-{place}");
                    let arrival = arrival(&key, knob(BODY)).with_correlation_id(id);
                    let appended = run.spool.append(&support::source(), &arrival);
                    appended.expect("the append returns");
                    run.ids.push(key.clone());
                    sent.push((kind, task.clone(), key));
                }
            }
        }
        run.start(0);
        let live = run.live.as_mut().expect("a running service");
        assert!(rest(live, &run.data), "the root comes to rest");
        run.stop(0);
        for (kind, task, key) in &sent {
            let row = completion_row(&run.data, task, key);
            println!("completion: case=ended-parked kind={kind} {row}");
            let settled = if *kind == "part" {
                "Completed"
            } else {
                "Cancelled"
            };
            let waits = vec![settled; waits].join(", ");
            let expected = format!(
                "task=Some(Cancelled) waits=[{waits}] \
                 event_and_bound_to_the_task=Some((Handled, true))"
            );
            assert_eq!(row, expected, "the completion {key} of a {kind} cancel");
        }
        kept.clear();
    }
    if !kept.is_empty() {
        let deadline = Duration::from_millis(knob(WAIT_MS) as u64) + Duration::from_secs(3);
        run.start(0);
        std::thread::sleep(deadline.saturating_sub(parked.elapsed()));
        let live = run.live.as_mut().expect("a running service");
        assert!(rest(live, &run.data), "the root comes to rest");
        run.stop(0);
        for task in &kept {
            let found = waits_of(&run.data, task);
            let timed_out = timed_out_waits(&run.data, task);
            println!(
                "kept: case=ended-parked task_and_open_and_cancelled_waits={found:?} \
                 timed_out_waits={timed_out}"
            );
            assert_eq!(timed_out, waits, "a kept part's waits");
            assert_eq!(found, (Some(TaskState::Cancelled), 0, 0), "a kept part");
        }
        let root = root_rows(&run.data);
        let states = root.tasks.values().map(|row| format!("{:?}", row.0));
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for state in states {
            *counts.entry(state).or_default() += 1;
        }
        println!(
            "kept: case=ended-parked parts_kept={} tasks={counts:?}",
            kept.len()
        );
    }
    println!("run: case=ended-parked parts={parts}");
    run.show();
    let opened = stores::open_on(&run.data, tod::load::host_clock()).expect("the stores open");
    let events = support::events(&opened.records);
    let handled = |event: &&tod_core::records::Event| event.status == EventStatus::Handled;
    let keys: BTreeSet<&str> = events
        .iter()
        .map(|event| event.delivery_id.key().as_str())
        .collect();
    assert_eq!(
        (
            events.len(),
            events.iter().filter(handled).count(),
            keys.len()
        ),
        (run.ids.len(), run.ids.len(), run.ids.len()),
        "each arrival is one handled event"
    );
    drop(opened);
    run.case.finish();
}
