#![cfg(all(
    target_os = "linux",
    feature = "intake-spool",
    feature = "host-os",
    feature = "destination-file",
    feature = "listener-https"
))]

#[path = "service/support.rs"]
mod support;

use std::collections::{BTreeMap, HashSet};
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
use tod::serve::run::{Stepped, Wait, Woke};
use tod::serve::stop::Stop;
use tod::serve::{Host, References};
use tod::stores;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::intake::Arrival;
use tod_core::records::{DeliveryKey, EventKind, EventStatus, TaskState};
use tod_intake_spool::IntakeSpool;
use tod_kernel::PassKind;

use support::Case;

const TOD: &str = env!("CARGO_BIN_EXE_tod");

const CHILD: &str = "child";

const ROLE: &str = "TOD_UNIT_ROLE";

const SIDE: &str = "TOD_UNIT_SIDE";

const TOKEN: &str = "TOD_UNIT_TOKEN";

const CLIENT: &str = "TOD_UNIT_CLIENT";

const KEY: &str = "walk-key";

const CHAIN: &str = "walk-chain";

const ANCHOR: &str = "walk-anchor";

const LEASE_MS: u64 = 30_000;

const POLL: Duration = Duration::from_millis(20);

const SIGKILL: i32 = 9;

fn now_ms() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    let since = since.expect("a clock behind 1970");
    u64::try_from(since.as_millis()).expect("a time in milliseconds")
}

fn knob(name: &str, default: u64) -> u64 {
    let set = std::env::var(name).ok();
    set.and_then(|text| text.parse().ok()).unwrap_or(default)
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
    let hooked = Mutex::new((open(), 0_u64));
    let stops = support::stops(move |stop| {
        let Stop::Stepped(Stepped::Passed(pass)) = stop else {
            return;
        };
        if let PassKind::Ended(cause) = &pass.did {
            let mut hooked = hooked.lock().expect("the notes of the hook");
            let (notes, ended) = &mut *hooked;
            *ended += 1;
            note(notes, &format!("ended {ended} {cause:?}"));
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

const HUNG: &str = "exec /usr/bin/sleep 600\n";

const DEAF: &str = "trap '' TERM\nexec /usr/bin/sleep 600\n";

#[derive(Debug, Clone, Default)]
struct Life {
    pid: u32,
    began: u64,
    ended: u64,
    ends: Vec<u64>,
    last: u64,
    idle: Option<u64>,
    left: Option<String>,
}

impl Life {
    fn tenths(&self) -> Vec<u64> {
        let (count, mut from, mut rates) = (self.ends.len(), self.began, Vec::new());
        for tenth in 1..=10 {
            let (first, last) = (count * (tenth - 1) / 10, count * tenth / 10);
            if last == first {
                continue;
            }
            let to = self.ends[last - 1];
            rates.push((last - first) as u64 * 1_000 / (to - from).max(1));
            from = to;
        }
        rates
    }

    fn tail(&self, count: usize) -> u64 {
        let ends = &self.ends;
        if ends.len() <= count {
            return 0;
        }
        ends[ends.len() - 1] - ends[ends.len() - 1 - count]
    }

    fn gap(&self) -> u64 {
        let gaps = self.ends.windows(2).map(|pair| pair[1] - pair[0]);
        gaps.max().unwrap_or(0)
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
        side.put(
            &format!("answer-{KEY}"),
            &support::answer("SecureString", &keys.key_pem),
        );
        side.put(
            &format!("answer-{CHAIN}"),
            &support::answer("String", &keys.chain_pem),
        );
        side.put(
            &format!("answer-{ANCHOR}"),
            &support::answer("String", &keys.front_pem),
        );
        side.plans(AT_ONCE);
        side
    }

    fn put(&self, name: &str, text: &str) {
        let new = self.dir.join(format!("{name}.new"));
        fs::write(&new, text).expect("a file of the side");
        fs::rename(new, self.dir.join(name)).expect("a file of the side takes its name");
    }

    fn plans(&self, text: &str) {
        for reference in [KEY, CHAIN, ANCHOR] {
            self.put(&format!("plan-{reference}"), text);
        }
    }

    fn text(&self, name: &str) -> String {
        fs::read_to_string(self.dir.join(name)).unwrap_or_default()
    }

    fn calls(&self) -> usize {
        self.text("calls").lines().count()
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
                "ended" => {
                    (life.ended, life.idle) = (life.ended + 1, None);
                    life.ends.push(at);
                }
                "wait" => life.idle = Some(at),
                "left" => life.left = Some(rest.to_owned()),
                _ => {}
            }
        }
        lives
    }

    fn ended(&self) -> u64 {
        self.lives().iter().map(|life| life.ended).sum()
    }

    fn settled(&self, fed: usize) -> bool {
        let lives = self.lives();
        let Some(life) = lives.last() else {
            return false;
        };
        let Some(idle) = life.idle else {
            return false;
        };
        let ended: u64 = lives.iter().map(|life| life.ended).sum();
        ended >= fed as u64 || idle > life.began + LEASE_MS + 1_000
    }
}

fn file(side: &Side, name: &str) -> File {
    let mut options = File::options();
    let file = options.create(true).append(true).open(side.dir.join(name));
    file.expect("a file of the side")
}

fn given(side: &Side, client: &Path) -> Vec<(&'static str, String)> {
    let shown = |path: &Path| path.display().to_string();
    let role = (ROLE, "up".to_owned());
    let (side_dir, token) = ((SIDE, shown(&side.dir)), (TOKEN, side.token.clone()));
    vec![role, side_dir, token, (CLIENT, shown(client))]
}

fn words() -> [&'static str; 4] {
    [CHILD, "--exact", "--nocapture", "--test-threads=1"]
}

fn plain(root: &Path, side: &Side, client: &Path) -> std::process::Child {
    let exe = std::env::current_exe().expect("the test binary's path");
    let mut command = Command::new(exe);
    command
        .args(words())
        .envs(given(side, client))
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
            println!("unit: no user manager answers here, so the case did not run");
        } else {
            println!("unit: mask={}", mask());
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

struct Unit {
    name: String,
}

impl Drop for Unit {
    fn drop(&mut self) {
        let _ = ctl(&["kill", "--signal=KILL", &self.name]);
        let _ = ctl(&["stop", &self.name]);
        let _ = ctl(&["reset-failed", &self.name]);
    }
}

impl Unit {
    fn named(hint: &str, kind: &str) -> String {
        format!("tod-walk-{}-{hint}-{}.{kind}", std::process::id(), now_ms())
    }

    fn service(hint: &str, bounds: &[&str], root: &Path, side: &Side, client: &Path) -> Self {
        let name = Self::named(hint, "service");
        let exe = std::env::current_exe().expect("the test binary's path");
        let mut command = Command::new("systemd-run");
        command.args(["--user", "--quiet", "--no-block", "-p", "Type=exec"]);
        command.args(["-p", &format!("UMask={}", mask())]);
        command.arg(format!("--unit={name}"));
        command.arg(format!("--working-directory={}", root.display()));
        for (stream, name) in [("StandardOutput", "out"), ("StandardError", "err")] {
            let path = side.dir.join(name);
            command.args(["-p", &format!("{stream}=append:{}", path.display())]);
        }
        for bound in bounds {
            command.args(["-p", bound]);
        }
        for (name, value) in given(side, client) {
            command.arg(format!("--setenv={name}={value}"));
        }
        command.arg(exe).args(words()).stdin(Stdio::null());
        let output = command.output().expect("systemd-run runs");
        let said = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "the unit {name} is made: {said}");
        Self { name }
    }

    fn scope(
        hint: &str,
        bounds: &[&str],
        root: &Path,
        side: &Side,
        client: &Path,
    ) -> (Self, std::process::Child) {
        let name = Self::named(hint, "scope");
        let exe = std::env::current_exe().expect("the test binary's path");
        let masked = format!("umask {} && exec \"$@\"", mask());
        let mut command = Command::new("/bin/sh");
        command.args(["-c", &masked, "sh", "systemd-run"]);
        command.args(["--user", "--scope", "--quiet"]);
        command.arg(format!("--unit={name}"));
        for bound in bounds {
            command.args(["-p", bound]);
        }
        command
            .arg("--")
            .arg(exe)
            .args(words())
            .envs(given(side, client))
            .current_dir(root)
            .stdin(Stdio::null())
            .stdout(file(side, "out"))
            .stderr(file(side, "err"));
        let process = command.spawn().expect("systemd-run runs");
        (Self { name }, process)
    }

    fn show(&self) -> BTreeMap<String, String> {
        let names = [
            "ActiveState",
            "SubState",
            "Result",
            "NRestarts",
            "MainPID",
            "ControlGroup",
        ];
        let names = names.join(",");
        let (_, text) = ctl(&["show", &self.name, "-p", &names]);
        let pairs = text.lines().filter_map(|line| line.split_once('='));
        pairs
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
            .collect()
    }

    fn state(&self) -> String {
        let shown = self.show();
        let of = |name: &str| shown.get(name).map_or("-", String::as_str).to_owned();
        let (active, sub, result) = (of("ActiveState"), of("SubState"), of("Result"));
        format!("{active}/{sub}/{result}/restarts={}", of("NRestarts"))
    }
}

impl Unit {
    fn of(&self, name: &str) -> String {
        self.show().remove(name).unwrap_or_default()
    }

    fn stop(&self) -> u128 {
        let began = Instant::now();
        let _ = ctl(&["stop", &self.name]);
        began.elapsed().as_millis()
    }

    fn journal(&self) -> Vec<String> {
        let mut command = Command::new("journalctl");
        command.args(["--user", "-o", "cat", "--no-pager", "-u", &self.name]);
        let output = command.stdin(Stdio::null()).output();
        let text = output.map(|output| String::from_utf8_lossy(&output.stdout).into_owned());
        let text = text.unwrap_or_default();
        let own = |line: &str| line.replace(&self.name, "<unit>");
        text.lines().map(own).collect()
    }

    fn said(&self, word: &str) -> usize {
        let lines = self.journal();
        lines.iter().filter(|line| line.contains(word)).count()
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct Memory {
    current: u64,
    peak: u64,
    anon: u64,
    cache: u64,
    high: u64,
    kills: u64,
}

#[derive(Debug, Clone, Copy, Default)]
struct Sampled {
    first: (u64, u64),
    last: (u64, u64),
    sample: Memory,
    rss: u64,
}

fn memory_in(group: &str) -> Option<Memory> {
    if group.is_empty() {
        return None;
    }
    let read = |name: &str| {
        fs::read_to_string(format!("/sys/fs/cgroup{group}/{name}")).unwrap_or_default()
    };
    let number = |text: &str| text.trim().parse::<u64>().ok();
    let (stat, events) = (read("memory.stat"), read("memory.events"));
    let field = |text: &str, name: &str| {
        let line = text.lines().find_map(|line| line.strip_prefix(name));
        line.and_then(|rest| rest.trim().parse::<u64>().ok())
    };
    Some(Memory {
        current: number(&read("memory.current"))?,
        peak: number(&read("memory.peak"))?,
        anon: field(&stat, "anon ")?,
        cache: field(&stat, "file ")?,
        high: field(&events, "max ").unwrap_or(0),
        kills: field(&events, "oom_kill ").unwrap_or(0),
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
    let process = plain(root, side, &side.client);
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

fn feed(root: &Path, fed: &mut Vec<String>, count: u64) -> u128 {
    let began = Instant::now();
    let spool = IntakeSpool::open(&data(root).join(SPOOL)).expect("the case's spool handle");
    for _ in 0..count {
        let id = format!("unit-{}", fed.len());
        let appended = spool.append(&support::source(), &arrival(&id));
        appended.expect("the append returns");
        fed.push(id);
    }
    began.elapsed().as_millis()
}

struct Rows {
    events: usize,
    tasks: usize,
    done: usize,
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
            "events={} tasks={} done={} open={:?} unhandled={unhandled} unbound={unbound} \
             unheld={unheld} doubled={doubled} missing={missing}",
            self.events, self.tasks, self.done, self.open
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
        open,
        faults: [unhandled, unbound, unheld, doubled, missing.count()],
    }
}

fn status_of(root: &Path) -> String {
    let mut command = Command::new(TOD);
    command.arg("status").arg(data(root)).stdin(Stdio::null());
    let output = command.output().expect("the built binary runs");
    let out = String::from_utf8_lossy(&output.stdout).into_owned();
    let err = String::from_utf8_lossy(&output.stderr).into_owned();
    let source = out.lines().find(|line| line.starts_with("source="));
    let field = |name: &str| {
        let words = source.unwrap_or("").split_whitespace();
        let found = words.filter_map(|word| word.strip_prefix(name)).next();
        found.unwrap_or("-").to_owned()
    };
    let alerts = out.lines().filter(|line| line.starts_with("alert "));
    let shown = data(root).display().to_string();
    format!(
        "code={:?} state={} pending={} alerts={} err={:?}",
        output.status.code(),
        field("state="),
        field("pending="),
        alerts.count(),
        err.trim_end().replace(&shown, "<data>"),
    )
}

fn mask() -> String {
    std::env::var("TOD_UNIT_MASK").unwrap_or_else(|_| "0077".to_owned())
}

fn modes(root: &Path) -> String {
    let mut found = Vec::new();
    support::files_under(&root.join("var/tod"), &mut found);
    let mut counts: BTreeMap<u32, usize> = BTreeMap::new();
    for path in &found {
        if let Ok(held) = fs::symlink_metadata(path) {
            *counts
                .entry(held.permissions().mode() & 0o7777)
                .or_default() += 1;
        }
    }
    let health = fs::symlink_metadata(root.join("var/tod/health.json"));
    let health = health.map_or(0, |held| held.permissions().mode() & 0o7777);
    let counts: Vec<String> = counts
        .iter()
        .map(|(mode, count)| format!("{mode:04o}x{count}"))
        .collect();
    format!("files={} health={health:04o}", counts.join(","))
}

fn rss_kb(pid: &str) -> u64 {
    let text = fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
    let line = text.lines().find_map(|line| line.strip_prefix("VmRSS:"));
    let value = line.and_then(|line| line.split_whitespace().next());
    value.and_then(|value| value.parse().ok()).unwrap_or(0)
}

fn finish(root: &Path, side: &Side, fed: &[String], label: &str) {
    let before = side.lives().len();
    let process = plain(root, side, &side.client);
    until("the last start settles", Duration::from_secs(120), || {
        side.lives().len() > before && side.settled(fed.len())
    });
    ended_by_term(process);
    let rows = rows(root, fed);
    println!("{label}: rows {}", rows.line());
    assert!(rows.whole(fed.len()), "the root's rows: {}", rows.line());
}

fn watch(unit: &Unit, seen: &mut Vec<(u128, String)>, began: Instant, beside: &str) -> String {
    let state = format!("{} {beside}", unit.state());
    if seen.last().is_none_or(|(_, last)| *last != state) {
        seen.push((began.elapsed().as_millis(), state.clone()));
    }
    state
}

fn printed(label: &str, seen: &[(u128, String)]) {
    for (at, state) in seen {
        println!("{label}: unit at_ms={at} {state}");
    }
}

#[test]
fn a_life_under_a_memory_bound_ends_by_a_kill_and_the_lives_behind_it_finish_the_backlog() {
    if !manager() {
        return;
    }
    let (bound, backlog) = (knob("TOD_UNIT_BOUND_MB", 5), knob("TOD_UNIT_BACKLOG", 700));
    let limit = Duration::from_secs(knob("TOD_UNIT_LIMIT_S", 1_200));
    let ahead = knob("TOD_UNIT_AHEAD", 200).min(backlog);
    let (case, held) = (Case::new("unit-life-root"), Case::new("unit-life-side"));
    let (root, side) = (case.root(), Side::new(held.root(), case.root()));
    build(root, &side);
    let mut fed = Vec::new();
    let appended = feed(root, &mut fed, ahead);
    println!("life: bound_mb={bound} backlog={backlog} ahead={ahead} append_ms={appended}");
    let max = format!("MemoryMax={bound}M");
    let policy = std::env::var("TOD_UNIT_POLICY");
    let policy = policy.unwrap_or_else(|_| STEADY_ALWAYS.to_owned());
    let mut bounds = vec![max.as_str(), "MemorySwapMax=0"];
    bounds.extend(policy.split(',').map(str::trim));
    println!("life: policy={policy}");
    let unit = Unit::service("life", &bounds, root, &side, &side.client);
    let (began, mut seen) = (Instant::now(), Vec::new());
    let mut memory: BTreeMap<String, Sampled> = BTreeMap::new();
    let mut judged = Instant::now();
    let (mut trace, mut traced, mut latest) = (Vec::new(), Instant::now(), Memory::default());
    let every = Duration::from_secs(knob("TOD_UNIT_TRACE_S", 5));
    let (whole, halt) = (AtomicBool::new(ahead == backlog), AtomicBool::new(false));
    let (state, fed) = std::thread::scope(|scope| {
        let feeder = scope.spawn(|| {
            let fed_so_far = |fed: &Vec<String>| fed.len() as u64;
            while fed_so_far(&fed) < backlog && !halt.load(Ordering::SeqCst) {
                let standing = fed_so_far(&fed).saturating_sub(side.ended());
                if standing < ahead {
                    let more = (ahead - standing).min(backlog - fed_so_far(&fed));
                    feed(root, &mut fed, more);
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            whole.store(true, Ordering::SeqCst);
            fed
        });
        let state = loop {
            let health = health_of(root);
            let state = watch(&unit, &mut seen, began, &health);
            let shown = unit.show();
            let of = |name: &str| shown.get(name).cloned().unwrap_or_default();
            if let Some(sample) = memory_in(&of("ControlGroup")) {
                let pid = of("MainPID");
                let at = (now_ms(), sample.anon);
                let first = memory.get(&pid).map_or(at, |sampled| sampled.first);
                let rss = rss_kb(&pid);
                latest = sample;
                let sampled = Sampled {
                    first,
                    last: at,
                    sample,
                    rss,
                };
                memory.insert(pid, sampled);
            }
            if state.starts_with("failed") || began.elapsed() > limit {
                break state;
            }
            if judged.elapsed() > Duration::from_secs(1) {
                if whole.load(Ordering::SeqCst) && side.settled(backlog as usize) {
                    break state;
                }
                judged = Instant::now();
                if traced.elapsed() >= every {
                    trace.push((began.elapsed().as_secs(), side.ended(), latest));
                    traced = Instant::now();
                }
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        halt.store(true, Ordering::SeqCst);
        (state, feeder.join().expect("the feeder ends"))
    });
    assert!(
        began.elapsed() <= limit,
        "the backlog stands past {limit:?}"
    );
    let lives = side.lives();
    for (nth, life) in lives.iter().enumerate() {
        let sampled = memory.get(&life.pid.to_string()).copied();
        let sampled = sampled.unwrap_or_default();
        let (sample, rss) = (sampled.sample, sampled.rss);
        let by = |at: u64| life.ends.iter().filter(|end| **end <= at).count() as u64;
        let handled = by(sampled.last.0).saturating_sub(by(sampled.first.0));
        let grown = sampled.last.1.saturating_sub(sampled.first.1);
        println!(
            "life: nth={nth} anon_first={} anon_last={} between={handled} bytes_an_arrival={}",
            sampled.first.1,
            sampled.last.1,
            grown / handled.max(1),
        );
        let next = lives.get(nth + 1).map(|next| next.began - life.last);
        println!(
            "life: nth={nth} ended={} ms={} peak={} current={} anon={} cache={} rss_kb={rss} \
             at_max={} kills={} left={:?} next_entry_ms={next:?} a_second_by_tenth={:?} \
             ms_of_last_10_100_1000={:?} longest_gap_ms={}",
            life.ended,
            life.ends.last().unwrap_or(&life.began) - life.began,
            sample.peak,
            sample.current,
            sample.anon,
            sample.cache,
            sample.high,
            sample.kills,
            life.left,
            life.tenths(),
            [life.tail(10), life.tail(100), life.tail(1_000)],
            life.gap(),
        );
    }
    let mut before = (0, 0);
    for (at, ended, sample) in &trace {
        let rate = (ended - before.1) * 10 / (at - before.0).max(1);
        println!(
            "life: trace at_s={at} ended={ended} tenths_a_second={rate} current={} anon={} \
             cache={} at_max={}",
            sample.current, sample.anon, sample.cache, sample.high,
        );
        before = (*at, *ended);
    }
    printed("life", &seen);
    let (health, lines) = (health_of(root), side.lines());
    let stopped = unit.stop();
    println!(
        "life: lives={} lines={lines} unit={state} took_ms={} stop_ms={stopped} oom_lines={} \
         health={health} status={} modes {}",
        lives.len(),
        began.elapsed().as_millis(),
        unit.said("OOM killer"),
        status_of(root),
        modes(root),
    );
    assert!(state.starts_with("active"), "the unit gave up: {state}");
    assert_eq!(lives.len(), lines, "each life printed its start line");
    let left = lives.iter().filter(|life| life.left.is_some()).count();
    assert_eq!(left, 0, "no start ended by itself");
    let rows = rows(root, &fed);
    println!("life: rows {}", rows.line());
    assert!(rows.whole(fed.len()), "the root's rows: {}", rows.line());
    drop(unit);
    case.finish();
    held.finish();
}

const PAGE: u64 = 64;

#[test]
fn a_start_under_a_bound_below_its_need_is_killed_and_a_larger_bound_handles_a_page() {
    if !manager() {
        return;
    }
    let list = std::env::var("TOD_UNIT_SMALL_KB").unwrap_or_else(|_| "2048,8192,32768".to_owned());
    let bounds = list
        .split(',')
        .filter_map(|kb| kb.trim().parse::<u64>().ok());
    let (case, held) = (Case::new("unit-small-root"), Case::new("unit-small-side"));
    let (root, side) = (case.root(), Side::new(held.root(), case.root()));
    build(root, &side);
    let mut fed = Vec::new();
    for bound in bounds {
        feed(root, &mut fed, 2 * PAGE);
        let (before, lines) = (side.lives().len(), side.lines());
        let max = format!("MemoryMax={bound}K");
        let bounds = [max.as_str(), "MemorySwapMax=0"];
        let (unit, mut process) = Unit::scope("small", &bounds, root, &side, &side.client);
        let (began, mut sample, group) = (Instant::now(), Memory::default(), OnceLock::new());
        let page = |side: &Side| {
            let lives = side.lives();
            lives.len() > before && lives.last().is_some_and(|life| life.ended >= PAGE)
        };
        let exit = loop {
            if let Some(status) = process.try_wait().expect("the child's state") {
                break Some(status);
            }
            if group.get().is_none() {
                let found = unit.of("ControlGroup");
                if !found.is_empty() {
                    let _ = group.set(found);
                }
            }
            if let Some(read) = group.get().and_then(|group| memory_in(group)) {
                sample = read;
            }
            if page(&side) {
                break None;
            }
            assert!(
                began.elapsed() < Duration::from_secs(120),
                "no page, no end"
            );
            std::thread::sleep(Duration::from_millis(2));
        };
        let took = began.elapsed().as_millis();
        let state = unit.state();
        let life = side.lives().get(before).cloned().unwrap_or_default();
        println!(
            "small: bound_kb={bound} exit={exit:?} ms={took} entry={} line={} ended={} unit={state} \
             peak={} anon={} cache={} at_max={} kills={} oom_lines={} health={}",
            side.lives().len() - before,
            side.lines() - lines,
            life.ended,
            sample.peak,
            sample.anon,
            sample.cache,
            sample.high,
            sample.kills,
            unit.said("OOM killer"),
            health_of(root),
        );
        match exit {
            None => ended_by_term(process),
            Some(status) => assert_eq!(status.signal(), Some(SIGKILL), "the end: {status}"),
        }
        drop(unit);
    }
    finish(root, &side, &fed, "small");
    case.finish();
    held.finish();
}

fn open_files(pid: &str) -> usize {
    let listed = fs::read_dir(format!("/proc/{pid}/fd"));
    listed.map_or(0, Iterator::count)
}

#[test]
fn a_start_under_a_bound_on_open_files_ends_by_itself_or_handles_a_page() {
    if !manager() {
        return;
    }
    let list = std::env::var("TOD_UNIT_FILES").unwrap_or_else(|_| "8,64".to_owned());
    let bounds = list
        .split(',')
        .filter_map(|count| count.trim().parse::<u64>().ok());
    let (case, held) = (Case::new("unit-files-root"), Case::new("unit-files-side"));
    let (root, side) = (case.root(), Side::new(held.root(), case.root()));
    build(root, &side);
    let mut fed = Vec::new();
    for bound in bounds {
        feed(root, &mut fed, 2 * PAGE);
        let (before, lines, said) = (side.lives().len(), side.lines(), side.text("err").len());
        let limit = format!("LimitNOFILE={bound}");
        let unit = Unit::service("files", &[&limit], root, &side, &side.client);
        let (began, mut seen, mut most) = (Instant::now(), Vec::new(), 0);
        let outcome = loop {
            let state = watch(&unit, &mut seen, began, "");
            most = most.max(open_files(&unit.of("MainPID")));
            let lives = side.lives();
            let life = lives.get(before);
            if life.is_some_and(|life| life.ended >= PAGE) {
                break "page";
            }
            let left = life.is_some_and(|life| life.left.is_some());
            let rests = state.starts_with("inactive") && began.elapsed() > Duration::from_secs(2);
            if left || state.starts_with("failed") || rests {
                break "ended";
            }
            assert!(began.elapsed() < Duration::from_secs(60), "no page, no end");
            std::thread::sleep(POLL);
        };
        let life = side.lives().get(before).cloned().unwrap_or_default();
        let err = side.text("err");
        let last = err[said.min(err.len())..].lines().last().unwrap_or("");
        println!(
            "files: bound={bound} outcome={outcome} ms={} line={} ended={} left={:?} \
             most_open={most} unit={} health={} err_bytes={} err_last={last:?}",
            began.elapsed().as_millis(),
            side.lines() - lines,
            life.ended,
            life.left,
            unit.state(),
            health_of(root),
            err.len() - said.min(err.len()),
        );
        unit.stop();
        drop(unit);
    }
    finish(root, &side, &fed, "files");
    case.finish();
    held.finish();
}

fn left_in(root: &Path) -> Vec<String> {
    let home = root.join("var/tod/client");
    let mut found = Vec::new();
    for entry in fs::read_dir("/proc").into_iter().flatten().flatten() {
        let numbered = entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.bytes().all(|byte| byte.is_ascii_digit()));
        if numbered && fs::read_link(entry.path().join("cwd")).is_ok_and(|cwd| cwd == home) {
            let comm = fs::read_to_string(entry.path().join("comm")).unwrap_or_default();
            found.push(comm.trim().to_owned());
        }
    }
    found
}

fn stop_in_a_drain() {
    let (case, held) = (Case::new("unit-drain-root"), Case::new("unit-drain-side"));
    let (root, side) = (case.root(), Side::new(held.root(), case.root()));
    build(root, &side);
    let mut fed = Vec::new();
    feed(root, &mut fed, knob("TOD_UNIT_DRAIN", 600));
    let bounds = ["TimeoutStopSec=5s", "Restart=always"];
    let unit = Unit::service("drain", &bounds, root, &side, &side.client);
    until("a third of the drain", Duration::from_secs(120), || {
        side.ended() * 3 >= fed.len() as u64
    });
    let (pid, ended, lives) = (unit.of("MainPID"), side.ended(), side.lives().len());
    let rss = rss_kb(&pid);
    let stopped = unit.stop();
    let alive = Path::new(&format!("/proc/{pid}")).exists();
    std::thread::sleep(Duration::from_millis(1_500));
    let later = side.lives().len() - lives;
    println!(
        "stop: arm=drain ended={ended} rss_kb={rss} stop_ms={stopped} unit={} alive={alive} \
         lives_behind_the_stop={later} health={} status={} modes {}",
        unit.state(),
        health_of(root),
        status_of(root),
        modes(root),
    );
    assert!(stopped < 5_000 && !alive, "the stop waited: {stopped} ms");
    assert_eq!(
        later, 0,
        "a stop by the manager stands under Restart=always"
    );
    drop(unit);
    finish(root, &side, &fed, "stop drain");
    case.finish();
    held.finish();
}

fn stop_in_a_read(arm: &'static str, plan: &str, timeout_s: u64) {
    let (case, held) = (Case::new("unit-read-root"), Case::new("unit-read-side"));
    let (root, side) = (case.root(), Side::new(held.root(), case.root()));
    build(root, &side);
    let mut fed = Vec::new();
    feed(root, &mut fed, 2);
    side.put(&format!("plan-{KEY}"), plan);
    let calls = side.calls();
    let timeout = format!("TimeoutStopSec={timeout_s}s");
    let unit = Unit::service(arm, &[&timeout], root, &side, &side.client);
    until("the read of the key", Duration::from_secs(30), || {
        side.calls() > calls
    });
    std::thread::sleep(Duration::from_millis(500));
    let (pid, health, status) = (unit.of("MainPID"), health_of(root), status_of(root));
    let before = left_in(root);
    let stopped = unit.stop();
    let alive = Path::new(&format!("/proc/{pid}")).exists();
    let (state, left) = (unit.state(), left_in(root));
    println!(
        "stop: arm={arm} timeout_s={timeout_s} at_read health={health} status={status} \
         client={before:?}"
    );
    println!(
        "stop: arm={arm} stop_ms={stopped} unit={state} alive={alive} left={left:?} \
         timeout_lines={} health={} status={}",
        unit.said("timed out"),
        health_of(root),
        status_of(root),
    );
    assert!(
        !alive && left.is_empty(),
        "the stop left a process: {left:?}"
    );
    let waited = u128::from(timeout_s) * 1_000;
    if plan == DEAF {
        assert!(stopped >= waited, "the stop ended ahead of its timeout");
    } else {
        assert!(stopped < waited, "the stop waited out its timeout");
    }
    drop(unit);
    side.plans(AT_ONCE);
    finish(root, &side, &fed, arm);
    case.finish();
    held.finish();
}

fn a_signal_by_hand(arm: &'static str, policy: &str, signal: i32, back: bool) {
    let (case, held) = (Case::new("unit-hand-root"), Case::new("unit-hand-side"));
    let (root, side) = (case.root(), Side::new(held.root(), case.root()));
    build(root, &side);
    let mut fed = Vec::new();
    feed(root, &mut fed, 2);
    let before = side.lives().len();
    let unit = Unit::service(arm, &[policy], root, &side, &side.client);
    until(
        "the unit's first life settles",
        Duration::from_secs(60),
        || side.lives().len() > before && side.settled(fed.len()),
    );
    let pid: u32 = unit.of("MainPID").parse().expect("the unit's main process");
    let lines = side.lines();
    assert!(support::signal(pid, signal), "the signal is sent");
    let (began, mut seen) = (Instant::now(), Vec::new());
    let watched = Duration::from_secs(if back { 20 } else { 3 });
    while began.elapsed() < watched && !(back && side.lines() > lines) {
        watch(&unit, &mut seen, began, &health_of(root));
        std::thread::sleep(POLL);
    }
    let lives = side.lives().len() - before;
    println!(
        "hand: arm={arm} {policy} signal={signal} lives={lives} unit={} health={} status={}",
        unit.state(),
        health_of(root),
        status_of(root),
    );
    printed(&format!("hand {arm}"), &seen);
    assert_eq!(lives, 1 + usize::from(back), "the lives behind the signal");
    drop(unit);
    finish(root, &side, &fed, arm);
    case.finish();
    held.finish();
}

#[test]
fn a_units_stop_ends_the_service_at_once_and_waits_out_a_client_that_ignores_it() {
    if !manager() {
        return;
    }
    std::thread::scope(|arms| {
        arms.spawn(stop_in_a_drain);
        arms.spawn(|| stop_in_a_read("read", HUNG, 5));
        arms.spawn(|| stop_in_a_read("read-deaf", DEAF, 3));
        arms.spawn(|| a_signal_by_hand("term-on-failure", "Restart=on-failure", 15, false));
        arms.spawn(|| a_signal_by_hand("kill-on-failure", "Restart=on-failure", 9, true));
        arms.spawn(|| a_signal_by_hand("term-always", "Restart=always", 15, true));
    });
}

const QUICK: [&str; 4] = [
    "Restart=on-failure",
    "RestartSec=100ms",
    "StartLimitIntervalSec=10s",
    "StartLimitBurst=5",
];

const SPACED: [&str; 4] = [
    "Restart=always",
    "RestartSec=3s",
    "StartLimitIntervalSec=10s",
    "StartLimitBurst=5",
];

const STEADY_ALWAYS: &str = "Restart=always,RestartSec=5s,StartLimitIntervalSec=0";

const STEADY: [&str; 3] = [
    "Restart=on-failure",
    "RestartSec=5s",
    "StartLimitIntervalSec=0",
];

fn held_word(root: &Path) -> (std::process::Child, std::io::PipeReader) {
    let (reader, writer) = std::io::pipe().expect("a pipe");
    support::fill(&writer);
    let mut word = Command::new(TOD);
    word.arg("status").arg(data(root)).stdin(Stdio::null());
    word.stdout(writer).stderr(Stdio::null());
    let process = word.spawn().expect("the built binary runs");
    std::thread::sleep(Duration::from_millis(500));
    (process, reader)
}

fn a_loop(arm: &'static str, bounds: &[&str], cause: &str, hold: Duration, back: bool) {
    let (case, held) = (Case::new("unit-loop-root"), Case::new("unit-loop-side"));
    let (root, side) = (case.root(), Side::new(held.root(), case.root()));
    build(root, &side);
    let mut fed = Vec::new();
    feed(root, &mut fed, 2);
    let mut word = None;
    let client = match cause {
        "absent" => side.dir.join("client-away"),
        "late" => {
            side.put(&format!("plan-{KEY}"), HUNG);
            side.client.clone()
        }
        "word" => {
            word = Some(held_word(root));
            side.client.clone()
        }
        _ => side.client.clone(),
    };
    let (before, lines) = (side.lives().len(), side.lines());
    let unit = Unit::service(arm, bounds, root, &side, &client);
    let (began, mut seen) = (Instant::now(), Vec::new());
    while began.elapsed() < hold {
        watch(&unit, &mut seen, began, &health_of(root));
        std::thread::sleep(POLL);
    }
    let gave_up = (!back).then(|| {
        until("the unit gives up", Duration::from_secs(60), || {
            watch(&unit, &mut seen, began, &health_of(root)).starts_with("failed")
        });
        seen.last().map_or(0, |(at, _)| *at)
    });
    let lives = side.lives();
    let starts = lives.len() - before;
    let lefts = lives[before..].iter();
    let lefts: Vec<String> = lefts.filter_map(|life| life.left.clone()).collect();
    println!(
        "loop: arm={arm} cause={cause} held_ms={} gave_up_ms={gave_up:?} starts={starts} \
         left={lefts:?} unit={} health={} status={}",
        began.elapsed().as_millis(),
        unit.state(),
        health_of(root),
        status_of(root),
    );
    match cause {
        "absent" => {
            fs::copy(&side.client, &client).expect("the client comes back");
        }
        "late" => side.plans(AT_ONCE),
        "word" => {
            let (mut process, reader) = word.take().expect("the word that stands");
            let _ = process.kill();
            let _ = process.wait();
            drop(reader);
        }
        _ => {
            let (set, _) = ctl(&["set-property", &unit.name, "MemoryMax=infinity"]);
            println!("loop: arm={arm} the bound is lifted on the unit: {set}");
        }
    }
    let lifted = Instant::now();
    let came = loop {
        watch(&unit, &mut seen, began, &health_of(root));
        if side.lines() > lines {
            break Some(lifted.elapsed().as_millis());
        }
        if lifted.elapsed() > Duration::from_secs(12) {
            break None;
        }
        std::thread::sleep(POLL);
    };
    println!(
        "loop: arm={arm} lifted came_back_ms={came:?} starts={} unit={} repeated_lines={} \
         health={} status={}",
        side.lives().len() - before,
        unit.state(),
        unit.said("repeated too quickly"),
        health_of(root),
        status_of(root),
    );
    printed(&format!("loop {arm}"), &seen);
    assert_eq!(came.is_some(), back, "the unit behind the cause: {arm}");
    if came.is_none() {
        let (started, _) = ctl(&["start", &unit.name]);
        let limit = Duration::from_secs(20);
        let lined = started.then(|| until("the start by hand", limit, || side.lines() > lines));
        println!(
            "loop: arm={arm} by_hand started={started} line_ms={lined:?} unit={} health={}",
            unit.state(),
            health_of(root),
        );
        assert!(started, "a start by hand behind the limit's interval");
    }
    until("the unit's life settles", Duration::from_secs(60), || {
        side.settled(fed.len())
    });
    let stopped = unit.stop();
    println!("loop: arm={arm} stop_ms={stopped}");
    drop(unit);
    finish(root, &side, &fed, arm);
    case.finish();
    held.finish();
}

#[test]
fn a_restart_loop_ends_the_unit_at_its_start_limit_and_a_spaced_one_comes_back() {
    if !manager() {
        return;
    }
    let (short, long) = (Duration::from_secs(3), Duration::from_secs(7));
    let small = [QUICK[0], QUICK[1], QUICK[2], QUICK[3], "MemoryMax=2M"];
    std::thread::scope(|arms| {
        arms.spawn(|| a_loop("absent-quick", &QUICK, "absent", short, false));
        arms.spawn(|| a_loop("absent-spaced", &SPACED, "absent", long, true));
        arms.spawn(|| a_loop("late-quick", &QUICK, "late", Duration::from_secs(16), true));
        arms.spawn(|| a_loop("word-quick", &QUICK, "word", short, false));
        arms.spawn(|| a_loop("word-spaced", &SPACED, "word", long, true));
        arms.spawn(|| a_loop("bound-quick", &small, "bound", short, false));
        let steady = Duration::from_secs(12);
        let bound = [STEADY[0], STEADY[1], STEADY[2], "MemoryMax=2M"];
        arms.spawn(move || a_loop("absent-steady", &STEADY, "absent", steady, true));
        arms.spawn(move || a_loop("bound-steady", &bound, "bound", steady, true));
    });
}
