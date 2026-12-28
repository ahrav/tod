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
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tod::serve::Host;
use tod::serve::layout::{Layout, SPOOL};
use tod::serve::run::{LIMITS, Stepped, Wait, Woke};
use tod::serve::stop::Stop;
use tod::serve::wire::{self, Fixed};
use tod::stores;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{Record, RecordKind};
use tod_core::records::{
    AlertKind, ContentHash, DeliveryKey, EventKind, EventStatus, ScopeId, TaskState,
};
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
    let Some((_, words)) = support::role() else {
        return;
    };
    let root = std::env::current_dir().expect("the child's working directory");
    let client = std::env::var_os(CLIENT).expect("the parent names the client");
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
    let stop_asked = tod_host_os::signals::on_stop(|| {});
    let host = Host {
        store_clock: tod::load::host_clock(),
        wait,
        wake: Arc::new(|| {}),
        stop_asked: Arc::new(stop_asked.expect("the stop signals are caught")),
        stops,
        on_launch: Arc::new(|launch| launch),
        fns: tod::serve::host::HostFns::system(),
        read_deadline: tod::serve::READ_DEADLINE,
        read_wait: Box::new(tod_reference_reader::Ended::within),
    };
    let names = support::references();
    let status = tod::serve::entry(
        words,
        &root,
        host,
        names,
        Path::new(&client),
        Default::default(),
    );
    let steps = steps.lock().expect("the steps");
    let counts = steps.counts.iter();
    let counts: Vec<String> = counts
        .map(|(name, count)| format!("{name}={count}"))
        .collect();
    println!("steps total={} {}", steps.total, counts.join(" "));
    std::process::exit(i32::from(status));
}

const CLIENT: &str = "TOD_ENDED_CLIENT";

static CALLERS: Mutex<BTreeMap<PathBuf, Arc<rustls::ClientConfig>>> = Mutex::new(BTreeMap::new());

const CALL: Duration = Duration::from_secs(5);

fn call(root: &Path, at: SocketAddr, request: &[u8]) -> Result<(u16, Vec<u8>), String> {
    let caller = CALLERS.lock().expect("the callers").get(root).cloned();
    let caller = caller.ok_or_else(|| "no caller for the root".to_owned())?;
    let told = |what: &str, error: &std::io::Error| format!("{what} {:?}", error.kind());
    let name = rustls::pki_types::ServerName::try_from("localhost");
    let name = name.map_err(|error| error.to_string())?;
    let tls = rustls::ClientConnection::new(caller, name);
    let tls = tls.map_err(|error| format!("client {error}"))?;
    let socket = TcpStream::connect_timeout(&at, CALL);
    let socket = socket.map_err(|error| told("connect", &error))?;
    let bounded = socket.set_read_timeout(Some(CALL));
    let bounded = bounded.and_then(|()| socket.set_write_timeout(Some(CALL)));
    bounded.map_err(|error| told("bound", &error))?;
    let mut stream = rustls::StreamOwned::new(tls, socket);
    while stream.conn.is_handshaking() {
        let shaken = stream.conn.complete_io(&mut stream.sock);
        shaken.map_err(|error| told("handshake", &error))?;
    }
    let written = stream.write_all(request).and_then(|()| stream.flush());
    written.map_err(|error| told("write", &error))?;
    let mut answer = Vec::new();
    let read = stream.read_to_end(&mut answer);
    if !answer.windows(4).any(|window| window == b"\r\n\r\n") {
        return Err(format!("read {read:?} bytes={}", answer.len()));
    }
    let (status, _, body) = support::parts(&answer);
    let code = status.split(' ').nth(1).and_then(|code| code.parse().ok());
    Ok((code.ok_or_else(|| format!("status {status}"))?, body))
}

const PRINCIPAL: &str = "walk-caller";

fn client_of(root: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let name = root.file_name().expect("a named root").to_string_lossy();
    let dir = root.with_file_name(format!("{name}.client"));
    let client = dir.join("client");
    if client.exists() {
        return client;
    }
    let text = dir.to_str().expect("a UTF-8 scratch path").to_owned();
    assert!(
        !text.contains(['\'', '"', '$', '`', '\\', ' ']),
        "the scratch path quotes plainly: {text}"
    );
    std::fs::create_dir_all(&dir).expect("the client's directory");
    let keys = support::keys();
    let caller = support::client(&keys, true);
    let mut callers = CALLERS.lock().expect("the callers");
    callers.insert(root.to_path_buf(), caller);
    drop(callers);
    let answers = [
        (support::KEY, "SecureString", &keys.key_pem),
        (support::CHAIN, "String", &keys.chain_pem),
        (support::ANCHOR, "String", &keys.front_pem),
    ];
    for (reference, kind, pem) in answers {
        let answer = support::answer(kind, pem);
        std::fs::write(dir.join(format!("answer-{reference}")), answer).expect("an answer");
    }
    let script =
        format!("#!/bin/sh\nfor name; do :; done\nexec /bin/cat \"{text}/answer-$name\"\n");
    std::fs::write(&client, script).expect("the made client");
    std::fs::set_permissions(&client, std::fs::Permissions::from_mode(0o700))
        .expect("the client runs");
    client
}

struct Live(Child, SocketAddr, PathBuf);

impl Live {
    fn start(root: &Path, role: &str) -> Result<Self, Stopped> {
        let mut command = support::rerun(CHILD, role, root, &support::LINE);
        command
            .env(CLIENT, client_of(root))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = Child::within(command, role, CHILD_DEADLINE);
        loop {
            let line = child.read_line(OUT, "")?;
            if let Some(at) = support::started(&line) {
                return Ok(Self(child, at, root.to_path_buf()));
            }
        }
    }

    fn post(&self, id: &str, body: usize) -> Result<u16, String> {
        let envelope = arrival(id, body).payload().to_vec();
        let head = format!(
            "POST /v1/intake HTTP/1.1\r\nHost: localhost\r\nx-tod-principal: {PRINCIPAL}\r\n\
             Content-Length: {}\r\n\r\n",
            envelope.len()
        );
        let request = [head.as_bytes(), &envelope].concat();
        call(&self.2, self.1, &request).map(|(code, _)| code)
    }

    fn word(&self, word: &str) -> Option<u64> {
        let body = format!(r#"{{"v":1,"command":"{word}"}}"#);
        let head = format!(
            "POST /v1/operator HTTP/1.1\r\nHost: localhost\r\nx-tod-principal: {PRINCIPAL}\r\n\
             Content-Length: {}\r\n\r\n",
            body.len()
        );
        let request = [head.as_bytes(), body.as_bytes()].concat();
        let (code, body) = call(&self.2, self.1, &request).ok()?;
        let read: serde_json::Value = serde_json::from_slice(&body).ok()?;
        (code == 200).then(|| read["exit"].as_u64())?
    }

    fn unread(&self) -> Option<u64> {
        let request = format!(
            "GET /v1/health HTTP/1.1\r\nHost: localhost\r\nx-tod-principal: {PRINCIPAL}\r\n\r\n"
        );
        let (code, body) = call(&self.2, self.1, request.as_bytes()).ok()?;
        let read: serde_json::Value = serde_json::from_slice(&body).ok()?;
        (code == 200).then(|| read["sources"][0]["unread"].as_u64())?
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
        ("healthy", "null", Some(u64::from(live.id()))),
        "the health file behind a start"
    );
}

fn rest(live: &mut Live, _data: &Path) -> bool {
    let began = Instant::now();
    let mut first = None;
    loop {
        let ends = live.unread();
        let drained = ends == Some(0);
        let Some((streak, total, _)) = live.streak() else {
            return false;
        };
        let first = *first.get_or_insert(total);
        if drained && streak >= STREAK && total >= first + STREAK {
            return true;
        }
        if began.elapsed() > REST {
            println!("rest: none within {REST:?}: the document's unread {ends:?}");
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
        Self {
            name,
            role,
            case,
            layout,
            data,
            live: Some(live),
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

    /// Callers scope each spool handle to a feed batch or the polling loop.
    fn spool(&self) -> IntakeSpool {
        IntakeSpool::open(&self.data.join(SPOOL)).expect("the case's spool handle")
    }

    fn feed(&mut self, tag: &str, count: usize) {
        let spool = self.live.is_none().then(|| self.spool());
        for nth in 1..=count {
            let id = format!("{tag}-{nth:03}");
            match (&spool, &self.live) {
                (Some(spool), _) => {
                    let appended = spool.append(&support::source(), &arrival(&id, knob(BODY)));
                    appended.expect("the append returns");
                }
                (None, Some(live)) => {
                    let answered = live.post(&id, knob(BODY));
                    assert_eq!(answered, Ok(202), "the listener takes {id}");
                }
                (None, None) => unreachable!("a stopped root has a spool handle"),
            }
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
        if let Some(dir) = client_of(self.case.root()).parent() {
            let _ = std::fs::remove_dir_all(dir);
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
        let fresh = names_under(&self.data);
        let fresh = fresh.difference(&names);
        let private_left = fresh
            .filter(|name| name.contains("/.new-") && name.ends_with(".db"))
            .count();
        let at_end = published(&self.data);
        let start_first = nth.is_multiple_of(2);
        if start_first {
            self.start(nth);
            self.stop(nth);
        }
        let status = self.whole("status", None);
        let after_first = published(&self.data);
        let most = |links: &BTreeMap<String, u64>| links.values().copied().max().unwrap_or(0);
        if most(&at_end) > 1 || most(&after_first) > 1 {
            println!(
                "two-names: case={} round={nth} at_the_end={at_end:?} after_the_first_act={after_first:?}",
                self.name
            );
        }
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
             printed={printed} effect={effect} first={first} took_us={} private_left={private_left} \
             links_at_the_end={} links_after_the_first_act={}",
            ended.took.as_micros(),
            most(&at_end),
            most(&after_first)
        );
        let class = format!(
            "word={word} signal={signal} end={end} printed={printed} effect={effect} first={first}"
        );
        self.tally(class, round.delay);
        self.start(nth);
        effect
    }
}

fn published(data: &Path) -> BTreeMap<String, u64> {
    use std::os::unix::fs::MetadataExt;

    let mut found = BTreeMap::new();
    for name in names_under(data) {
        if name.starts_with("blobs/") && name.ends_with(".db") && !name.contains("/.new-") {
            let read = std::fs::symlink_metadata(data.join(&name));
            found.insert(name, read.map_or(0, |read| read.nlink()));
        }
    }
    found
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
            let held = run.live.as_ref().and_then(|live| live.word("pause"));
            run.feed(&format!("stood-{nth:05}"), knob(BURST));
            let lifted = run.live.as_ref().and_then(|live| live.word("resume"));
            assert_eq!(
                (held, lifted),
                (Some(0), Some(0)),
                "stop {nth}: the burst stands behind a pause and a resume"
            );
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

const SECOND_WAIT: Duration = Duration::from_secs(20);

const ROOTS: (&str, usize) = ("TOD_ENDED_ROOTS", 3);

const STAIR_FROM_US: (&str, usize) = ("TOD_ENDED_STAIR_FROM_US", 6_000);

const STAIR_US: (&str, usize) = ("TOD_ENDED_STAIR_US", 20);

const TRIES: usize = 400;

const STORE_FILE: &str = "blobs/ffffffffffffffffffffffffffffffff.db";

impl Run {
    fn discard(mut self) {
        if let Some(live) = self.live.take() {
            let _ = live.term();
        }
        if let Some(dir) = client_of(self.case.root()).parent() {
            let _ = std::fs::remove_dir_all(dir);
        }
        self.case.finish();
    }

    fn sharing(&self, file: &str) -> Vec<String> {
        use std::os::unix::fs::MetadataExt;

        let inode = |name: &str| {
            let read = std::fs::symlink_metadata(self.data.join(name));
            read.map_or(0, |read| read.ino())
        };
        let own = inode(file);
        let names = names_under(&self.data);
        let others = names.into_iter().filter(|name| name != file);
        others.filter(|name| inode(name) == own).collect()
    }
}

#[test]
fn a_first_pause_killed_at_its_builders_link_leaves_a_second_name_that_the_next_pause_sweeps() {
    let name = "ended-link";
    let (roots, stair) = (knob(ROOTS), knob(STAIR_US));
    let mut delay = knob(STAIR_FROM_US);
    println!("set: case={name} roots={roots} from_us={delay} stair_us={stair}");
    let (mut one, mut two, mut none, mut kills, mut private_left) = (0, 0, 0, 0, 0);
    let mut delays = Vec::new();
    for root in 1..=roots {
        let mut run = Run::new(name);
        run.stop(root);
        let mut links = None;
        for _ in 0..TRIES {
            let wait = Duration::from_micros(delay as u64);
            let ended = end_word("pause", &run.data, None, SIGKILL, wait);
            kills += usize::from(ended.signal == Some(SIGKILL));
            links = published(&run.data).get(STORE_FILE).copied();
            match links {
                None => delay += stair,
                Some(1) => {
                    delays.push(delay);
                    delay = delay.saturating_sub(stair);
                }
                Some(_) => delays.push(delay),
            }
            if links.is_some() {
                break;
            }
        }
        let names = names_under(&run.data);
        private_left += names.iter().filter(|name| name.contains("/.new-")).count();
        match links {
            None => none += 1,
            Some(1) => one += 1,
            Some(count) => {
                two += 1;
                let shared = run.sharing(STORE_FILE);
                let paused = root_rows(&run.data).paused_at.is_some();
                let status = say("status", &run.data, None);
                let after_status = published(&run.data)[STORE_FILE];
                let started = run.second_act("start", &format!("link-{root:05}"));
                let after_start = published(&run.data)[STORE_FILE];
                let pause = say("pause", &run.data, None);
                let after_pause = published(&run.data)[STORE_FILE];
                println!(
                    "two-names: case={name} root={root} delay_us={delay} links={count} \
                     shared_with={shared:?} paused_behind_the_kill={paused} status_code={} \
                     links_after_status={after_status} start={:?} start_code={:?} health={} \
                     links_after_start={after_start} pause_code={} pause_err={:?} \
                     links_after_pause={after_pause} left_after_pause={:?}",
                    status.code,
                    started.line,
                    started.code,
                    started.health,
                    pause.code,
                    pause.err.trim_end(),
                    run.sharing(STORE_FILE)
                );
                assert_eq!(
                    (pause.code, after_pause),
                    (0, 1),
                    "root {root}: the next pause sweeps the builder's name"
                );
            }
        }
        if links.is_some_and(|count| count > 1) || root.is_multiple_of(25) {
            run.start(root);
            run.settle();
        } else {
            run.discard();
        }
    }
    delays.sort_unstable();
    let at = |part: usize| delays.get(delays.len() * part / 100).copied().unwrap_or(0);
    println!(
        "run: case={name} roots={roots} kills={kills} published_with_one_name={one} \
         published_with_more_names={two} never_published={none} private_names_left={private_left} \
         delay_us_at_a_publish_p10={} p50={} p90={}",
        at(10),
        at(50),
        at(90)
    );
}

struct Second {
    code: Option<i32>,
    line: String,
    err: String,
    health: String,
}

impl Run {
    fn health_word(&self) -> String {
        let (status, reason) = support::status(&self.layout);
        format!("{status}/{}", reason.as_str().unwrap_or("null"))
    }

    fn second_act(&mut self, act: &str, tag: &str) -> Second {
        if act != "start" {
            let said = say(act, &self.data, None);
            return Second {
                code: Some(said.code),
                line: said.out.lines().next().unwrap_or("").to_owned(),
                err: said.err.trim_end().to_owned(),
                health: self.health_word(),
            };
        }
        self.feed(tag, 1);
        let mut live = match Live::start(self.case.root(), self.role) {
            Ok(live) => live,
            Err(stopped) => {
                let mut again = support::rerun(CHILD, self.role, self.case.root(), &support::LINE);
                again
                    .env(CLIENT, client_of(self.case.root()))
                    .stdin(Stdio::null());
                let again = again.output().expect("the child runs once more");
                let said = String::from_utf8_lossy(&again.stderr);
                return Second {
                    code: stopped.status.code(),
                    line: "no start line".to_owned(),
                    err: said.trim_end().replace('\n', " | "),
                    health: self.health_word(),
                };
            }
        };
        self.starts += 1;
        let began = Instant::now();
        let mut line = "started, the arrival not handled inside the wait";
        while began.elapsed() < SECOND_WAIT {
            let drained = live.unread() == Some(0);
            match live.streak() {
                None => {
                    line = "started, then ended by itself";
                    break;
                }
                Some((streak, _, _)) if drained && streak >= STREAK => {
                    line = "started, the arrival handled";
                    break;
                }
                Some(_) => std::thread::sleep(Duration::from_millis(100)),
            }
        }
        let health = self.health_word();
        let ran = live.stop();
        Second {
            code: ran.status.code(),
            line: line.to_owned(),
            err: String::from_utf8_lossy(&ran.stderr)
                .trim_end()
                .replace('\n', " | "),
            health,
        }
    }
}

#[test]
fn a_second_name_of_a_published_compartment_file_is_swept_or_refused_by_its_form() {
    let name = "ended-second-name";
    let mut run = Run::new(name);
    run.feed("second-first", 1);
    let live = run.live.as_mut().expect("a running service");
    assert!(rest(live, &run.data), "the first arrival is handled");
    run.stop(0);
    run.whole("pause", None);
    run.whole("resume", None);
    let files: Vec<String> = published(&run.data).into_keys().collect();
    println!("set: case={name} published={files:?}");
    let root_name = run.case.root().file_name().expect("a named root");
    let root_name = root_name.to_string_lossy().into_owned();
    let outside = run
        .case
        .root()
        .with_file_name(format!("{root_name}.second"));
    std::fs::create_dir_all(&outside).expect("a directory outside the root");
    let mut nth = 0;
    for file in &files {
        for form in ["private", "other", "outside"] {
            for act in ["status", "pause", "start"] {
                nth += 1;
                let blobs = run.data.join("blobs");
                let second = match form {
                    "private" => blobs.join(format!(".new-{}-{nth}.db", std::process::id())),
                    "other" => blobs.join(format!("copy-{nth}.db")),
                    _ => outside.join(format!("copy-{nth}.db")),
                };
                std::fs::hard_link(run.data.join(file), &second).expect("a second name");
                let before = published(&run.data)[file];
                let did = run.second_act(act, &format!("second-{nth:03}"));
                let (after, stands) = (published(&run.data)[file], second.exists());
                println!(
                    "second: case={name} nth={nth} file={file} form={form} act={act} \
                     links_before={before} links_after={after} second_name_stands={stands} \
                     code={:?} health={} line={:?} err={:?}",
                    did.code, did.health, did.line, did.err
                );
                if act == "pause" && did.code == Some(0) {
                    run.whole("resume", None);
                }
                if !stands {
                    continue;
                }
                std::fs::remove_file(&second).expect("the second name is removed");
                let again = run.second_act(act, &format!("second-{nth:03}-again"));
                println!(
                    "way-out: case={name} nth={nth} file={file} form={form} act={act} \
                     links_after={} code={:?} health={} line={:?} err={:?}",
                    published(&run.data)[file],
                    again.code,
                    again.health,
                    again.line,
                    again.err
                );
                if act == "pause" && again.code == Some(0) {
                    run.whole("resume", None);
                }
            }
        }
    }
    let _ = std::fs::remove_dir_all(&outside);
    run.start(0);
    run.settle();
}
