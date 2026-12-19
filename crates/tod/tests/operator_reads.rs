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
use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tod::serve::host::HostFns;
use tod::serve::layout::SPOOL;
use tod::serve::run::{Stepped, Wait, Woke};
use tod::serve::stop::Stop;
use tod::serve::{Host, References};
use tod::stores;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::intake::Arrival;
use tod_core::records::{DeliveryKey, EventKind, EventStatus, TaskState, Timestamp};
use tod_intake_spool::IntakeSpool;
use tod_kernel::PassKind;
use tod_store_sqlite::HostClock;

use support::Case;

const TOD: &str = env!("CARGO_BIN_EXE_tod");

const CHILD: &str = "child";

const UP: &str = "up";

const SIDE: &str = "TOD_WALK_SIDE";

const CLIENT: &str = "TOD_WALK_CLIENT";

const NAMES: &str = "TOD_WALK_NAMES";

const FAST: &str = "TOD_WALK_FAST";

const HOLD_AT: &str = "TOD_WALK_HOLD_AT";

const REST: Duration = Duration::from_millis(1_500);

const KEY: &str = "walk-key";

const CHAIN: &str = "walk-chain";

const ANCHOR: &str = "walk-anchor";

const LIMIT: Duration = Duration::from_secs(120);

const POLL: Duration = Duration::from_micros(500);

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

fn offset(side: &Path) -> i64 {
    let text = fs::read_to_string(side.join("clock")).unwrap_or_default();
    text.trim().parse().unwrap_or(0)
}

fn made_clock(side: &Path, fast: &Arc<AtomicU64>) -> HostClock {
    let (side, fast) = (side.to_path_buf(), Arc::clone(fast));
    Arc::new(move || {
        let host = tod_store_sqlite::system_clock().as_millis();
        let moved = host.saturating_add_signed(offset(&side));
        Timestamp::from_millis(moved.saturating_add(fast.load(Ordering::SeqCst)))
    })
}

fn names() -> References {
    let names = std::env::var(NAMES).expect("the parent names the references");
    let [key, chain, anchor]: [Option<String>; 3] =
        serde_json::from_str(&names).expect("three references");
    References { key, chain, anchor }
}

#[test]
fn child() {
    let Some((_, words)) = support::role() else {
        return;
    };
    let root = std::env::current_dir().expect("the child's working directory");
    let side = PathBuf::from(std::env::var_os(SIDE).expect("the parent names the side"));
    let open = || {
        let mut options = File::options();
        let file = options.create(true).append(true).open(side.join("notes"));
        file.expect("the notes file opens")
    };
    let fast = Arc::new(AtomicU64::new(0));
    let (mut waits, mut waited, mut left) = (open(), 0_u64, knob(FAST, 0));
    let moved = Arc::clone(&fast);
    let wait: Wait = Box::new(move |period| {
        if waited == 0 {
            note(&mut waits, "first-wait");
        }
        waited += 1;
        if left == 0 {
            std::thread::sleep(period);
            return Woke::Again;
        }
        let period = u64::try_from(period.as_millis()).expect("a period in milliseconds");
        moved.fetch_add(period, Ordering::SeqCst);
        left -= 1;
        if left.is_multiple_of(8_640) {
            note(&mut waits, &format!("fast {waited}"));
        }
        if left == 0 {
            note(&mut waits, &format!("fast-done {waited}"));
            return Woke::Done;
        }
        Woke::Again
    });
    let hold_at = knob(HOLD_AT, 0);
    let hooked = std::sync::Mutex::new((open(), 0_u64, 0_u64));
    let stops = support::stops(move |stop| {
        let Stop::Stepped(Stepped::Passed(pass)) = stop else {
            return;
        };
        let mut hooked = hooked.lock().expect("the notes of the hook");
        let (notes, claimed, ended) = &mut *hooked;
        match &pass.did {
            PassKind::Claimed => {
                *claimed += 1;
                if *claimed == hold_at {
                    note(notes, "claimed");
                    std::thread::sleep(REST);
                }
            }
            PassKind::Ended(cause) => {
                *ended += 1;
                note(notes, &format!("ended {ended} {cause:?}"));
            }
            PassKind::Idle | PassKind::Quiet | PassKind::Started | PassKind::Relayed(_) => {}
        }
    });
    let host = Host {
        store_clock: made_clock(&side, &fast),
        wait,
        stops,
        fns: HostFns::system(),
        read_deadline: tod::serve::READ_DEADLINE,
        read_wait: Box::new(tod_reference_reader::Ended::within),
    };
    let client = PathBuf::from(std::env::var_os(CLIENT).expect("the parent names the client"));
    note(&mut open(), "entry");
    let status = tod::serve::entry(words, &root, host, names(), &client);
    note(&mut open(), &format!("left {status}"));
    std::process::exit(i32::from(status));
}

const AT_ONCE: &str = "exec /bin/cat \"$dir/answer-$name\"\n";

const HUNG: &str = "exec /usr/bin/sleep 600\n";

fn late(seconds: &str) -> String {
    format!("/usr/bin/sleep {seconds}\n{AT_ONCE}")
}

fn ends_at(status: u8) -> String {
    format!("/bin/cat \"$dir/answer-$name\"\nexit {status}\n")
}

struct Side {
    dir: PathBuf,
    client: PathBuf,
    keys: support::Keys,
    read: usize,
}

impl Side {
    fn new(dir: &Path) -> Self {
        let text = dir.to_str().expect("a UTF-8 scratch path");
        assert!(
            !text.contains(['\'', '"', '$', '`', '\\']),
            "the scratch path quotes plainly: {text}"
        );
        let client = dir.join("client");
        let script = format!(
            "#!/bin/sh\nfor name; do :; done\ndir='{text}'\n\
             printf '%s %s %s\\n' \"$$\" \"$name\" \"$EPOCHREALTIME\" >> \"$dir/calls\"\n\
             printf '%s|%s|%s\\n' \"$HOME\" \"$PWD\" \"$*\" > \"$dir/seen-$name\"\n\
             export -p > \"$dir/env-$name\"\n\
             . \"$dir/plan-$name\"\n"
        );
        fs::write(&client, script).expect("the made client");
        fs::set_permissions(&client, fs::Permissions::from_mode(0o700)).expect("the client runs");
        let side = Self {
            dir: dir.to_path_buf(),
            client,
            keys: support::keys(),
            read: 0,
        };
        side.good();
        side
    }

    fn put(&self, name: &str, text: &str) {
        fs::write(self.dir.join(name), text).expect("a file of the side");
    }

    fn plan(&self, reference: &str, text: &str) {
        self.put(&format!("plan-{reference}"), text);
    }

    fn answer(&self, reference: &str, text: &str) {
        self.put(&format!("answer-{reference}"), text);
    }

    fn good(&self) {
        let keys = &self.keys;
        self.answer(KEY, &support::answer("SecureString", &keys.key_pem));
        self.answer(CHAIN, &support::answer("String", &keys.chain_pem));
        self.answer(ANCHOR, &support::answer("String", &keys.front_pem));
        for reference in [KEY, CHAIN, ANCHOR] {
            self.plan(reference, AT_ONCE);
        }
    }

    fn calls(&mut self) -> Vec<String> {
        let text = fs::read_to_string(self.dir.join("calls")).unwrap_or_default();
        let lines: Vec<&str> = text.lines().collect();
        let new = lines[self.read.min(lines.len())..].iter();
        let new = new.map(|line| line.split(' ').nth(1).unwrap_or("-").to_owned());
        let new: Vec<String> = new.collect();
        self.read = lines.len();
        new
    }

    fn notes(&self) -> Vec<(u64, String)> {
        let text = fs::read_to_string(self.dir.join("notes")).unwrap_or_default();
        let split = |line: &str| {
            let (at, rest) = line.split_once(' ')?;
            Some((at.parse().ok()?, rest.to_owned()))
        };
        text.lines().filter_map(split).collect()
    }

    fn ended(&self) -> u64 {
        let ended = |(_, text): &(u64, String)| text.starts_with("ended ");
        self.notes().iter().filter(|line| ended(line)).count() as u64
    }

    fn noted(&self, word: &str) -> usize {
        let notes = self.notes();
        notes.iter().filter(|(_, text)| text == word).count()
    }

    fn clock(&self, offset: i64) {
        self.put("clock.new", &format!("{offset}\n"));
        fs::rename(self.dir.join("clock.new"), self.dir.join("clock")).expect("the clock is set");
    }
}

struct Run {
    process: std::process::Child,
    began: Instant,
    out: PathBuf,
    health: PathBuf,
    seen: Vec<(u128, String)>,
    lined: Option<u128>,
}

impl Drop for Run {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

fn health_of(path: &Path) -> String {
    let Ok(text) = fs::read_to_string(path) else {
        return "absent".to_owned();
    };
    let Ok(line) = serde_json::from_str::<serde_json::Value>(&text) else {
        return "unread".to_owned();
    };
    let word = |name: &str| line[name].as_str().unwrap_or("-").to_owned();
    format!("{}/{}/{}", word("status"), word("reason"), line["pid"])
}

fn spawn(root: &Path, side: &Side, client: &Path, names: [Option<&str>; 3]) -> Command {
    let mut command = support::rerun(CHILD, UP, root, &support::LINE);
    let names = serde_json::to_string(&names).expect("the references encode");
    command
        .env(SIDE, &side.dir)
        .env(CLIENT, client)
        .env(NAMES, names)
        .env_remove(FAST)
        .env_remove(HOLD_AT);
    command
}

impl Run {
    fn start(mut command: Command, root: &Path, side: &Side) -> Self {
        let (out, err) = (side.dir.join("out"), side.dir.join("err"));
        let file = |path: &Path| File::create(path).expect("a file of the side");
        command
            .stdin(Stdio::null())
            .stdout(file(&out))
            .stderr(file(&err));
        let began = Instant::now();
        let process = command.spawn().expect("the child runs");
        Self {
            process,
            began,
            out,
            health: root.join("var/tod/health.json"),
            seen: Vec::new(),
            lined: None,
        }
    }

    fn look(&mut self) {
        let at = self.began.elapsed().as_millis();
        let health = health_of(&self.health);
        if self.seen.last().is_none_or(|(_, last)| *last != health) {
            self.seen.push((at, health));
        }
        if self.lined.is_none() {
            let text = fs::read_to_string(&self.out).unwrap_or_default();
            if text.lines().any(|line| support::started(line).is_some()) && text.ends_with('\n') {
                self.lined = Some(at);
            }
        }
    }

    fn settle(&mut self) -> Option<(u128, std::process::ExitStatus)> {
        loop {
            self.look();
            let ended = self.process.try_wait().expect("the child's state");
            if let Some(status) = ended {
                let at = self.began.elapsed().as_millis();
                self.look();
                return Some((at, status));
            }
            if self.lined.is_some() {
                return None;
            }
            assert!(self.began.elapsed() < LIMIT, "a start past {LIMIT:?}");
            std::thread::sleep(POLL);
        }
    }

    fn stop(mut self) -> u128 {
        let began = Instant::now();
        let pid = self.process.id();
        assert!(support::signal(pid, support::SIGTERM), "the signal is sent");
        let status = self.process.wait().expect("the child is reaped");
        let took = began.elapsed().as_micros();
        assert_eq!(
            status.signal(),
            Some(support::SIGTERM),
            "the stop: {status}"
        );
        took
    }

    fn health_line(&self) -> String {
        let seen = self.seen.iter();
        let seen: Vec<String> = seen.map(|(at, health)| format!("{at}:{health}")).collect();
        seen.join(",")
    }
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

fn append(data: &Path, ids: &[String]) {
    let spool = IntakeSpool::open(&data.join(SPOOL)).expect("the case's spool handle");
    for id in ids {
        let appended = spool.append(&support::source(), &arrival(id));
        appended.expect("the append returns");
    }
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

fn rows(data: &Path, fed: &[String]) -> Rows {
    let opened = stores::open_on(data, tod::load::host_clock()).expect("the stores open");
    let events = support::events(&opened.records);
    let tasks = support::tasks(&opened.records);
    let done = |task: &&tod_core::records::Task| task.state == TaskState::Done;
    let done: Vec<String> = tasks
        .iter()
        .filter(done)
        .map(|t| t.id.to_string())
        .collect();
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

struct Said {
    code: Option<i32>,
    out: String,
    err: String,
    took: u128,
}

fn say(word: &str, data: &Path) -> Said {
    let mut command = Command::new(TOD);
    command.arg(word).arg(data).stdin(Stdio::null());
    let began = Instant::now();
    let output = command.output().expect("the built binary runs");
    let took = began.elapsed().as_micros();
    let shown = data.to_str().expect("a UTF-8 case path");
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).replace(shown, "<data>");
    Said {
        code: output.status.code(),
        out: text(&output.stdout),
        err: text(&output.stderr),
        took,
    }
}

fn field<'a>(text: &'a str, name: &str) -> &'a str {
    let found = text
        .split_whitespace()
        .find_map(|word| word.strip_prefix(name));
    found.unwrap_or("-")
}

fn status_of(data: &Path) -> String {
    let said = say("status", data);
    let source = said.out.lines().find(|line| line.starts_with("source="));
    let source = source.unwrap_or("-");
    let alerts = said.out.lines().filter(|line| line.starts_with("alert "));
    let alerts: Vec<&str> = alerts.map(|line| field(line, "kind=")).collect();
    format!(
        "code={:?} state={} pending={} oldest_ms={} checked_ms={} alerts={alerts:?} err={:?} us={}",
        said.code,
        field(source, "state="),
        field(source, "pending="),
        field(source, "oldest_pending_age_ms="),
        field(source, "last_good_check_age_ms="),
        said.err.trim_end(),
        said.took,
    )
}

fn left_in(home: &Path) -> Vec<String> {
    let mut found = Vec::new();
    for entry in fs::read_dir("/proc").into_iter().flatten().flatten() {
        let name = entry.file_name();
        let Some(pid) = name.to_str().and_then(|name| name.parse::<u32>().ok()) else {
            continue;
        };
        if fs::read_link(entry.path().join("cwd")).is_ok_and(|cwd| cwd == home) {
            let comm = fs::read_to_string(entry.path().join("comm")).unwrap_or_default();
            found.push(comm.trim().to_owned());
            support::signal(pid, SIGKILL);
        }
    }
    found
}

fn listed(home: &Path) -> Vec<String> {
    let mut found = Vec::new();
    support::files_under(home, &mut found);
    let names = found
        .iter()
        .map(|path| path.strip_prefix(home).unwrap_or(path));
    let mut names: Vec<String> = names.map(|name| name.display().to_string()).collect();
    names.sort();
    names
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Expect {
    Good,
    Up(&'static str),
    Ends(&'static str),
    Cut,
}

struct Made {
    plans: Vec<(&'static str, String)>,
    answers: Vec<(&'static str, String)>,
    client: Option<PathBuf>,
    names: [Option<&'static str>; 3],
    act: Option<fn(&Path)>,
    undo: Option<fn(&Path)>,
    stop_at: Option<Duration>,
    trust: Option<String>,
}

impl Default for Made {
    fn default() -> Self {
        Self {
            plans: Vec::new(),
            answers: Vec::new(),
            client: None,
            names: [Some(KEY), Some(CHAIN), Some(ANCHOR)],
            act: None,
            undo: None,
            stop_at: None,
            trust: None,
        }
    }
}

fn dated_chain(pem: &str) -> Made {
    Made {
        trust: Some(pem.to_owned()),
        ..answers(&[(CHAIN, &support::answer("String", pem))])
    }
}

fn plans(plans: &[(&'static str, &str)]) -> Made {
    let plans = plans.iter().map(|(name, text)| (*name, (*text).to_owned()));
    Made {
        plans: plans.collect(),
        ..Made::default()
    }
}

fn answers(answers: &[(&'static str, &str)]) -> Made {
    let answers = answers.iter();
    let answers = answers.map(|(name, text)| (*name, (*text).to_owned()));
    Made {
        answers: answers.collect(),
        ..Made::default()
    }
}

fn client(path: PathBuf) -> Made {
    Made {
        client: Some(path),
        ..Made::default()
    }
}

fn acts(act: fn(&Path), undo: fn(&Path)) -> Made {
    Made {
        act: Some(act),
        undo: Some(undo),
        ..Made::default()
    }
}

fn caller(keys: &support::Keys, trust: Option<&str>) -> Arc<rustls::ClientConfig> {
    use rustls::pki_types::pem::PemObject;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer};
    let mut roots = rustls::RootCertStore::empty();
    roots.add(keys.authority.clone()).expect("the authority");
    if let Some(pem) = trust {
        let made = CertificateDer::from_pem_slice(pem.as_bytes());
        roots.add(made.expect("a certificate")).expect("a root");
    }
    #[expect(
        deprecated,
        reason = "the cases' client runs on the listener's one provider"
    )]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("the versions")
        .with_root_certificates(roots);
    let chain = CertificateDer::from_pem_slice(keys.front_pem.as_bytes());
    let key = PrivateKeyDer::from_pem_slice(keys.front_key_pem.as_bytes());
    let config =
        config.with_client_auth_cert(vec![chain.expect("a certificate")], key.expect("a key"));
    Arc::new(config.expect("the client's certificate"))
}

struct Walk {
    root: PathBuf,
    data: PathBuf,
    home: PathBuf,
    side: Side,
    fed: Vec<String>,
    nth: usize,
}

impl Walk {
    fn over(root: &Path, side: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            data: root.join("var/tod/data"),
            home: root.join("var/tod/client"),
            side: Side::new(side),
            fed: Vec::new(),
            nth: 0,
        }
    }

    fn feed(&mut self, count: usize) {
        if !self.data.join(SPOOL).is_dir() {
            return;
        }
        let ids = (0..count).map(|nth| format!("r{:03}-{nth}", self.nth));
        let ids: Vec<String> = ids.collect();
        append(&self.data, &ids);
        self.fed.extend(ids);
    }

    fn run(&self, client: &Path, names: [Option<&str>; 3]) -> Run {
        let command = spawn(&self.root, &self.side, client, names);
        Run::start(command, &self.root, &self.side)
    }

    fn up(&self, name: &str, value: u64) -> Run {
        let mut command = spawn(
            &self.root,
            &self.side,
            &self.side.client,
            Made::default().names,
        );
        command.env(name, value.to_string());
        let mut run = Run::start(command, &self.root, &self.side);
        let ended = run.settle();
        assert!(
            ended.is_none(),
            "the start ended: {ended:?} {}",
            run.health_line()
        );
        run
    }

    fn stop_at_claim(&self, run: Run, before: usize) {
        let began = Instant::now();
        while self.side.noted("claimed") == before {
            assert!(began.elapsed() < LIMIT, "no claim within {LIMIT:?}");
            std::thread::sleep(Duration::from_millis(2));
        }
        run.stop();
    }

    fn left_claimed(&mut self, count: usize) {
        let before = self.side.noted("claimed");
        self.nth += 1;
        self.feed(count);
        let run = self.up(HOLD_AT, 1);
        self.stop_at_claim(run, before);
    }

    fn stepped_and_left_claimed(&mut self, step: i64) {
        let before = self.side.noted("claimed");
        self.nth += 1;
        self.feed(2);
        let mut run = self.up(HOLD_AT, 3);
        self.handled(&mut run);
        self.side.clock(step);
        std::thread::sleep(Duration::from_millis(6_000));
        self.nth += 1;
        self.feed(2);
        self.stop_at_claim(run, before);
    }

    fn finished_within(&self, run: &mut Run, watch: Duration) -> Option<u128> {
        let began = Instant::now();
        while self.side.ended() < self.fed.len() as u64 {
            let ended = run.process.try_wait().expect("the child's state");
            assert!(ended.is_none(), "the service ended by itself: {ended:?}");
            if began.elapsed() >= watch {
                return None;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Some(began.elapsed().as_millis())
    }

    fn handled(&self, run: &mut Run) -> u128 {
        let began = Instant::now();
        while self.side.ended() < self.fed.len() as u64 {
            let ended = run.process.try_wait().expect("the child's state");
            assert!(ended.is_none(), "the service ended by itself: {ended:?}");
            assert!(began.elapsed() < LIMIT, "arrivals unhandled past {LIMIT:?}");
            std::thread::sleep(Duration::from_millis(2));
        }
        began.elapsed().as_millis()
    }

    fn good_start(&mut self) -> (u128, u128) {
        self.side.good();
        let mut run = self.run(&self.side.client, Made::default().names);
        let ended = run.settle();
        let health = run.health_line();
        assert!(ended.is_none(), "the good start ended: {ended:?} {health}");
        let lined = run.lined.expect("the start line");
        let handled = self.handled(&mut run);
        run.stop();
        (lined, handled)
    }

    fn row(&mut self, name: &str, made: &Made, expect: Expect) -> bool {
        self.nth += 1;
        self.feed(2);
        self.side.good();
        for (reference, text) in &made.answers {
            self.side.answer(reference, text);
        }
        for (reference, text) in &made.plans {
            self.side.plan(reference, text);
        }
        if let Some(act) = made.act {
            act(&self.root);
        }
        let _ = self.side.calls();
        let client = made.client.as_ref().unwrap_or(&self.side.client);
        let mut run = self.run(client, made.names);
        let ended = match made.stop_at {
            None => run.settle(),
            Some(at) => {
                while run.began.elapsed() < at {
                    run.look();
                    std::thread::sleep(POLL);
                }
                let beside = status_of(&self.data);
                println!("beside: nth={} name={name} {beside}", self.nth);
                support::signal(run.process.id(), support::SIGTERM);
                let status = run.process.wait().expect("the child is reaped");
                Some((run.began.elapsed().as_millis(), status))
            }
        };
        let (lined, health) = (run.lined, run.health_line());
        let last = run.seen.last().map_or("-", |(_, last)| last.as_str());
        let last = last
            .rsplit_once('/')
            .map_or(last, |(last, _)| last)
            .to_owned();
        let mut handled = None;
        if ended.is_none() {
            let beside = status_of(&self.data);
            println!("beside: nth={} name={name} {beside}", self.nth);
            let out = fs::read_to_string(&run.out).unwrap_or_default();
            let at = out.lines().find_map(support::started);
            let config = caller(&self.side.keys, made.trust.as_deref());
            let at = at.expect("the start line's address");
            let (answer, error) = support::ended_by(at, &config, &support::admitted());
            let answer = String::from_utf8_lossy(&answer);
            println!(
                "call: nth={} name={name} answer={:?} error={:?} health={}",
                self.nth,
                answer.lines().next().unwrap_or("-"),
                error.map(|error| error.to_string()),
                health_of(&run.health),
            );
            handled = Some(self.handled(&mut run));
            run.stop();
        } else {
            drop(run);
        }
        let err = fs::read(self.side.dir.join("err")).unwrap_or_default();
        let calls = self.side.calls();
        let left = left_in(&self.home);
        let home = listed(&self.home);
        let behind = status_of(&self.data);
        let built = self.data.is_dir();
        let bits = fs::symlink_metadata(&self.home).map_or(0, |held| held.permissions().mode());
        if let Some(undo) = made.undo {
            undo(&self.root);
        }
        let next = ended.map(|_| self.good_start());
        let rows = rows(&self.data, &self.fed);
        let end = ended.map(|(at, status)| (at, status.code(), status.signal()));
        println!(
            "row: nth={} name={name} lined_ms={lined:?} end={end:?} health=[{health}] \
             err_bytes={} err={:?} calls={calls:?} left={left:?} home={home:?} handled_ms={handled:?} \
             next={next:?} fed={} built={built} home_mode={bits:o}",
            self.nth,
            err.len(),
            String::from_utf8_lossy(&err[..err.len().min(200)]),
            self.fed.len(),
        );
        println!("behind: nth={} name={name} {behind}", self.nth);
        println!("rows: nth={} name={name} {}", self.nth, rows.line());
        let (code, signal) = end.map_or((None, None), |(_, code, signal)| (code, signal));
        let met = match expect {
            Expect::Good => end.is_none() && last == "healthy/-",
            Expect::Up(reason) => end.is_none() && last == format!("unhealthy/{reason}"),
            Expect::Ends(reason) => code == Some(1) && last == format!("unhealthy/{reason}"),
            Expect::Cut => signal == Some(support::SIGTERM) && last == "starting/-",
        };
        if !met && std::env::var_os("TOD_WALK_LOOSE").is_some() {
            println!("unmet: nth={} name={name} expect={expect:?}", self.nth);
            return built;
        }
        assert!(
            met,
            "{name}: {expect:?} is not met: end={end:?} health={health}"
        );
        assert!(rows.whole(self.fed.len()), "{name}: {}", rows.line());
        built
    }

    fn table(&mut self, rows: Vec<(&str, Made, Expect)>) {
        let only = std::env::var("TOD_WALK_ONLY").unwrap_or_default();
        for (name, made, expect) in rows {
            if name.contains(&only) {
                self.row(name, &made, expect);
            }
        }
    }
}

fn home(root: &Path) -> PathBuf {
    root.join("var/tod/client")
}

fn mode(path: &Path, bits: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(bits)).expect("the mode is set");
}

fn models(root: &Path) {
    fs::create_dir_all(home(root).join(".aws/models")).expect("the entry is made");
}

fn alias(root: &Path) {
    fs::create_dir_all(home(root).join(".aws/cli")).expect("the entry's parent is made");
    fs::write(home(root).join(".aws/cli/alias"), "[toplevel]\n").expect("the entry is made");
}

fn session(root: &Path) {
    fs::create_dir_all(home(root).join(".aws/cli/cache")).expect("the directory is made");
    fs::write(home(root).join(".aws/cli/cache/session.db"), "x").expect("the file is made");
}

fn no_aws(root: &Path) {
    fs::remove_dir_all(home(root).join(".aws")).expect("the entry is removed");
}

fn open_aws(root: &Path) {
    fs::create_dir_all(home(root).join(".aws")).expect("the directory is made");
    mode(&home(root).join(".aws"), 0o777);
}

fn file_aws(root: &Path) {
    fs::write(home(root).join(".aws"), "x").expect("the file is made");
}

fn no_file_aws(root: &Path) {
    fs::remove_file(home(root).join(".aws")).expect("the file is removed");
}

fn open_home(root: &Path) {
    mode(&home(root), 0o777);
}

fn read_home(root: &Path) {
    mode(&home(root), 0o755);
}

fn bare_home(root: &Path) {
    mode(&home(root), 0o500);
}

fn own_home(root: &Path) {
    mode(&home(root), 0o700);
}

fn linked_home(root: &Path) {
    let aside = root.join("var/tod/client-aside");
    fs::rename(home(root), &aside).expect("the home moves aside");
    std::os::unix::fs::symlink(&aside, home(root)).expect("the link is made");
}

fn unlinked_home(root: &Path) {
    fs::remove_file(home(root)).expect("the link is removed");
    fs::rename(root.join("var/tod/client-aside"), home(root)).expect("the home moves back");
}

fn second_name(root: &Path) {
    let records = root.join("var/tod/data/records");
    fs::hard_link(records.join("store.db"), records.join("second")).expect("a second name");
}

fn one_name(root: &Path) {
    fs::remove_file(root.join("var/tod/data/records/second")).expect("the name is removed");
}

fn made(key_pem: &str, from: i32, to: i32) -> String {
    let key = rcgen::KeyPair::from_pem(key_pem).expect("the certificate's key");
    let names = vec!["localhost".to_owned()];
    let mut params = rcgen::CertificateParams::new(names).expect("parameters");
    params.not_before = rcgen::date_time_ymd(from, 1, 1);
    params.not_after = rcgen::date_time_ymd(to, 1, 1);
    params.self_signed(&key).expect("a certificate").pem()
}

fn expired(key_pem: &str) -> String {
    made(key_pem, 2020, 2021)
}

const LISTENER: Expect = Expect::Ends("listener");

const GATE: Expect = Expect::Ends("gate");

fn timed() -> Vec<(&'static str, Made, Expect)> {
    let held = "/bin/cat \"$dir/answer-$name\"\n/usr/bin/sleep 600 &\nexit 0\n";
    let held_2s = "/bin/cat \"$dir/answer-$name\"\n/usr/bin/sleep 2 &\nexit 0\n";
    let stays = "/bin/cat \"$dir/answer-$name\"\nexec 1>&-\nexec /usr/bin/sleep 600\n";
    let (one, four, six) = (late("1"), late("4"), late("6"));
    let cut = Made {
        stop_at: Some(Duration::from_millis(1_000)),
        ..plans(&[(KEY, HUNG)])
    };
    vec![
        ("at-once", Made::default(), Expect::Good),
        ("key-late-1s", plans(&[(KEY, &one)]), Expect::Good),
        ("chain-late-1s", plans(&[(CHAIN, &one)]), Expect::Good),
        ("anchor-late-1s", plans(&[(ANCHOR, &one)]), Expect::Good),
        ("key-late-4s", plans(&[(KEY, &four)]), Expect::Good),
        (
            "all-late-4s",
            plans(&[(KEY, &four), (CHAIN, &four), (ANCHOR, &four)]),
            Expect::Good,
        ),
        ("key-held-2s", plans(&[(KEY, held_2s)]), Expect::Good),
        ("key-hung", plans(&[(KEY, HUNG)]), LISTENER),
        ("chain-hung", plans(&[(CHAIN, HUNG)]), LISTENER),
        ("anchor-hung", plans(&[(ANCHOR, HUNG)]), GATE),
        ("key-past-6s", plans(&[(KEY, &six)]), LISTENER),
        (
            "two-late-4s-anchor-hung",
            plans(&[(KEY, &four), (CHAIN, &four), (ANCHOR, HUNG)]),
            GATE,
        ),
        ("key-held-open", plans(&[(KEY, held)]), LISTENER),
        ("key-answers-and-stays", plans(&[(KEY, stays)]), LISTENER),
        ("stop-inside-the-key-read", cut, Expect::Cut),
    ]
}

fn wrong(keys: &support::Keys) -> Vec<(&'static str, Made, Expect)> {
    let other = support::keys();
    let sealed = |value: &str| support::answer("SecureString", value);
    let plain = |value: &str| support::answer("String", value);
    let long = plain(&"x".repeat(17_000));
    let one = |reference, text: &str| answers(&[(reference, text)]);
    let dated = made(&other.key_pem, 2020, 2120);
    let unborn = made(&keys.key_pem, 2120, 2121);
    vec![
        ("key-no-json", one(KEY, "no json\n"), LISTENER),
        ("key-empty-output", plans(&[(KEY, "exit 0\n")]), LISTENER),
        (
            "key-held-in-clear",
            one(KEY, &plain(&keys.key_pem)),
            LISTENER,
        ),
        ("key-no-pem", one(KEY, &sealed("no pem")), LISTENER),
        (
            "key-of-another-pair",
            one(KEY, &sealed(&other.key_pem)),
            LISTENER,
        ),
        (
            "key-is-the-chain",
            one(KEY, &sealed(&keys.chain_pem)),
            LISTENER,
        ),
        ("key-over-the-bound", one(KEY, &long), LISTENER),
        ("chain-no-json", one(CHAIN, "no json\n"), LISTENER),
        ("chain-no-certificate", one(CHAIN, &plain("none")), LISTENER),
        (
            "chain-of-another-key",
            one(CHAIN, &plain(&other.chain_pem)),
            LISTENER,
        ),
        (
            "chain-sealed",
            one(CHAIN, &sealed(&keys.chain_pem)),
            Expect::Good,
        ),
        (
            "chain-of-the-same-making-in-its-dates",
            dated_chain(&made(&keys.key_pem, 2020, 2120)),
            Expect::Good,
        ),
        (
            "chain-expired",
            dated_chain(&expired(&keys.key_pem)),
            Expect::Good,
        ),
        ("chain-not-yet-valid", dated_chain(&unborn), Expect::Good),
        ("chain-over-the-bound", one(CHAIN, &long), LISTENER),
        ("anchor-no-json", one(ANCHOR, "no json\n"), GATE),
        ("anchor-no-certificate", one(ANCHOR, &plain("none")), GATE),
        (
            "anchor-is-a-key",
            one(ANCHOR, &plain(&keys.front_key_pem)),
            GATE,
        ),
        (
            "anchor-of-the-same-making-in-its-dates",
            one(ANCHOR, &plain(&dated)),
            Expect::Good,
        ),
        (
            "anchor-expired",
            one(ANCHOR, &plain(&expired(&other.key_pem))),
            GATE,
        ),
        ("anchor-over-the-bound", one(ANCHOR, &long), GATE),
    ]
}

fn refused(side: &Path) -> Vec<(&'static str, Made, Expect)> {
    fs::write(side.join("plain"), "#!/bin/sh\n").expect("a file with no execute bit");
    fs::write(side.join("lost"), "#!/none/sh\n").expect("a script of an absent interpreter");
    mode(&side.join("lost"), 0o700);
    std::os::unix::fs::symlink(side.join("none"), side.join("dangling")).expect("a link");
    let names = |names| Made {
        names,
        ..Made::default()
    };
    let arn = "arn:aws:ssm:test-1::parameter/walk-key";
    let relative = Path::new("..").join(side.file_name().expect("the side's name"));
    let relative = relative.join("client");
    vec![
        ("key-status-1", plans(&[(KEY, &ends_at(1))]), LISTENER),
        (
            "key-status-1-no-output",
            plans(&[(KEY, "exit 1\n")]),
            LISTENER,
        ),
        (
            "chain-status-255",
            plans(&[(CHAIN, &ends_at(255))]),
            LISTENER,
        ),
        ("anchor-status-2", plans(&[(ANCHOR, &ends_at(2))]), GATE),
        ("key-killed", plans(&[(KEY, "kill -9 $$\n")]), LISTENER),
        ("client-absent", client(side.join("none")), LISTENER),
        ("client-a-directory", client(side.to_path_buf()), LISTENER),
        (
            "client-no-execute-bit",
            client(side.join("plain")),
            LISTENER,
        ),
        (
            "client-dangling-link",
            client(side.join("dangling")),
            LISTENER,
        ),
        (
            "client-absent-interpreter",
            client(side.join("lost")),
            LISTENER,
        ),
        ("client-a-relative-path", client(relative), Expect::Good),
        ("home-holds-models", acts(models, no_aws), LISTENER),
        ("home-holds-alias", acts(alias, no_aws), LISTENER),
        (
            "home-holds-a-session-file",
            acts(session, no_aws),
            Expect::Good,
        ),
        ("home-aws-open-to-others", acts(open_aws, no_aws), LISTENER),
        ("home-aws-a-file", acts(file_aws, no_file_aws), LISTENER),
        ("home-open-to-others", acts(open_home, own_home), LISTENER),
        ("home-0755", acts(read_home, own_home), LISTENER),
        ("home-0500", acts(bare_home, own_home), Expect::Good),
        ("home-a-link", acts(linked_home, unlinked_home), LISTENER),
        (
            "key-reference-with-a-space",
            names([Some("walk key"), Some(CHAIN), Some(ANCHOR)]),
            LISTENER,
        ),
        (
            "key-reference-an-arn",
            names([Some(arn), Some(CHAIN), Some(ANCHOR)]),
            LISTENER,
        ),
        (
            "key-reference-absent",
            names([None, Some(CHAIN), Some(ANCHOR)]),
            LISTENER,
        ),
        (
            "anchor-reference-with-a-space",
            names([Some(KEY), Some(CHAIN), Some("walk anchor")]),
            GATE,
        ),
        (
            "anchor-reference-absent",
            names([Some(KEY), Some(CHAIN), None]),
            Expect::Up("gate"),
        ),
        (
            "data-refused",
            acts(second_name, one_name),
            Expect::Ends("stores"),
        ),
    ]
}

fn env_name(line: &str) -> Option<&str> {
    let word = line.rsplit(' ').next()?;
    word.split('=').next()
}

#[test]
fn a_start_ends_as_its_client_does_and_the_next_good_start_handles_each_arrival_once() {
    let (case, side) = (Case::new("reads-root"), Case::new("reads-side"));
    let mut walk = Walk::over(case.root(), side.root());
    let profile = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };
    println!(
        "reads: root={} profile={profile} began_ms={}",
        case.root().display(),
        now_ms()
    );
    let first = walk.good_start();
    println!("first: lined_ms={} handled_ms={}", first.0, first.1);
    let seen = fs::read_to_string(side.root().join(format!("seen-{KEY}")));
    let home = walk.home.display().to_string();
    let words = "ssm get-parameter --with-decryption --output json --no-cli-pager \
                 --cli-connect-timeout 2 --cli-read-timeout 5 --region test-1 --name";
    let asked = format!("{home}|{home}|{words} {KEY}\n");
    assert_eq!(
        seen.expect("the client's view"),
        asked,
        "the client's home and words"
    );
    let set = fs::read_to_string(side.root().join(format!("env-{KEY}")));
    let set = set.expect("the client's environment");
    let name = |line| env_name(line);
    let set: Vec<&str> = set.lines().filter_map(name).collect();
    println!("client: env={set:?}");
    let wrong = wrong(&walk.side.keys);
    walk.table(timed());
    walk.table(wrong);
    walk.table(refused(side.root()));
    let last = walk.good_start();
    let rows = rows(&walk.data, &walk.fed);
    println!(
        "last: lined_ms={} handled_ms={} {}",
        last.0,
        last.1,
        rows.line()
    );
    assert!(
        rows.whole(walk.fed.len()),
        "the root's rows: {}",
        rows.line()
    );
    let body = walk
        .side
        .keys
        .key_pem
        .lines()
        .nth(1)
        .expect("the key's first line");
    let mut found = Vec::new();
    support::files_under(case.root(), &mut found);
    found.extend([
        side.root().join("out"),
        side.root().join("err"),
        side.root().join("notes"),
    ]);
    let holds = |path: &&PathBuf| {
        let bytes = fs::read(path).unwrap_or_default();
        String::from_utf8_lossy(&bytes).contains(body)
    };
    let holding: Vec<&PathBuf> = found.iter().filter(holds).collect();
    println!("key: files_read={} holding={holding:?}", found.len());
    assert!(holding.is_empty(), "a file holds the key: {holding:?}");
    case.finish();
    side.finish();
}

fn masked(inner: &Command) -> Command {
    let mut command = Command::new("/bin/sh");
    command
        .args(["-c", "umask 002; exec \"$0\" \"$@\""])
        .arg(inner.get_program())
        .args(inner.get_args());
    for (name, value) in inner.get_envs() {
        match value {
            Some(value) => command.env(name, value),
            None => command.env_remove(name),
        };
    }
    command.current_dir(inner.get_current_dir().expect("the child's directory"));
    command
}

#[test]
fn a_client_that_opens_its_home_to_a_group_stops_its_next_read_and_the_next_start() {
    let makes = "/usr/bin/mkdir -p \"$HOME/.aws/cli/cache\"\n";
    let arms = [
        (
            "the-clients-mask",
            format!("umask 002\n{makes}{AT_ONCE}"),
            false,
        ),
        ("the-services-mask", format!("{makes}{AT_ONCE}"), true),
    ];
    for (arm, opens, service) in arms {
        let (case, side) = (Case::new("reads-home"), Case::new("reads-home-side"));
        let mut walk = Walk::over(case.root(), side.root());
        walk.good_start();
        walk.nth += 1;
        walk.feed(2);
        let names = Made::default().names;
        for (name, plan, calls) in [("opens", opens.as_str(), 1), ("behind", AT_ONCE, 0)] {
            walk.side.good();
            walk.side.plan(KEY, plan);
            let _ = walk.side.calls();
            let mut command = spawn(&walk.root, &walk.side, &walk.side.client, names);
            if service {
                command = masked(&command);
            }
            let mut run = Run::start(command, &walk.root, &walk.side);
            let ended = run.settle();
            let (health, made) = (run.health_line(), walk.side.calls());
            let held = fs::symlink_metadata(walk.home.join(".aws"));
            let bits = held.map_or(0, |held| held.mode() & 0o777);
            println!(
                "home: arm={arm} name={name} end={:?} health=[{health}] calls={made:?} \
                 aws_mode={bits:o}",
                ended.map(|(at, status)| (at, status.code())),
            );
            let code = ended.and_then(|(_, status)| status.code());
            assert_eq!((code, made.len()), (Some(1), calls), "{name}: {health}");
            assert!(health.ends_with(&format!("unhealthy/listener/{}", run.process.id())));
        }
        no_aws(case.root());
        let next = walk.good_start();
        let rows = rows(&walk.data, &walk.fed);
        println!("home: arm={arm} name=removed next={next:?} {}", rows.line());
        assert!(rows.whole(walk.fed.len()), "{arm}: {}", rows.line());
        case.finish();
        side.finish();
    }
}

#[test]
fn a_first_start_whose_read_fails_leaves_data_built_and_the_next_start_is_good() {
    for (name, hung) in [("fresh-client-absent", false), ("fresh-key-hung", true)] {
        let (case, side) = (Case::new("reads-fresh"), Case::new("reads-fresh-side"));
        let mut walk = Walk::over(case.root(), side.root());
        let made = if hung {
            plans(&[(KEY, HUNG)])
        } else {
            client(side.root().join("none"))
        };
        let built = walk.row(name, &made, LISTENER);
        println!("fresh: name={name} data={built}");
        assert!(built, "{name}: the failed start built data");
        walk.feed(4);
        let next = walk.good_start();
        let rows = rows(&walk.data, &walk.fed);
        println!("fresh: name={name} next={next:?} {}", rows.line());
        assert!(rows.whole(walk.fed.len()), "{name}: {}", rows.line());
        case.finish();
        side.finish();
    }
}

const DAY: i64 = 86_400_000;

const HOUR: i64 = 3_600_000;

fn bytes(root: &Path, shown: bool) -> u64 {
    let mut found = Vec::new();
    support::files_under(root, &mut found);
    found.sort();
    let mut total = 0;
    for path in found {
        let len = fs::symlink_metadata(&path).map_or(0, |held| held.len());
        total += len;
        if shown {
            let name = path.strip_prefix(root).unwrap_or(&path);
            println!("file: path={} len={len}", name.display());
        }
    }
    total
}

fn cpu_ms(pid: u32) -> u64 {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
    let fields = stat.rsplit_once(')').map_or("", |(_, fields)| fields);
    let fields: Vec<&str> = fields.split_whitespace().collect();
    let ticks = |at: usize| fields.get(at).and_then(|field| field.parse::<u64>().ok());
    (ticks(11).unwrap_or(0) + ticks(12).unwrap_or(0)) * 10
}

type Arm = (&'static str, i64, i64, i64, bool, bool);

fn stood((name, at_claim, at_restart, at_release, word, running): Arm, watch: Duration) {
    let (case, side) = (Case::new("clock-root"), Case::new("clock-side"));
    let mut walk = Walk::over(case.root(), side.root());
    walk.good_start();
    if running {
        walk.stepped_and_left_claimed(at_claim);
    } else {
        walk.side.clock(at_claim);
        walk.left_claimed(2);
    }
    println!("left: name={name} {}", rows(&walk.data, &walk.fed).line());
    if word {
        println!("stopped: name={name} {}", status_of(&walk.data));
    }
    walk.side.clock(at_restart);
    let mut run = walk.up(HOLD_AT, 0);
    let finished = walk.finished_within(&mut run, watch);
    let spent = cpu_ms(run.process.id());
    let mut released = None;
    if finished.is_none() {
        if word {
            run.stop();
            println!("watched: name={name} {}", status_of(&walk.data));
            let rows = rows(&walk.data, &walk.fed);
            println!("watched: name={name} {}", rows.line());
            run = walk.up(HOLD_AT, 0);
            std::thread::sleep(Duration::from_millis(1_500));
        }
        walk.side.clock(at_release);
        released = walk.finished_within(&mut run, LIMIT);
    }
    run.stop();
    let rows = rows(&walk.data, &walk.fed);
    println!(
        "stood: name={name} at_claim={at_claim} at_restart={at_restart} watch_s={} \
         finished_ms={finished:?} cpu_ms={spent} at_release={at_release} released_ms={released:?} {}",
        watch.as_secs(),
        rows.line()
    );
    println!("ended: name={name} {}", status_of(&walk.data));
    assert!(rows.whole(walk.fed.len()), "{name}: {}", rows.line());
    let timely = at_claim == at_restart && at_claim == 0;
    assert_eq!(finished.is_some(), timely, "{name}");
    case.finish();
    side.finish();
}

#[test]
fn a_task_left_claimed_stands_while_the_clock_reads_behind_the_stores_time() {
    let watch = Duration::from_secs(knob("TOD_WALK_WATCH_S", 47));
    let arms: [Arm; 4] = [
        ("control", 0, 0, 0, true, false),
        (
            "a-day-ahead-then-right",
            DAY,
            0,
            DAY + 2 * 60_000,
            true,
            false,
        ),
        (
            "a-day-ahead-under-a-running-service",
            DAY,
            0,
            DAY + 2 * 60_000,
            true,
            true,
        ),
        ("an-hour-back", -HOUR, -HOUR, 0, false, false),
    ];
    let only = std::env::var("TOD_WALK_ONLY").unwrap_or_default();
    std::thread::scope(|scope| {
        for arm in arms {
            if arm.0.contains(&only) {
                scope.spawn(move || stood(arm, watch));
            }
        }
    });
}

#[test]
fn a_stopped_root_reads_stale_only_once_the_clock_passes_the_stores_time() {
    let rest = Duration::from_secs(knob("TOD_WALK_STALE_S", 65));
    let mut walks = Vec::new();
    for (name, ahead) in [("control", 0), ("a-day-ahead-then-right", DAY)] {
        let (case, side) = (Case::new("stale-root"), Case::new("stale-side"));
        let mut walk = Walk::over(case.root(), side.root());
        walk.good_start();
        walk.side.clock(ahead);
        walk.nth += 1;
        let mut run = walk.up(HOLD_AT, 0);
        walk.feed(2);
        walk.handled(&mut run);
        run.stop();
        walk.left_claimed(2);
        walk.side.clock(0);
        println!("stale: name={name} rest_s=0 {}", status_of(&walk.data));
        walks.push((name, walk, case, side));
    }
    std::thread::sleep(rest);
    for (name, walk, case, side) in walks {
        let said = status_of(&walk.data);
        println!("stale: name={name} rest_s={} {said}", rest.as_secs());
        let stale = said.contains("state=stale") || said.contains("\"stale\"");
        assert_eq!(stale, name == "control", "{name}: {said}");
        case.finish();
        side.finish();
    }
}

fn memory(pid: u32) -> String {
    let text = fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
    let kb = |name: &str| {
        let line = text.lines().find(|line| line.starts_with(name));
        let value = line.and_then(|line| line.split_whitespace().nth(1));
        value.unwrap_or("-").to_owned()
    };
    format!("rss_kb={} hwm_kb={}", kb("VmRSS:"), kb("VmHWM:"))
}

#[test]
fn an_idle_service_passes_its_idle_periods_by_a_made_clock_and_ends_clean() {
    let waits = knob("TOD_WALK_FAST_WAITS", 2_000);
    let (case, side) = (Case::new("days-root"), Case::new("days-side"));
    let mut walk = Walk::over(case.root(), side.root());
    walk.good_start();
    let before = bytes(case.root(), true);
    let mut run = walk.up(FAST, waits);
    let (pid, began, mut marks) = (run.process.id(), Instant::now(), 0);
    let status = loop {
        if let Some(status) = run.process.try_wait().expect("the child's state") {
            break status;
        }
        let notes = walk.side.notes();
        let fast = notes.iter().filter(|(_, text)| text.starts_with("fast "));
        let fast = fast.count();
        if fast > marks {
            marks = fast;
            walk.nth += 1;
            walk.feed(1);
            println!(
                "days: mark={marks} at_ms={} fed={} ended={} bytes={} {}",
                began.elapsed().as_millis(),
                walk.fed.len(),
                walk.side.ended(),
                bytes(case.root(), false),
                memory(pid),
            );
        }
        assert!(
            began.elapsed() < Duration::from_secs(3 * 3_600),
            "the made days ran on"
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    let took = began.elapsed().as_millis();
    let after = bytes(case.root(), true);
    let out = fs::read_to_string(&run.out).unwrap_or_default();
    let lined = out.lines().any(|line| support::started(line).is_some());
    println!(
        "days: waits={waits} store_days={} took_ms={took} wait_us={} code={:?} lined={lined} \
         bytes_before={before} bytes_after={after} fed={} ended={}",
        waits * 5 / 86_400,
        took * 1_000 / u128::from(waits.max(1)),
        status.code(),
        walk.fed.len(),
        walk.side.ended(),
    );
    assert_eq!(status.code(), Some(0), "the clean end: {status}");
    drop(run);
    let passed = i64::try_from(waits * 5_000).expect("the passed time");
    walk.side.clock(passed);
    walk.nth += 1;
    walk.feed(2);
    let mut run = walk.up(HOLD_AT, 0);
    let handled = walk.handled(&mut run);
    run.stop();
    let rows = rows(&walk.data, &walk.fed);
    println!("days: behind handled_ms={handled} {}", rows.line());
    assert!(
        rows.whole(walk.fed.len()),
        "the root's rows: {}",
        rows.line()
    );
    case.finish();
    side.finish();
}
