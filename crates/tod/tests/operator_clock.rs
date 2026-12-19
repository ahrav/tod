#![cfg(all(
    target_os = "linux",
    feature = "intake-spool",
    feature = "host-os",
    feature = "destination-file",
    feature = "listener-https"
))]

#[path = "service/support.rs"]
mod support;

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tod::serve::host::HostFns;
use tod::serve::layout::SPOOL;
use tod::serve::run::{IDLE, Stepped, Wait, Woke};
use tod::serve::stop::Stop;
use tod::serve::{Host, References};
use tod::stores;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::intake::Arrival;
use tod_core::records::{DeliveryKey, EventKind, EventStatus, TaskState};
use tod_intake_spool::IntakeSpool;
use tod_kernel::PassKind;

use support::Case;

const CHILD: &str = "child";

const ROLE: &str = "TOD_CLOCK_ROLE";

const SIDE: &str = "TOD_CLOCK_SIDE";

const TOKEN: &str = "TOD_CLOCK_TOKEN";

const CLIENT: &str = "TOD_CLOCK_CLIENT";

const KEY: &str = "walk-key";

const CHAIN: &str = "walk-chain";

const ANCHOR: &str = "walk-anchor";

const LEASE_MS: u64 = 30_000;

const POLL: Duration = Duration::from_millis(50);

const WINDOW_MS: u64 = 60_000;

const SETTLED_MS: u64 = 10_000;

fn now_ms() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    let since = since.expect("a clock behind 1970");
    u64::try_from(since.as_millis()).expect("a time in milliseconds")
}

fn idle_ms() -> u64 {
    u64::try_from(IDLE.as_millis()).expect("the idle period in milliseconds")
}

fn knob(name: &str, default: u64) -> u64 {
    let set = std::env::var(name).ok();
    set.and_then(|text| text.parse().ok()).unwrap_or(default)
}

fn timed() -> bool {
    std::env::var_os("TOD_CLOCK_TIMED").is_some()
}

fn note(file: &mut File, text: &str) {
    let line = format!("{} {text}\n", now_ms());
    let _ = file.write_all(line.as_bytes());
}

fn cell_line(token: &str, root: &Path) -> String {
    format!("{token} {}\n", root.display())
}

#[test]
fn child() {
    if std::env::var(ROLE).is_err() {
        return;
    }
    let root = std::env::current_dir().expect("the child's working directory");
    let side = PathBuf::from(std::env::var_os(SIDE).expect("the parent names the side"));
    let token = std::env::var(TOKEN).expect("the parent names the token");
    let marked = fs::read_to_string(side.join("cell")).unwrap_or_default();
    assert_eq!(
        marked,
        cell_line(&token, &root),
        "the child refuses a root that its case did not mark"
    );
    let open = || {
        let mut options = File::options();
        let file = options.create(true).append(true).open(side.join("notes"));
        file.expect("the notes file opens")
    };
    let (mut waits, mut waited) = (open(), 0_u64);
    let wait: Wait = Box::new(move |period| {
        waited += 1;
        note(&mut waits, &format!("wait {waited}"));
        std::thread::sleep(period);
        Woke::Again
    });
    let hooked = Mutex::new((open(), 0_u64, 0_u64));
    let stops = support::stops(move |stop| {
        let Stop::Stepped(Stepped::Passed(pass)) = stop else {
            return;
        };
        let mut hooked = hooked.lock().expect("the notes of the hook");
        let (notes, claimed, ended) = &mut *hooked;
        match &pass.did {
            PassKind::Claimed => {
                *claimed += 1;
                note(notes, &format!("claimed {claimed}"));
            }
            PassKind::Ended(cause) => {
                *ended += 1;
                note(notes, &format!("ended {ended} {cause:?}"));
            }
            _ => {}
        }
    });
    let host = Host {
        store_clock: tod::load::host_clock(),
        wait,
        stops,
        fns: HostFns::system(),
        read_deadline: tod::serve::READ_DEADLINE,
        read_wait: Box::new(tod_reference_reader::Ended::within),
    };
    let client = PathBuf::from(std::env::var_os(CLIENT).expect("the parent names the client"));
    let names = References {
        key: Some(KEY.to_owned()),
        chain: Some(CHAIN.to_owned()),
        anchor: Some(ANCHOR.to_owned()),
    };
    note(&mut open(), &format!("entry {}", std::process::id()));
    let status = tod::serve::entry(support::line(), &root, host, names, &client);
    note(&mut open(), &format!("left {status}"));
    std::process::exit(i32::from(status));
}

const AT_ONCE: &str = "exec /bin/cat \"$dir/answer-$name\"\n";

#[derive(Debug, Clone, Default)]
struct Life {
    pid: u32,
    began: u64,
    claims: Vec<u64>,
    ends: Vec<u64>,
    waits: Vec<u64>,
    last: u64,
    left: Option<String>,
}

impl Life {
    fn stood(&self) -> bool {
        self.claims.len() > self.ends.len()
    }

    fn task_ms(&self, from: u64, to: u64) -> (usize, u64) {
        let pairs = self.claims.iter().zip(&self.ends);
        let inside = pairs.filter(|(_, end)| (from..to).contains(*end));
        let mut took: Vec<u64> = inside.map(|(claim, end)| end - claim).collect();
        took.sort_unstable();
        (took.len(), took.get(took.len() / 2).copied().unwrap_or(0))
    }
}

struct Side {
    dir: PathBuf,
    client: PathBuf,
    token: String,
}

impl Side {
    fn new(dir: &Path, root: &Path) -> Self {
        let text = dir.to_str().expect("a UTF-8 scratch path");
        let plain = |text: &str| !text.contains(['\'', '"', '$', '`', '\\', ' ', '%']);
        assert!(
            plain(text) && plain(&root.display().to_string()),
            "the scratch paths quote plainly: {text}"
        );
        let client = dir.join("client");
        let script = format!(
            "#!/bin/sh\nfor name; do :; done\ndir='{text}'\n\
             printf '%s %s\\n' \"$$\" \"$name\" >> \"$dir/calls\"\n\
             . \"$dir/plan-$name\"\n"
        );
        fs::write(&client, script).expect("the made client");
        fs::set_permissions(&client, fs::Permissions::from_mode(0o700)).expect("the client runs");
        let token = format!("{}-{}", std::process::id(), now_ms());
        fs::write(dir.join("cell"), cell_line(&token, root)).expect("the cell's mark");
        let side = Self {
            dir: dir.to_path_buf(),
            client,
            token,
        };
        let keys = support::keys();
        let answers = [
            (KEY, "SecureString", &keys.key_pem),
            (CHAIN, "String", &keys.chain_pem),
            (ANCHOR, "String", &keys.front_pem),
        ];
        for (name, kind, pem) in answers {
            side.put(&format!("answer-{name}"), &support::answer(kind, pem));
            side.put(&format!("plan-{name}"), AT_ONCE);
        }
        side
    }

    fn put(&self, name: &str, text: &str) {
        let new = self.dir.join(format!("{name}.new"));
        fs::write(&new, text).expect("a file of the side");
        fs::rename(new, self.dir.join(name)).expect("a file of the side takes its name");
    }

    fn text(&self, name: &str) -> String {
        fs::read_to_string(self.dir.join(name)).unwrap_or_default()
    }

    fn lines(&self) -> usize {
        let out = self.text("out");
        let lined = |line: &&str| support::started(line).is_some();
        out.lines().filter(lined).count()
    }

    fn lives(&self) -> Vec<Life> {
        let mut lives: Vec<Life> = Vec::new();
        for line in self.text("notes").lines() {
            let mut fields = line.splitn(3, ' ');
            let at = fields.next().and_then(|at| at.parse::<u64>().ok());
            let (Some(at), Some(word)) = (at, fields.next()) else {
                continue;
            };
            let rest = fields.next().unwrap_or("");
            if word == "entry" {
                lives.push(Life {
                    pid: rest.parse().unwrap_or(0),
                    began: at,
                    last: at,
                    ..Life::default()
                });
                continue;
            }
            let Some(life) = lives.last_mut() else {
                continue;
            };
            life.last = at;
            match word {
                "claimed" => life.claims.push(at),
                "ended" => life.ends.push(at),
                "wait" => life.waits.push(at),
                "left" => life.left = Some(rest.to_owned()),
                _ => {}
            }
        }
        lives
    }

    fn settled(&self, fed: usize) -> bool {
        let lives = self.lives();
        let Some(life) = lives.last() else {
            return false;
        };
        let ended: usize = lives.iter().map(|life| life.ends.len()).sum();
        let resting = life.waits.last().is_some_and(|wait| *wait == life.last);
        resting && ended >= fed
    }
}

fn file(side: &Side, name: &str) -> File {
    let mut options = File::options();
    let file = options.create(true).append(true).open(side.dir.join(name));
    file.expect("a file of the side")
}

fn given(side: &Side) -> Vec<(&'static str, String)> {
    let shown = |path: &Path| path.display().to_string();
    let role = (ROLE, "up".to_owned());
    let (side_dir, token) = ((SIDE, shown(&side.dir)), (TOKEN, side.token.clone()));
    vec![role, side_dir, token, (CLIENT, shown(&side.client))]
}

fn words() -> [&'static str; 4] {
    [CHILD, "--exact", "--nocapture", "--test-threads=1"]
}

fn plain(root: &Path, side: &Side) -> std::process::Child {
    let exe = std::env::current_exe().expect("the test binary's path");
    let mut command = Command::new(exe);
    command
        .args(words())
        .envs(given(side))
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(file(side, "out"))
        .stderr(file(side, "err"));
    command.spawn().expect("the child runs")
}

fn manager() -> bool {
    static ANSWERS: OnceLock<bool> = OnceLock::new();
    *ANSWERS.get_or_init(|| {
        let mut probe = Command::new("systemd-run");
        probe.args(["--user", "--scope", "--quiet", "--collect", "/bin/true"]);
        probe.stdin(Stdio::null()).stderr(Stdio::null());
        let answers = probe.status().is_ok_and(|status| status.success());
        if !answers {
            println!("clock: no user manager answers here, so the case did not run");
        }
        answers
    })
}

fn ctl(words: &[&str]) -> (bool, String) {
    let mut command = Command::new("systemctl");
    command.arg("--user").args(words).stdin(Stdio::null());
    let output = command.output().expect("systemctl runs");
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    (output.status.success(), text)
}

fn made(mut command: Command, name: &str) {
    let output = command.stdin(Stdio::null()).output();
    let output = output.expect("systemd-run runs");
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "the unit {name} is made: {said}");
}

struct Unit {
    name: String,
    plan: Option<String>,
}

impl Drop for Unit {
    fn drop(&mut self) {
        self.unplanned();
        let _ = ctl(&["kill", "--signal=KILL", &self.name]);
        let _ = ctl(&["stop", &self.name]);
        let _ = ctl(&["reset-failed", &self.name]);
    }
}

impl Unit {
    fn service(hint: &str, settings: &[String], root: &Path, side: &Side) -> Self {
        let name = format!(
            "tod-walk-{}-{hint}-{}.service",
            std::process::id(),
            now_ms()
        );
        let exe = std::env::current_exe().expect("the test binary's path");
        let mut command = Command::new("systemd-run");
        command.args(["--user", "--quiet", "--no-block", "-p", "Type=exec"]);
        command.arg(format!("--unit={name}"));
        command.arg(format!("--working-directory={}", root.display()));
        for (stream, name) in [("StandardOutput", "out"), ("StandardError", "err")] {
            let path = side.dir.join(name);
            command.args(["-p", &format!("{stream}=append:{}", path.display())]);
        }
        for setting in settings {
            command.args(["-p", setting]);
        }
        for (name, value) in given(side) {
            command.arg(format!("--setenv={name}={value}"));
        }
        command.arg(exe).args(words());
        made(command, &name);
        Self { name, plan: None }
    }

    fn planned(&mut self, interval_s: u64) {
        let plan = self.name.replace(".service", "-plan");
        let mut command = Command::new("systemd-run");
        command.args(["--user", "--quiet", "--timer-property=AccuracySec=100ms"]);
        command.arg(format!("--unit={plan}"));
        command.arg(format!("--on-active={interval_s}s"));
        command.arg(format!("--on-unit-active={interval_s}s"));
        command.args(["systemctl", "--user", "restart", &self.name]);
        made(command, &plan);
        self.plan = Some(plan);
    }

    fn unplanned(&mut self) {
        if let Some(plan) = self.plan.take() {
            let _ = ctl(&["stop", &format!("{plan}.timer")]);
            let _ = ctl(&["stop", &format!("{plan}.service")]);
        }
    }
}

impl Unit {
    fn show(&self) -> BTreeMap<String, String> {
        let names = "ActiveState,SubState,Result,NRestarts,MainPID,ControlGroup";
        let (_, text) = ctl(&["show", &self.name, "-p", names]);
        let pairs = text.lines().filter_map(|line| line.split_once('='));
        pairs
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
            .collect()
    }

    fn stop(&self) -> u128 {
        let began = Instant::now();
        let _ = ctl(&["stop", &self.name]);
        began.elapsed().as_millis()
    }

    fn journal(&self) -> Vec<(u64, String)> {
        let mut command = Command::new("journalctl");
        command.args(["--user", "-o", "short-unix", "--no-pager", "-u", &self.name]);
        let output = command.stdin(Stdio::null()).output();
        let text = output.map(|output| String::from_utf8_lossy(&output.stdout).into_owned());
        let text = text.unwrap_or_default();
        let mut lines = Vec::new();
        for line in text.lines() {
            let Some((stamp, rest)) = line.split_once(' ') else {
                continue;
            };
            let Ok(seconds) = stamp.parse::<f64>() else {
                continue;
            };
            let said = rest.split_once(": ").map_or(rest, |(_, said)| said);
            lines.push((
                (seconds * 1_000.0) as u64,
                said.replace(&self.name, "<unit>"),
            ));
        }
        lines
    }
}

fn state_of(shown: &BTreeMap<String, String>) -> String {
    let of = |name: &str| shown.get(name).map_or("-", String::as_str).to_owned();
    let (active, sub, result) = (of("ActiveState"), of("SubState"), of("Result"));
    format!("{active}/{sub}/{result}/restarts={}", of("NRestarts"))
}

#[derive(Debug, Clone, Copy, Default)]
struct Memory {
    at: u64,
    current: u64,
    anon: u64,
    cache: u64,
    at_max: u64,
    kills: u64,
    rss_kb: u64,
}

fn memory_in(group: &str, pid: &str) -> Option<Memory> {
    if group.is_empty() {
        return None;
    }
    let read = |name: &str| {
        fs::read_to_string(format!("/sys/fs/cgroup{group}/{name}")).unwrap_or_default()
    };
    let (stat, events) = (read("memory.stat"), read("memory.events"));
    let field = |text: &str, name: &str| {
        let line = text.lines().find_map(|line| line.strip_prefix(name));
        line.and_then(|rest| rest.trim().parse::<u64>().ok())
    };
    let status = fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
    let rss = status.lines().find_map(|line| line.strip_prefix("VmRSS:"));
    let rss = rss.and_then(|line| line.split_whitespace().next());
    Some(Memory {
        at: now_ms(),
        current: read("memory.current").trim().parse().ok()?,
        anon: field(&stat, "anon ")?,
        cache: field(&stat, "file ")?,
        at_max: field(&events, "max ").unwrap_or(0),
        kills: field(&events, "oom_kill ").unwrap_or(0),
        rss_kb: rss.and_then(|value| value.parse().ok()).unwrap_or(0),
    })
}

fn health_of(root: &Path) -> String {
    let Ok(text) = fs::read_to_string(root.join("var/tod/health.json")) else {
        return "absent".to_owned();
    };
    let Ok(line) = serde_json::from_str::<serde_json::Value>(&text) else {
        return "unread".to_owned();
    };
    let word = |name: &str| line[name].as_str().unwrap_or("-").to_owned();
    let pid = line["pid"].as_u64().unwrap_or(0);
    let alive = Path::new(&format!("/proc/{pid}")).exists();
    format!("{}/{}/alive={alive}", word("status"), word("reason"))
}

fn until(what: &str, limit: Duration, mut done: impl FnMut() -> bool) -> u128 {
    let began = Instant::now();
    while !done() {
        assert!(began.elapsed() < limit, "{what}: not inside {limit:?}");
        std::thread::sleep(POLL);
    }
    began.elapsed().as_millis()
}

fn ended_by_term(mut process: std::process::Child) {
    assert!(
        support::signal(process.id(), support::SIGTERM),
        "the signal is sent"
    );
    let status = process.wait().expect("the child is reaped");
    assert_eq!(
        status.signal(),
        Some(support::SIGTERM),
        "the stop: {status}"
    );
}

fn build(root: &Path, side: &Side) {
    let lines = side.lines();
    let process = plain(root, side);
    until("the first start's line", Duration::from_secs(60), || {
        side.lines() > lines
    });
    ended_by_term(process);
}

fn arrival(id: &str) -> Arrival {
    let text = "b".repeat(64);
    let envelope = format!(
        r#"{{"v":1,"feed":"mail","port":"p","source":"s","id":"{id}","at":1,"body":"{text}"}}"#
    );
    let key = DeliveryKey::new(id).expect("a delivery key");
    let kind = EventKind::new("feed.mail").expect("an event kind");
    Arrival::new(key, kind, Vec::new(), envelope.into_bytes())
}

fn data(root: &Path) -> PathBuf {
    root.join("var/tod/data")
}

#[derive(Debug, Default)]
struct Fed {
    ids: Vec<String>,
    at: Vec<u64>,
    late: u64,
    slowest: u64,
}

fn feed_by_the_clock(root: &Path, a_second: u64, seconds: u64, halt: &AtomicBool) -> Fed {
    let spool = IntakeSpool::open(&data(root).join(SPOOL)).expect("the case's spool handle");
    let (began, mut fed) = (now_ms(), Fed::default());
    for nth in 0..a_second * seconds {
        let due = began + nth * 1_000 / a_second;
        let ahead = due.saturating_sub(now_ms());
        std::thread::sleep(Duration::from_millis(ahead));
        if halt.load(Ordering::SeqCst) {
            break;
        }
        let (id, from) = (format!("clock-{nth}"), now_ms());
        let appended = spool.append(&support::source(), &arrival(&id));
        appended.expect("the append returns");
        let at = now_ms();
        fed.late = fed.late.max(from.saturating_sub(due));
        fed.slowest = fed.slowest.max(at - from);
        fed.ids.push(id);
        fed.at.push(at);
    }
    fed
}

struct Rows {
    events: usize,
    tasks: usize,
    done: usize,
    regranted: usize,
    again: HashSet<usize>,
    open: Vec<String>,
    faults: [usize; 5],
}

impl Rows {
    fn whole(&self, fed: usize) -> bool {
        self.faults.iter().all(|count| *count == 0)
            && (self.events, self.tasks, self.done) == (fed, fed, fed)
    }

    fn line(&self) -> String {
        let [unhandled, unbound, unheld, doubled, missing] = self.faults;
        format!(
            "events={} tasks={} done={} granted_twice={} open={:?} unhandled={unhandled} \
             unbound={unbound} unheld={unheld} doubled={doubled} missing={missing}",
            self.events, self.tasks, self.done, self.regranted, self.open
        )
    }
}

fn rows(root: &Path, fed: &[String]) -> Rows {
    let opened = stores::open_on(&data(root), tod::load::host_clock()).expect("the stores open");
    let events = support::events(&opened.records);
    let tasks = support::tasks(&opened.records);
    let done = tasks.iter().filter(|task| task.state == TaskState::Done);
    let done: HashSet<String> = done.map(|task| task.id.to_string()).collect();
    let open = tasks.iter().filter(|task| task.state != TaskState::Done);
    let open: Vec<String> = open.map(|task| format!("{:?}", task.state)).collect();
    let regranted = tasks.iter().filter(|task| task.fencing_token.get() > 1);
    let regranted: HashSet<String> = regranted.map(|task| task.id.to_string()).collect();
    let twice = |event: &&tod_core::records::Event| {
        let task = event.task.map(|id| id.to_string());
        task.is_some_and(|id| regranted.contains(&id))
    };
    let twice: HashSet<&str> = events
        .iter()
        .filter(twice)
        .map(|event| event.delivery_id.key().as_str())
        .collect();
    let again = fed
        .iter()
        .enumerate()
        .filter(|(_, id)| twice.contains(id.as_str()));
    let again: HashSet<usize> = again.map(|(index, _)| index).collect();
    let mut keys: BTreeMap<&str, usize> = BTreeMap::new();
    let (mut unhandled, mut unbound, mut unheld) = (0, 0, 0);
    for event in &events {
        *keys.entry(event.delivery_id.key().as_str()).or_default() += 1;
        unhandled += usize::from(event.status != EventStatus::Handled);
        let task = event.task.map(|id| id.to_string());
        unbound += usize::from(!task.is_some_and(|id| done.contains(&id)));
        let stored = opened.blobs.get(event.compartment, &event.payload_hash);
        unheld += usize::from(!matches!(stored, Ok(Some(_))));
    }
    let doubled = keys.values().filter(|count| **count > 1).count();
    let missing = fed.iter().filter(|id| !keys.contains_key(id.as_str()));
    Rows {
        events: events.len(),
        tasks: tasks.len(),
        done: done.len(),
        regranted: regranted.len(),
        again,
        open,
        faults: [unhandled, unbound, unheld, doubled, missing.count()],
    }
}

fn status_of(root: &Path) -> String {
    let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
    command.arg("status").arg(data(root)).stdin(Stdio::null());
    let output = command.output().expect("the built binary runs");
    let out = String::from_utf8_lossy(&output.stdout).into_owned();
    let source = out.lines().find(|line| line.starts_with("source="));
    let field = |name: &str| {
        let words = source.unwrap_or("").split_whitespace();
        let found = words.filter_map(|word| word.strip_prefix(name)).next();
        found.unwrap_or("-").to_owned()
    };
    let alerts = out.lines().filter(|line| line.starts_with("alert "));
    format!(
        "code={:?} state={} pending={} alerts={}",
        output.status.code(),
        field("state="),
        field("pending="),
        alerts.count(),
    )
}

fn finish(root: &Path, side: &Side, fed: &[String], label: &str) -> Rows {
    let before = side.lives().len();
    let process = plain(root, side);
    let limit = Duration::from_millis(LEASE_MS * 3);
    until("the last start settles", limit, || {
        side.lives().len() > before && side.settled(fed.len())
    });
    ended_by_term(process);
    let rows = rows(root, fed);
    println!("{label}: rows {}", rows.line());
    rows
}

#[derive(Debug, Default)]
struct Mapped {
    end: Vec<Option<u64>>,
    stood: Vec<(usize, usize, u64)>,
}

fn mapped(lives: &[Life], count: usize, again: &HashSet<usize>) -> Mapped {
    let mut found = Mapped {
        end: vec![None; count],
        stood: Vec::new(),
    };
    let (mut next, mut open) = (0_usize, VecDeque::<(usize, u64)>::new());
    for (nth, life) in lives.iter().enumerate() {
        let mut last = None;
        for (at, claim) in life.claims.iter().enumerate() {
            let due = open.front().is_some_and(|(_, from)| claim >= from);
            let taken = if due { open.pop_front() } else { None };
            let arrival = taken.map_or(next, |(arrival, _)| arrival);
            next += usize::from(taken.is_none());
            last = Some((arrival, *claim));
            if let (Some(end), Some(slot)) = (life.ends.get(at), found.end.get_mut(arrival)) {
                *slot = Some(*end);
            }
        }
        match last.filter(|_| life.stood()) {
            Some((arrival, claim)) if again.contains(&arrival) => {
                open.push_back((arrival, claim + LEASE_MS));
                found.stood.push((nth, arrival, claim));
            }
            Some((arrival, _)) => {
                if let Some(slot) = found.end.get_mut(arrival) {
                    *slot = Some(life.last);
                }
            }
            None if again.contains(&next) => {
                open.push_back((next, life.last + LEASE_MS));
                found.stood.push((nth, next, life.last));
                next += 1;
            }
            None => {}
        }
    }
    found
}

fn spread(values: &mut [u64]) -> String {
    values.sort_unstable();
    let at = |share: usize| values.get((values.len() * share / 100).min(values.len().max(1) - 1));
    let of = |share: usize| at(share).copied().unwrap_or(0);
    format!(
        "n={} min={} p50={} p90={} p99={} max={}",
        values.len(),
        of(0),
        of(50),
        of(90),
        of(99),
        of(100)
    )
}

#[derive(Default)]
struct Watched {
    seen: Vec<(u64, String, String)>,
    memory: BTreeMap<String, (u64, Memory, Memory)>,
}

impl Watched {
    fn look(&mut self, unit: &Unit) -> String {
        let shown = unit.show();
        let of = |name: &str| shown.get(name).cloned().unwrap_or_default();
        let (state, pid) = (state_of(&shown), of("MainPID"));
        let last = self.seen.last();
        if last.is_none_or(|(_, was, held)| *was != state || *held != pid) {
            self.seen.push((now_ms(), state.clone(), pid.clone()));
        }
        if let Some(sample) = memory_in(&of("ControlGroup"), &pid).filter(|_| pid != "0") {
            let held = self.memory.get(&pid).copied();
            let (began, first, _) = held.unwrap_or((sample.at, sample, sample));
            let first = if first.at < began + SETTLED_MS {
                sample
            } else {
                first
            };
            self.memory.insert(pid, (began, first, sample));
        }
        state
    }

    fn memory_of(&self, life: &Life) -> (Memory, Memory) {
        let held = self.memory.get(&life.pid.to_string()).copied();
        held.map_or_else(Default::default, |(_, first, last)| (first, last))
    }

    fn stop_of(&self, life: &Life, journal: &[(u64, String)]) -> Option<u64> {
        let ends = [
            "Stopping",
            "Main process exited",
            "Failed with result",
            "OOM killer",
        ];
        let behind = journal.iter().filter(|(at, _)| *at > life.began);
        let mut told = behind.filter(|(_, said)| ends.iter().any(|end| said.contains(end)));
        if let Some((at, _)) = told.next() {
            return Some(*at);
        }
        let pid = life.pid.to_string();
        let behind = self.seen.iter().filter(|(at, _, _)| *at > life.began);
        let mut ended =
            behind.filter(|(_, state, held)| *held != pid || !state.starts_with("active/running"));
        ended.next().map(|(at, _, _)| *at)
    }

    fn states(&self, from: u64, to: u64) -> String {
        let inside = self
            .seen
            .iter()
            .filter(|(at, _, _)| (from..=to).contains(at));
        let shown = inside.map(|(at, state, _)| format!("{state}@+{}", at - from));
        shown.collect::<Vec<_>>().join(" ")
    }
}

struct Arm {
    label: &'static str,
    form: &'static str,
    a_second: u64,
    seconds: u64,
    interval_s: u64,
    bound_mb: u64,
}

impl Arm {
    fn settings(&self) -> Vec<String> {
        let mut settings = vec![
            "Restart=always".to_owned(),
            "RestartSec=5s".to_owned(),
            "StartLimitIntervalSec=0".to_owned(),
            "UMask=0077".to_owned(),
            format!("MemoryMax={}M", self.bound_mb),
            "MemorySwapMax=0".to_owned(),
        ];
        if self.form == "runtime" {
            settings.push(format!("RuntimeMaxSec={}s", self.interval_s));
        }
        settings
    }
}

struct Ran {
    lives: Vec<Life>,
    first: usize,
    after: usize,
    fed: Fed,
    began: u64,
    watched: Watched,
    journal: Vec<(u64, String)>,
}

impl Ran {
    fn waits(&self, found: &Mapped, from: u64, to: u64) -> Vec<u64> {
        let pairs = self.fed.at.iter().zip(&found.end);
        let ended = pairs.filter_map(|(at, end)| end.map(|end| (*at, end)));
        let inside = ended.filter(|(_, end)| (from..to).contains(end));
        inside.map(|(at, end)| end.saturating_sub(at)).collect()
    }
}

fn lives_told(arm: &Arm, ran: &Ran, found: &Mapped) -> Vec<u64> {
    let label = arm.label;
    let mut tails = Vec::new();
    for (nth, life) in ran.lives[ran.first..ran.after].iter().enumerate() {
        let (from, to) = (life.began, life.last);
        let (head_n, head_ms) = life.task_ms(from, from + WINDOW_MS);
        let (tail_n, tail_ms) = life.task_ms(to.saturating_sub(WINDOW_MS), to + 1);
        let mut waits = ran.waits(found, from, to + 1);
        let mut late = ran.waits(found, to.saturating_sub(WINDOW_MS), to + 1);
        let whole = to - from >= 2 * WINDOW_MS + LEASE_MS;
        if whole && nth + 1 < ran.after - ran.first {
            tails.push(tail_n as u64 * 1_000 / WINDOW_MS.max(1));
        }
        let (first, last) = ran.watched.memory_of(life);
        let by = |at: u64| life.ends.iter().filter(|end| **end <= at).count() as u64;
        let between = by(last.at).saturating_sub(by(first.at));
        println!(
            "{label}: life nth={nth} pid={} at_s={} lasted_ms={} claims={} ends={} stood={} \
             idle_waits={} left={:?} first_60s ended={head_n} task_ms={head_ms} last_60s \
             ended={tail_n} task_ms={tail_ms} waits_ms {} last_60s_waits_ms {}",
            life.pid,
            from.saturating_sub(ran.began) / 1_000,
            to - from,
            life.claims.len(),
            life.ends.len(),
            life.stood(),
            life.waits.len(),
            life.left,
            spread(&mut waits),
            spread(&mut late),
        );
        println!(
            "{label}: life nth={nth} memory anon_first={} anon_last={} between={between} \
             bytes_an_arrival={} current={} cache={} rss_kb={} at_max={} kills={} \
             under_bound={}",
            first.anon,
            last.anon,
            last.anon.saturating_sub(first.anon) / between.max(1),
            last.current,
            last.cache,
            last.rss_kb,
            last.at_max,
            last.kills,
            (arm.bound_mb << 20).saturating_sub(last.anon),
        );
    }
    tails
}

#[derive(Default)]
struct Costs {
    down: Vec<u64>,
    quiet: Vec<u64>,
    level: Vec<u64>,
    longest: Vec<u64>,
    stood: Vec<u64>,
    unlevel: usize,
}

fn restarts_told(arm: &Arm, ran: &Ran, found: &Mapped) -> Costs {
    let (label, mut costs) = (arm.label, Costs::default());
    let lives = &ran.lives[ran.first..ran.after];
    for (nth, pair) in lives.windows(2).enumerate() {
        let (a, b) = (&pair[0], &pair[1]);
        let stop = ran.watched.stop_of(a, &ran.journal);
        let stop = stop.unwrap_or(a.last).min(b.began);
        let last_end = a.ends.last().copied().unwrap_or(a.began);
        let since = |at: Option<&u64>| at.map(|at| at.saturating_sub(b.began));
        let level = b.waits.first().copied();
        let appended = || ran.fed.at.iter().zip(&found.end).enumerate();
        let came = appended().filter(|(_, (at, _))| (stop..b.began).contains(*at));
        let standing = appended()
            .filter(|(_, (at, end))| **at <= b.began && end.is_none_or(|end| end > b.began));
        let drained = b
            .ends
            .iter()
            .filter(|end| level.is_some_and(|level| **end <= level));
        let stood = found
            .stood
            .iter()
            .find(|(life, _, _)| *life == ran.first + nth);
        let held = stood.map(|(_, arrival, _)| *arrival);
        let (from, to) = (
            stop.saturating_sub(idle_ms() + 1_000),
            level.unwrap_or(b.last),
        );
        let around =
            appended().filter(|(index, (at, _))| (from..=to).contains(*at) && Some(*index) != held);
        let waits = around.filter_map(|(_, (at, end))| end.map(|end| end.saturating_sub(*at)));
        let waits: Vec<u64> = waits.collect();
        let longest = waits.iter().max().copied().unwrap_or(0);
        let over = waits
            .iter()
            .filter(|wait| **wait > idle_ms() + 1_000)
            .count();
        let stood_wait = held.and_then(|arrival| {
            let end = found.end.get(arrival).copied().flatten()?;
            Some(end.saturating_sub(*ran.fed.at.get(arrival)?))
        });
        let quiet = b.ends.first().map(|end| end.saturating_sub(last_end));
        let (_, ahead) = ran.watched.memory_of(a);
        println!(
            "{label}: restart nth={nth} at_s={} idle_before_stop_ms={} down_ms={} first_claim_ms={:?} \
             first_end_ms={:?} level_ms={:?} quiet_ms={quiet:?} came_while_down={} \
             standing_at_entry={} first_drain={} longest_wait_ms={longest} waits_over_6s={over} \
             of={} stood={:?} stood_wait_ms={stood_wait:?} ahead anon={} current={} rss_kb={} \
             at_max={} kills={} states [{}]",
            stop.saturating_sub(ran.began) / 1_000,
            stop.saturating_sub(last_end),
            b.began - stop,
            since(b.claims.first()),
            since(b.ends.first()),
            since(b.waits.first()),
            came.count(),
            standing.count(),
            drained.count(),
            waits.len(),
            stood.map(|(_, arrival, claim)| (*arrival, stop.saturating_sub(*claim))),
            ahead.anon,
            ahead.current,
            ahead.rss_kb,
            ahead.at_max,
            ahead.kills,
            ran.watched.states(stop, b.began + 500),
        );
        let near = |at: &u64| (stop.saturating_sub(1_500)..=b.began + 1_500).contains(at);
        for (at, said) in ran.journal.iter().filter(|(at, _)| near(at)) {
            let behind = i128::from(*at) - i128::from(stop);
            println!("{label}: restart nth={nth} journal at_ms={behind} {said}");
        }
        costs.down.push(b.began - stop);
        costs.quiet.extend(quiet);
        costs.level.extend(since(b.waits.first()));
        costs.longest.push(longest);
        costs.stood.extend(stood_wait);
        costs.unlevel += usize::from(level.is_none());
    }
    costs
}

fn run_of(arm: &Arm, root: &Path, side: &Side) -> (Ran, String, u128) {
    let label = arm.label;
    build(root, side);
    let first = side.lives().len();
    let settings = arm.settings();
    println!(
        "{label}: form={} a_second={} seconds={} interval_s={} bound_mb={} settings={settings:?}",
        arm.form, arm.a_second, arm.seconds, arm.interval_s, arm.bound_mb
    );
    let mut unit = Unit::service(label, &settings, root, side);
    until("the unit's first wait", Duration::from_secs(60), || {
        side.lives().len() > first && side.settled(0)
    });
    if arm.form == "timer" {
        unit.planned(arm.interval_s);
    }
    let (began, halt, mut watched) = (now_ms(), AtomicBool::new(false), Watched::default());
    let fed = std::thread::scope(|scope| {
        let feeder = scope.spawn(|| feed_by_the_clock(root, arm.a_second, arm.seconds, &halt));
        while !feeder.is_finished() {
            let state = watched.look(&unit);
            if state.starts_with("failed") || state.starts_with("inactive") {
                halt.store(true, Ordering::SeqCst);
            }
            std::thread::sleep(POLL);
        }
        feeder.join().expect("the feeder ends")
    });
    unit.unplanned();
    let (settling, mut judged) = (Instant::now(), Instant::now());
    let limit = Duration::from_millis(LEASE_MS * 3);
    let mut level = false;
    while !level && settling.elapsed() < limit {
        let state = watched.look(&unit);
        if judged.elapsed() > Duration::from_secs(1) {
            level = side.settled(fed.ids.len()) || !state.starts_with("activ");
            judged = Instant::now();
        }
        std::thread::sleep(POLL);
    }
    let state = watched.look(&unit);
    let (health, lines) = (health_of(root), side.lines());
    let stopped = unit.stop();
    let (journal, lives) = (unit.journal(), side.lives());
    let said = |word: &str| {
        journal
            .iter()
            .filter(|(_, said)| said.contains(word))
            .count()
    };
    println!(
        "{label}: fed={} late_ms={} slowest_append_ms={} settle_ms={} level={level} unit={state} \
         health={health} lives={} lines={lines} stop_ms={stopped} status={} journal limit={} \
         failed={} scheduled={} stopping={} started={} oom={}",
        fed.ids.len(),
        fed.late,
        fed.slowest,
        settling.elapsed().as_millis(),
        lives.len(),
        status_of(root),
        said("runtime time limit"),
        said("Failed with result"),
        said("Scheduled restart job"),
        said("Stopping "),
        said("Started "),
        said("OOM killer"),
    );
    assert_eq!(
        lives.len(),
        lines,
        "{label}: each life printed its start line"
    );
    drop(unit);
    let ran = Ran {
        after: lives.len(),
        lives,
        first,
        fed,
        began,
        watched,
        journal,
    };
    (ran, state, stopped)
}

fn kept(dir: &Path, arm: &Arm, ran: &Ran, rows: &Rows, side: &Side, state: &str) {
    let mut text = format!(
        "arm {} {} {} {} {}\nran {} {} {} {} {state}\n",
        arm.form,
        arm.a_second,
        arm.seconds,
        arm.interval_s,
        arm.bound_mb,
        ran.began,
        ran.first,
        ran.after,
        rows.regranted,
    );
    for at in &ran.fed.at {
        text.push_str(&format!("at {at}\n"));
    }
    let mut again: Vec<&usize> = rows.again.iter().collect();
    again.sort_unstable();
    for index in again {
        text.push_str(&format!("again {index}\n"));
    }
    for (at, state, pid) in &ran.watched.seen {
        text.push_str(&format!("seen {at} {pid} {state}\n"));
    }
    let numbers = |memory: &Memory| {
        let Memory {
            at,
            current,
            anon,
            cache,
            at_max,
            kills,
            rss_kb,
        } = memory;
        format!("{at} {current} {anon} {cache} {at_max} {kills} {rss_kb}")
    };
    for (pid, (began, first, last)) in &ran.watched.memory {
        let (first, last) = (numbers(first), numbers(last));
        text.push_str(&format!("memory {pid} {began} {first} {last}\n"));
    }
    for (at, said) in &ran.journal {
        text.push_str(&format!("journal {at} {said}\n"));
    }
    let named = |kind: &str| dir.join(format!("{}.{kind}", arm.label));
    fs::write(named("kept"), text).expect("the kept readings");
    fs::copy(side.dir.join("notes"), named("notes")).expect("the kept notes");
}

fn an_arm(arm: &Arm) {
    let label = arm.label;
    let (case, held) = (Case::new("clock-root"), Case::new("clock-side"));
    let (root, side) = (case.root(), Side::new(held.root(), case.root()));
    let (mut ran, state, _) = run_of(arm, root, &side);
    let rows = finish(root, &side, &ran.fed.ids, label);
    ran.lives = side.lives();
    if let Some(dir) = std::env::var_os("TOD_CLOCK_KEEP") {
        kept(Path::new(&dir), arm, &ran, &rows, &side, &state);
    }
    let shifted = mapped(&ran.lives, ran.fed.at.len(), &rows.again);
    let tails = lives_told(arm, &ran, &shifted);
    let mut costs = restarts_told(arm, &ran, &shifted);
    let mut waits = ran.waits(&shifted, 0, u64::MAX);
    let unended = shifted.end.iter().filter(|end| end.is_none()).count();
    let lives = &ran.lives[ran.first..ran.after];
    let left = lives.iter().filter(|life| life.left.is_some()).count();
    let kills = ran
        .watched
        .memory
        .values()
        .map(|(_, _, last)| last.kills)
        .max();
    println!(
        "{label}: summary restarts={} down_ms {} quiet_ms {} level_ms {} longest_wait_ms {} \
         stood_wait_ms {} unlevel={} all_waits_ms {} unended={unended} last_60s_a_second={tails:?} \
         left={left} kills={kills:?} unit={state}",
        lives.len().saturating_sub(1),
        spread(&mut costs.down),
        spread(&mut costs.quiet),
        spread(&mut costs.level),
        spread(&mut costs.longest),
        spread(&mut costs.stood),
        costs.unlevel,
        spread(&mut waits),
    );
    assert!(
        state.starts_with("active/running"),
        "{label}: the unit at the end: {state}"
    );
    assert_eq!(left, 0, "{label}: no start ended by itself");
    let planned = arm.form != "none";
    assert!(
        !planned || kills.unwrap_or(0) == 0,
        "{label}: a life ended at the bound"
    );
    assert!(
        rows.whole(ran.fed.ids.len()),
        "{label}: the root's rows: {}",
        rows.line()
    );
    println!(
        "{label}: stood by_the_store={} by_the_notes={} placed={}",
        rows.regranted,
        lives.iter().filter(|life| life.stood()).count(),
        shifted.stood.len(),
    );
    if arm.seconds > arm.interval_s + 10 && planned {
        assert!(lives.len() > 1, "{label}: no planned restart came");
    }
    if timed() && planned {
        assert_eq!(
            costs.unlevel, 0,
            "{label}: a life never came level with the feed"
        );
        let slow = tails
            .iter()
            .filter(|rate| **rate * 10 < arm.a_second * 9)
            .count();
        assert_eq!(
            slow, 0,
            "{label}: a life fell behind the feed ahead of its restart: {tails:?}"
        );
    }
    case.finish();
    held.finish();
}

#[test]
fn a_unit_of_the_conditions_under_a_feed_by_the_clock_restarts_by_its_interval_and_keeps_each_arrival()
 {
    if !manager() {
        return;
    }
    let a_second = knob("TOD_CLOCK_NEW", 8);
    let seconds = knob("TOD_CLOCK_SECONDS", 24);
    let interval_s = knob("TOD_CLOCK_INTERVAL_S", 8);
    let bound_mb = knob("TOD_CLOCK_BOUND_MB", 64);
    let forms = std::env::var("TOD_CLOCK_FORMS").unwrap_or_else(|_| "runtime,timer".to_owned());
    let arms = [
        ("runtime", "clock-runtime"),
        ("timer", "clock-timer"),
        ("none", "clock-none"),
    ];
    std::thread::scope(|scope| {
        for (form, label) in arms {
            if !forms.split(',').any(|named| named.trim() == form) {
                continue;
            }
            let arm = Arm {
                label,
                form,
                a_second,
                seconds,
                interval_s,
                bound_mb,
            };
            scope.spawn(move || an_arm(&arm));
        }
    });
}
