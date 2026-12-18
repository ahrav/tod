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
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tod::serve::Host;
use tod::serve::host::HostFns;
use tod::serve::layout::SPOOL;
use tod::serve::run::{IDLE, Stepped, Wait, Woke};
use tod::serve::stop::Stop;
use tod::stores;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::intake::Arrival;
use tod_core::records::{DeliveryKey, EventKind, EventStatus, TaskState};
use tod_intake_spool::IntakeSpool;
use tod_kernel::PassKind;

use support::{Case, Child, OUT};

const TOD: &str = env!("CARGO_BIN_EXE_tod");

const CHILD: &str = "child";

const START: &str = "TOD_HOUR_START";

const PARENT: &str = "TOD_HOUR_PARENT";

const STEPS: &str = "TOD_HOUR_STEPS";

const TIMED: &str = "TOD_HOUR_TIMED";

const ANSWERED: &str = "# child: entry answered";

const MARGIN_MS: u64 = 1_000;

const PAGE: usize = 64;

const BASE: usize = 10;

const MINUTES: (&str, u64) = ("TOD_HOUR_MINUTES", 1);

const NEW_A_SECOND: (&str, u64) = ("TOD_HOUR_NEW", 8);

const REPEATS_A_SECOND: (&str, u64) = ("TOD_HOUR_REPEATS", 2);

const WORD_GAP_MS: u64 = 10_000;

fn knob((name, default): (&str, u64)) -> u64 {
    let set = std::env::var(name).ok();
    set.and_then(|text| text.parse().ok()).unwrap_or(default)
}

fn timed() -> bool {
    std::env::var_os(TIMED).is_some()
}

fn idle_ms() -> u64 {
    u64::try_from(IDLE.as_millis()).expect("the idle period in milliseconds")
}

fn now_ms() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    let since = since.expect("a clock behind 1970");
    u64::try_from(since.as_millis()).expect("a time in milliseconds")
}

fn sleep_until(at: u64) {
    std::thread::sleep(Duration::from_millis(at.saturating_sub(now_ms())));
}

fn within(what: &str, took: u64, bound: u64) {
    assert!(
        !timed() || took <= bound,
        "{what} took {took} ms, over {bound} ms"
    );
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

fn mark(file: &Mutex<File>, text: &str) {
    let line = format!("{} {text}\n", now_ms());
    let mut file = file.lock().expect("the steps file");
    let _ = file.write_all(line.as_bytes());
}

#[test]
fn child() {
    let Ok(root) = std::env::var(START) else {
        return;
    };
    let parent = std::os::unix::process::parent_id().to_string();
    assert!(
        std::env::var(PARENT).is_ok_and(|marker| marker == parent),
        "{START} is inherited: {PARENT} names another process than the parent {parent}"
    );
    let steps = std::env::var(STEPS).expect("the parent names the steps file");
    let tls = support::read_tls();
    println!();
    let mut options = File::options();
    let file = options.create(true).append(true).open(steps);
    let file = Arc::new(Mutex::new(file.expect("the steps file opens")));
    let waits = Arc::clone(&file);
    let wait: Wait = Box::new(move |period| {
        mark(&waits, &format!("wait asked_ms={}", period.as_millis()));
        std::thread::sleep(period);
        Woke::Again
    });
    let stepped = Arc::clone(&file);
    let stops = support::stops(move |stop| {
        if let Stop::Stepped(step) = stop {
            mark(&stepped, &step_name(step));
        }
    });
    let host = Host {
        store_clock: tod::load::host_clock(),
        wait,
        stops,
        fns: HostFns::system(),
    };
    mark(&file, "entry");
    let status = tod::serve::entry(support::line(), Path::new(&root), host, tls);
    println!("{ANSWERED} {status}");
    std::process::exit(i32::from(status));
}

#[derive(Debug, Clone)]
struct Step {
    at: u64,
    name: String,
}

fn is_wait(step: &Step) -> bool {
    step.name.starts_with("wait ")
}

fn is_end(step: &Step) -> bool {
    step.name == "ended-Finished"
}

#[derive(Default)]
struct Tail {
    path: PathBuf,
    offset: u64,
    cut: String,
    steps: Vec<Step>,
    ends: Vec<u64>,
    waits: Vec<u64>,
}

impl Tail {
    fn of(path: &Path) -> Self {
        Self {
            path: path.to_path_buf(),
            ..Self::default()
        }
    }

    fn pull(&mut self) {
        let Ok(mut file) = File::open(&self.path) else {
            return;
        };
        let mut text = String::new();
        let sought = file.seek(SeekFrom::Start(self.offset)).is_ok();
        if !sought || file.read_to_string(&mut text).is_err() {
            return;
        }
        self.offset += text.len() as u64;
        let joined = std::mem::take(&mut self.cut) + &text;
        let whole = joined.rfind('\n').map_or(0, |end| end + 1);
        self.cut = joined[whole..].to_owned();
        for line in joined[..whole].lines() {
            let Some((at, name)) = line.split_once(' ') else {
                continue;
            };
            let Ok(at) = at.parse::<u64>() else {
                continue;
            };
            let step = Step {
                at,
                name: name.to_owned(),
            };
            if is_end(&step) {
                self.ends.push(at);
            }
            if is_wait(&step) {
                self.waits.push(at);
            }
            self.steps.push(step);
        }
    }

    fn resting(&self) -> Option<u64> {
        let last = self.steps.last().filter(|step| is_wait(step));
        last.map(|step| step.at)
    }

    fn waits_between(&self, from: u64, to: u64) -> usize {
        let inside = |at: &&u64| **at >= from && **at < to;
        self.waits.iter().filter(inside).count()
    }

    fn first(&self, name: &str, from: u64) -> Option<u64> {
        let found = |step: &&Step| step.at >= from && step.name == name;
        self.steps.iter().find(found).map(|step| step.at)
    }

    fn kinds(&self) -> String {
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for step in &self.steps {
            let name = step.name.split(' ').next().unwrap_or("-");
            *counts.entry(name).or_default() += 1;
        }
        let shown = counts.iter().map(|(name, count)| format!("{name}={count}"));
        shown.collect::<Vec<String>>().join(" ")
    }
}

struct Live {
    child: Child,
    tail: Tail,
    spawned: u64,
    lined: u64,
}

fn begin(root: &Path, steps: &Path, deadline: Duration) -> Live {
    let exe = std::env::current_exe().expect("the test binary's path");
    let keys = support::keys().text();
    let mut command = Command::new(exe);
    command
        .args([CHILD, "--exact", "--nocapture", "--test-threads=1"])
        .env(START, root)
        .env(PARENT, std::process::id().to_string())
        .env(STEPS, steps)
        .current_dir(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let spawned = now_ms();
    let mut child = Child::within(command, "start", deadline);
    child.feed(keys.as_bytes());
    loop {
        let line = child.read_line(OUT, "");
        let line = line.unwrap_or_else(|stopped| panic!("{}", stopped.why));
        if support::started(&line).is_some() {
            return Live {
                child,
                tail: Tail::of(steps),
                spawned,
                lined: now_ms(),
            };
        }
        assert!(!line.starts_with(ANSWERED), "the start ended: {line}");
    }
}

impl Live {
    fn until<T>(&mut self, limit: Duration, what: &str, found: impl Fn(&Tail) -> Option<T>) -> T {
        let began = Instant::now();
        loop {
            self.tail.pull();
            if let Some(value) = found(&self.tail) {
                return value;
            }
            assert!(self.child.running(), "{what}: the service ended");
            let steps = &self.tail.steps;
            let last = &steps[steps.len().saturating_sub(6)..];
            assert!(
                began.elapsed() < limit,
                "{what}: not within {limit:?}, last steps {last:?}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn rest(&mut self) -> u64 {
        self.until(IDLE * 4, "a wait of the loop", Tail::resting)
    }

    fn ended(&mut self, count: usize, limit: Duration) -> u64 {
        self.until(limit, "the end of a task", |tail| {
            tail.ends.get(count.wrapping_sub(1)).copied()
        })
    }

    fn start_row(&mut self, case: &str, place: &str) -> u64 {
        self.until(IDLE * 4, "the first step of a start", |tail| {
            tail.steps.get(1).map(|step| step.at)
        });
        let entry = self.tail.steps[0].at;
        let first = self.tail.steps[1].at;
        let line = self.lined.saturating_sub(entry);
        println!(
            "start: case={case} place={place} spawn_to_entry_ms={} entry_to_line_ms={line} \
             entry_to_first_step_ms={} first_step={}",
            entry.saturating_sub(self.spawned),
            first.saturating_sub(entry),
            self.tail.steps[1].name,
        );
        line
    }

    fn stop(mut self, case: &str, place: &str, root: &Path) -> Tail {
        let health = root.join("var/tod/health.json");
        let before = std::fs::read(&health).ok();
        let pid = self.child.id();
        let began = Instant::now();
        assert!(self.child.signal(support::SIGTERM), "the signal is sent");
        let ran = self.child.ended();
        let took = u64::try_from(began.elapsed().as_millis()).expect("a stop's time");
        let after = std::fs::read(&health).ok();
        self.tail.pull();
        let last = self
            .tail
            .steps
            .last()
            .map_or("-", |step| step.name.as_str());
        let (signal, code) = (ran.status.signal(), ran.status.code());
        println!(
            "stop: case={case} place={place} pid={pid} signal={signal:?} code={code:?} took_ms={took} \
             last_step={last:?} health_kept={}",
            before == after,
        );
        let stop = (signal, code, before == after);
        let asked = (Some(support::SIGTERM), None, true);
        assert_eq!(stop, asked, "{case} {place}: the stop");
        within(&format!("{case} {place}: the stop"), took, MARGIN_MS);
        self.tail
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

struct Producer {
    dir: PathBuf,
    spool: Option<IntakeSpool>,
    ids: Vec<String>,
    at: Vec<u64>,
}

impl Producer {
    fn over(data: &Path) -> Self {
        Self {
            dir: data.join(SPOOL),
            spool: None,
            ids: Vec::new(),
            at: Vec::new(),
        }
    }

    fn send(&mut self, id: &str) -> u64 {
        let dir = &self.dir;
        let open = || IntakeSpool::open(dir).expect("the case's spool handle");
        let spool = self.spool.get_or_insert_with(open);
        let appended = spool.append(&support::source(), &arrival(id));
        appended.expect("the append returns");
        now_ms()
    }

    fn append(&mut self, id: &str) -> u64 {
        let at = self.send(id);
        self.ids.push(id.to_owned());
        self.at.push(at);
        at
    }

    fn repeat(&mut self, count: usize) {
        for nth in 0..count {
            let id = self.ids[nth % BASE].clone();
            self.send(&id);
        }
    }

    fn close(&mut self) {
        self.spool = None;
    }
}

fn made(case: &Case) -> (PathBuf, PathBuf) {
    let root = case.root().join("root");
    std::fs::create_dir(&root).expect("the root is made");
    let data = root.join("var/tod/data");
    (root, data)
}

fn whole(case: &str, data: &Path, ids: &[String]) -> bool {
    accounted(case, data, ids, true)
}

fn accounted(case: &str, data: &Path, ids: &[String], drained: bool) -> bool {
    let began = Instant::now();
    let opened = stores::open_on(data, tod::load::host_clock()).expect("the stores open");
    let events = support::events(&opened.records);
    let tasks = support::tasks(&opened.records);
    let done = |task: &&tod_core::records::Task| task.state == TaskState::Done;
    let done: BTreeSet<String> = tasks
        .iter()
        .filter(done)
        .map(|task| task.id.to_string())
        .collect();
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
    let missing = ids
        .iter()
        .filter(|id| !keys.contains_key(id.as_str()))
        .count();
    let (arrivals, events, tasks, done) = (ids.len(), events.len(), tasks.len(), done.len());
    println!(
        "rows: case={case} arrivals={arrivals} events={events} tasks={tasks} done={done} unhandled={unhandled} \
         unbound={unbound} unheld={unheld} doubled={doubled} missing={missing} read_ms={}",
        began.elapsed().as_millis(),
    );
    let faults = [unheld, doubled, missing];
    let handled = events - unhandled;
    let stored = events == arrivals && faults.iter().all(|count| *count == 0);
    let bound = unbound == unhandled && done == handled && tasks <= arrivals;
    stored && bound && (!drained || (tasks, done) == (arrivals, arrivals))
}

struct Said {
    code: i32,
    out: String,
    began: u64,
    at: u64,
}

fn say(case: &str, word: &str, data: &Path) -> Said {
    let began = now_ms();
    let mut command = Command::new(TOD);
    command.arg(word).arg(data).stdin(Stdio::null());
    let output = command.output().expect("the built binary runs");
    let at = now_ms();
    let shown = data.to_str().expect("a UTF-8 case path");
    let err = String::from_utf8_lossy(&output.stderr).replace(shown, "<data>");
    let said = Said {
        code: output.status.code().expect("an exit status"),
        out: String::from_utf8_lossy(&output.stdout).into_owned(),
        began,
        at,
    };
    println!(
        "word: case={case} word={word} status={} took_ms={} out_lines={} stderr={:?}",
        said.code,
        at - began,
        said.out.lines().count(),
        err.lines().next().unwrap_or("-")
    );
    said
}

fn field<'a>(text: &'a str, name: &str) -> &'a str {
    let found = text
        .split_whitespace()
        .find_map(|word| word.strip_prefix(name));
    found.unwrap_or("-")
}

struct Told {
    state: String,
    pending: u64,
    alerts: String,
}

fn status(case: &str, place: &str, data: &Path, from: u64) -> Told {
    let said = say(case, "status", data);
    let source = said.out.lines().find(|line| line.starts_with("source="));
    let source = source.unwrap_or("-");
    let alerts = said.out.lines().filter(|line| line.starts_with("alert "));
    let alerts: Vec<String> = alerts
        .map(|line| format!("{}:{}", field(line, "kind="), field(line, "recorded=")))
        .collect();
    let read = Told {
        state: field(source, "state=").to_owned(),
        pending: field(source, "pending=").parse().unwrap_or(u64::MAX),
        alerts: alerts.join(","),
    };
    println!(
        "status: case={case} place={place} at_s={} code={} took_ms={} state={} pending={} \
         last_good_check_age_ms={} oldest_pending_age_ms={} position={} alerts=[{}]",
        said.began.saturating_sub(from) / 1_000,
        said.code,
        said.at - said.began,
        read.state,
        read.pending,
        field(source, "last_good_check_age_ms="),
        field(source, "oldest_pending_age_ms="),
        field(source, "position="),
        read.alerts,
    );
    assert_eq!(said.code, 0, "{case} {place}: the status word");
    read
}

/// The tests use the steps file to detect task completion.
fn road(
    case: &str,
    word: &str,
    root: &Path,
    data: &Path,
    mut live: Live,
    deadline: Duration,
) -> (Live, Told, Said) {
    let beside = say(case, word, data);
    assert_eq!(beside.code, 3, "{case}: tod {word} beside the live service");
    while now_ms().saturating_sub(live.rest()) > idle_ms() / 2 {
        std::thread::sleep(Duration::from_millis(50));
    }
    let sent = now_ms();
    let steps = live.tail.path.clone();
    let tail = live.stop(case, &format!("for-the-{word}"), root);
    let read = status(case, &format!("stopped-for-the-{word}"), data, sent);
    let said = say(case, word, data);
    assert_eq!(said.code, 0, "{case}: tod {word} on the stopped root");
    let mut live = begin(root, &steps, deadline);
    live.tail = tail;
    println!(
        "road: case={case} word={word} start_ms={} out_of_service_ms={}",
        live.lined.saturating_sub(live.spawned),
        live.lined.saturating_sub(sent)
    );
    (live, read, said)
}

fn spread(case: &str, what: &str, tenth: u64, values: &[u64]) -> u64 {
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    let (Some(least), Some(most)) = (sorted.first(), sorted.last()) else {
        return 0;
    };
    let count = sorted.len();
    let mean_us = sorted.iter().sum::<u64>() * 1_000 / count as u64;
    println!(
        "spread: case={case} of={what} tenth={tenth} count={count} min_ms={least} median_ms={} p99_ms={} \
         max_ms={most} mean_us={mean_us}",
        sorted[count / 2],
        sorted[count * 99 / 100],
    );
    mean_us
}

fn files_of(dir: &Path, found: &mut Vec<PathBuf>) {
    let Ok(listing) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in listing.flatten() {
        let path = entry.path();
        match std::fs::symlink_metadata(&path) {
            Ok(read) if read.is_dir() => files_of(&path, found),
            Ok(_) => found.push(path),
            Err(_) => {}
        }
    }
}

fn proc_kb(text: &str, name: &str) -> u64 {
    let line = text.lines().find(|line| line.starts_with(name));
    let value = line.and_then(|line| line.split_whitespace().nth(1));
    value.and_then(|value| value.parse().ok()).unwrap_or(0)
}

#[derive(Debug, Clone, Copy, Default)]
struct Sample {
    main: u64,
    log: u64,
    rss_kb: u64,
    anon_kb: u64,
    threads: u64,
    fds: usize,
    ends: usize,
}

struct Sampler {
    case: &'static str,
    root: PathBuf,
    began: u64,
    files: BTreeMap<String, (u64, u64, i128, usize)>,
    rows: Vec<Sample>,
}

impl Sampler {
    fn new(case: &'static str, root: &Path, began: u64) -> Self {
        Self {
            case,
            root: root.to_path_buf(),
            began,
            files: BTreeMap::new(),
            rows: Vec::new(),
        }
    }

    fn take(&mut self, pid: u32, tail: &Tail) {
        let (case, nth, at) = (self.case, self.rows.len(), now_ms());
        let mut found = Vec::new();
        files_of(&self.root, &mut found);
        let (mut len, mut alloc, mut count) = (0, 0, 0);
        let (mut main, mut log) = (0, 0);
        for path in found {
            let Ok(read) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            let name = path.strip_prefix(&self.root).unwrap_or(&path);
            let name = name.to_string_lossy().into_owned();
            let changed = i128::from(read.mtime()) * 1_000_000_000 + i128::from(read.mtime_nsec());
            let (size, held) = (read.len(), read.blocks() * 512);
            let seen = self.files.entry(name.clone()).or_insert((0, 0, changed, 0));
            if (seen.0, seen.1) != (size, held) {
                println!("file: case={case} nth={nth} path={name} len={size} alloc={held}");
            }
            let writes = seen.3 + usize::from(seen.2 != changed);
            *seen = (size, held, changed, writes);
            (len, alloc, count) = (len + size, alloc + held, count + 1);
            if name.ends_with("-wal") {
                log = log.max(size);
            } else if !name.ends_with("-shm") {
                main += size;
            }
        }
        let text = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
        let fds = std::fs::read_dir(format!("/proc/{pid}/fd")).map_or(0, Iterator::count);
        let row = Sample {
            main,
            log,
            rss_kb: proc_kb(&text, "VmRSS:"),
            anon_kb: proc_kb(&text, "RssAnon:"),
            threads: proc_kb(&text, "Threads:"),
            fds,
            ends: tail.ends.len(),
        };
        println!(
            "sample: case={case} nth={nth} at_s={} files={count} len={len} alloc={alloc} main={main} \
             longest_log={log} rss_kb={} anon_kb={} hwm_kb={} threads={} fds={fds} waits={} ends={}",
            at.saturating_sub(self.began) / 1_000,
            row.rss_kb,
            row.anon_kb,
            proc_kb(&text, "VmHWM:"),
            row.threads,
            tail.waits.len(),
            row.ends,
        );
        self.rows.push(row);
    }

    fn report(&self, faults: &mut Faults) -> Grown {
        let (case, samples) = (self.case, self.rows.len());
        for (name, (len, alloc, _, writes)) in &self.files {
            println!(
                "kept: case={case} path={name} len={len} alloc={alloc} changed_in={writes} of_samples={samples}"
            );
        }
        let third = (samples - 1) / 3;
        let mut thirds = [(0, 0); 3];
        for (part, rates) in thirds.iter_mut().enumerate() {
            let (from, to) = (self.rows[part * third], self.rows[(part + 1) * third]);
            let ends = (to.ends - from.ends).max(1) as u64;
            let main = to.main.saturating_sub(from.main);
            let anon = to.anon_kb.saturating_sub(from.anon_kb) * 1_024;
            *rates = (main / ends, anon / ends);
            println!(
                "growth: case={case} third={part} ends={} main_bytes={main} anon_bytes={anon} rss_kb={} \
                 main_bytes_an_end={} anon_bytes_an_end={}",
                to.ends - from.ends,
                to.rss_kb.saturating_sub(from.rss_kb),
                rates.0,
                rates.1,
            );
        }
        let log = self.rows.iter().map(|row| row.log).max().unwrap_or(0);
        println!("logs: case={case} longest_log_in_any_sample={log} bound={LOG_BOUND}");
        let holds = !timed() || log <= LOG_BOUND;
        faults.unless(holds, format!("{case}: a log of {log} bytes"));
        Grown {
            first: self.rows[0],
            last: self.rows[samples - 1],
            thirds,
        }
    }
}

const LOG_BOUND: u64 = 1_100 * 4_120;

#[derive(Default)]
struct Faults(Vec<String>);

impl Faults {
    fn unless(&mut self, holds: bool, what: String) {
        if !holds {
            println!("fault: {what}");
            self.0.push(what);
        }
    }

    fn timed(&mut self, what: &str, took: u64, bound: u64) {
        let holds = !timed() || took <= bound;
        self.unless(holds, format!("{what} took {took} ms, over {bound} ms"));
    }

    fn none(self, case: &str) {
        assert!(self.0.is_empty(), "{case}: {:?}", self.0);
    }
}

struct Grown {
    first: Sample,
    last: Sample,
    thirds: [(u64, u64); 3],
}

fn sample_period(length_ms: u64) -> u64 {
    (length_ms / 60).max(10_000)
}

fn restart(case: Case, name: &str, root: &Path, data: &Path, live: Live, ids: &[String]) {
    let deadline = Duration::from_secs(600);
    live.stop(name, "length-end", root);
    let stopped = now_ms();
    let read = status(name, "stopped-root", data, stopped);
    assert_eq!(
        (read.state.as_str(), read.pending),
        ("quiet", 0),
        "{name}: the stopped root"
    );
    let mut live = begin(root, &case.root().join("steps-2.log"), deadline);
    live.start_row(name, "standing-root");
    live.rest();
    live.stop(name, "end", root);
    assert!(
        whole(name, data, ids),
        "{name}: an arrival is no handled event"
    );
    case.finish();
}

#[test]
fn an_idle_service_keeps_its_root_and_its_process_over_the_length() {
    let name = "idle";
    let length = knob(MINUTES) * 60_000;
    let case = Case::new("hour-idle");
    let (root, data) = made(&case);
    let deadline = Duration::from_millis(length + 600_000);
    let mut live = begin(&root, &case.root().join("steps-1.log"), deadline);
    live.start_row(name, "new-root");
    let mut producer = Producer::over(&data);
    for nth in 0..2 {
        producer.append(&format!("base-{nth:03}"));
    }
    producer.close();
    live.ended(2, IDLE * 3);
    let began = live.rest();
    let mut sampler = Sampler::new(name, &root, began);
    let period = sample_period(length);
    let count = length / period;
    for nth in 0..=count {
        sleep_until(began + nth * period + idle_ms() / 2);
        live.tail.pull();
        assert!(live.child.running(), "{name}: the service ended");
        sampler.take(live.child.id(), &live.tail);
    }
    let waits = live.tail.waits_between(began, began + length) as u64;
    let step_ms = if timed() { 100 } else { MARGIN_MS };
    let (least, most) = (length / (idle_ms() + step_ms), length / idle_ms());
    println!(
        "idle: case={name} length_ms={length} waits={waits} least={least} most={most} steps=[{}]",
        live.tail.kinds()
    );
    let mut faults = Faults::default();
    faults.unless(
        (least..=most).contains(&waits),
        format!("{name}: the loop made {waits} waits"),
    );
    let Grown { first, last, .. } = sampler.report(&mut faults);
    faults.unless(
        (first.threads, first.fds, first.ends, first.main)
            == (last.threads, last.fds, last.ends, last.main),
        format!("{name}: the idle service moved from {first:?} to {last:?}"),
    );
    let anon = last.anon_kb.saturating_sub(first.anon_kb);
    println!(
        "level: case={name} main_bytes={} anon_grew_kb={anon}",
        last.main
    );
    faults.unless(
        !timed() || anon <= 1_024,
        format!("{name}: the idle service grew by {anon} kB of memory"),
    );
    restart(case, name, &root, &data, live, &producer.ids);
    faults.none(name);
}

struct Feed {
    began: u64,
    length: u64,
    pause_began: u64,
    paused: u64,
    resume_began: u64,
    resumed: u64,
}

fn feed_rows(name: &str, feed: &Feed, tail: &Tail, at: &[u64], faults: &mut Faults) {
    let claim = tail.first("claimed", feed.resumed);
    let claim = claim.expect("a claim behind the resume");
    let caught = tail.waits.iter().find(|wait| **wait >= claim);
    let caught = *caught.expect("a wait behind the resume's drain");
    let held_from = feed.pause_began.saturating_sub(idle_ms() + MARGIN_MS);
    let between = |step: &&Step| step.at > feed.paused && step.at < feed.resume_began;
    let under: Vec<&Step> = tail.steps.iter().filter(between).collect();
    let claims = under.iter().filter(|step| step.name == "claimed").count();
    let stored = under.iter().filter(|step| step.name == "paused-stored");
    let held = at.iter().filter(|at| (held_from..caught).contains(at));
    println!(
        "pause: case={name} length_ms={} claims_under_the_pause={claims} storing_steps_under_it={} \
         held_or_behind_the_backlog={} first_claim_behind_resume_ms={} caught_up_behind_resume_ms={}",
        feed.resume_began - feed.paused,
        stored.count(),
        held.count(),
        claim - feed.resumed,
        caught - feed.resumed,
    );
    faults.unless(
        claims == 0,
        format!("{name}: {claims} claims under the pause"),
    );
    faults.timed(
        &format!("{name}: the first claim behind the resume"),
        claim - feed.resumed,
        idle_ms() + MARGIN_MS,
    );
    let tenth = |time: u64| (time.saturating_sub(feed.began) * 10 / feed.length).min(9);
    let mut waits: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for (appended, end) in at.iter().zip(&tail.ends).skip(BASE) {
        if !(held_from..caught).contains(appended) {
            let wait = end.saturating_sub(*appended);
            waits.entry(tenth(*appended)).or_default().push(wait);
        }
    }
    let bound = idle_ms() + MARGIN_MS;
    for (part, waits) in &waits {
        spread(name, "wait", *part, waits);
        let most = waits.iter().copied().max().unwrap_or(0);
        faults.timed(&format!("{name}: a wait of tenth {part}"), most, bound);
    }
    let mut handled: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    let mut claimed = None;
    for step in &tail.steps {
        match (step.name.as_str(), claimed) {
            ("claimed", _) => claimed = Some(step.at),
            ("ended-Finished", Some(from)) => {
                handled.entry(tenth(from)).or_default().push(step.at - from);
                claimed = None;
            }
            _ => {}
        }
    }
    let means: Vec<u64> = handled
        .iter()
        .map(|(part, took)| spread(name, "claim-to-end", *part, took))
        .collect();
    let (first, last) = (means[0], means[means.len() - 1]);
    let mut seeks: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for pair in tail.steps.windows(2) {
        if is_end(&pair[0]) && pair[1].name == "claimed" {
            let took = pair[1].at - pair[0].at;
            seeks.entry(tenth(pair[1].at)).or_default().push(took);
        }
    }
    for (part, took) in &seeks {
        spread(name, "end-to-claim", *part, took);
    }
    println!("pace: case={name} first_tenth_mean_us={first} last_tenth_mean_us={last}");
    faults.unless(
        !timed() || last < first * 2,
        format!("{name}: a task took {last} us at the end against {first} us at the start"),
    );
}

#[test]
fn a_fed_service_keeps_its_waits_and_grows_by_the_arrival_over_the_length() {
    let name = "fed";
    let seconds = knob(MINUTES) * 60;
    let (new, repeats) = (knob(NEW_A_SECOND), knob(REPEATS_A_SECOND));
    let case = Case::new("hour-fed");
    let (root, data) = made(&case);
    let deadline = Duration::from_secs(seconds + 900);
    let mut live = begin(&root, &case.root().join("steps-1.log"), deadline);
    live.start_row(name, "new-root");
    let mut producer = Producer::over(&data);
    for nth in 0..BASE {
        producer.append(&format!("base-{nth:03}"));
    }
    live.ended(BASE, IDLE * 3);
    let began = live.rest();
    let mut sampler = Sampler::new(name, &root, began);
    let period = sample_period(seconds * 1_000) / 1_000;
    let pause_at = seconds / 3;
    let resume_at = (seconds * 5 / 12).max(pause_at + WORD_GAP_MS / 1_000);
    let mut feed = Feed {
        began,
        length: seconds * 1_000,
        pause_began: 0,
        paused: 0,
        resume_began: 0,
        resumed: 0,
    };
    let stride = (new + repeats).checked_div(repeats).unwrap_or(u64::MAX);
    let mut faults = Faults::default();
    for second in 0..seconds {
        sleep_until(began + second * 1_000);
        assert!(live.child.running(), "{name}: the service ended");
        if second % period == 0 {
            live.tail.pull();
            sampler.take(live.child.id(), &live.tail);
        }
        if second == pause_at {
            let (again, _, said) = road(name, "pause", &root, &data, live, deadline);
            live = again;
            (feed.pause_began, feed.paused) = (said.began, said.at);
        } else if second == resume_at {
            let (again, _, said) = road(name, "resume", &root, &data, live, deadline);
            live = again;
            (feed.resume_began, feed.resumed) = (said.began, said.at);
        } else if second % 60 == 45 {
            let said = say(name, "status", &data);
            let what = format!(
                "{name}: at {second} s the word beside the service answered {}",
                said.code
            );
            faults.unless(said.code == 3, what);
        }
        for nth in 0..new + repeats {
            if (nth + 1) % stride == 0 {
                producer.repeat(1);
            } else {
                producer.append(&format!("fed-{second:05}-{nth:02}"));
            }
        }
    }
    producer.close();
    let total = producer.ids.len();
    live.ended(total, Duration::from_secs(600));
    live.rest();
    live.tail.pull();
    sampler.take(live.child.id(), &live.tail);
    println!(
        "fed: case={name} seconds={seconds} new_a_second={new} repeats_a_second={repeats} arrivals={total} \
         ends={} steps=[{}]",
        live.tail.ends.len(),
        live.tail.kinds()
    );
    feed_rows(name, &feed, &live.tail, &producer.at, &mut faults);
    let Grown {
        first,
        last,
        thirds,
    } = sampler.report(&mut faults);
    faults.unless(
        (first.threads, first.fds) == (last.threads, last.fds),
        format!("{name}: threads and descriptors moved from {first:?} to {last:?}"),
    );
    let ((disk, memory), (late_disk, late_memory)) = (thirds[0], thirds[2]);
    let level = late_disk <= disk * 5 / 4 && late_memory <= memory * 5 / 4;
    faults.unless(
        !timed() || seconds < 1_800 || level,
        format!(
            "{name}: an end grew the files by {late_disk} bytes and the memory by {late_memory} bytes in the \
             last third, against {disk} and {memory} in the first"
        ),
    );
    restart(case, name, &root, &data, live, &producer.ids);
    faults.none(name);
}

const BATCHES: [(&str, &[usize], &[usize]); 3] = [
    ("tail", &[63, 0], &[1]),
    ("head", &[0, 127, 0], &[1, 2]),
    ("between", &[64, 0, 64, 0], &[2, 2]),
];

#[test]
fn a_new_key_among_repeats_waits_one_idle_period_for_each_page_of_repeats_alone() {
    let name = "mixed";
    let case = Case::new("hour-mixed");
    let (root, data) = made(&case);
    let deadline = Duration::from_secs(600);
    let mut live = begin(&root, &case.root().join("steps-1.log"), deadline);
    let mut producer = Producer::over(&data);
    for nth in 0..BASE {
        producer.append(&format!("base-{nth:03}"));
    }
    producer.close();
    live.ended(BASE, IDLE * 3);
    for (batch, parts, periods) in BATCHES {
        let rested = live.rest();
        let first = producer.ids.len();
        let mut ahead = Vec::new();
        let mut repeats = 0;
        for part in parts {
            if *part == 0 {
                producer.append(&format!("{batch}-{}", ahead.len()));
                ahead.push(repeats);
            } else {
                producer.repeat(*part);
                repeats += part;
            }
        }
        producer.close();
        let batched = now_ms();
        let limit = IDLE * (4 + u32::try_from(repeats / PAGE).expect("a count of pages"));
        live.ended(producer.ids.len(), limit);
        let mut steps = live.tail.steps.iter().filter(|step| step.at > rested);
        let in_one_wait = steps.all(|step| step.at > batched);
        for (nth, repeats) in ahead.iter().enumerate() {
            let (appended, end) = (producer.at[first + nth], live.tail.ends[first + nth]);
            let waits = live.tail.waits_between(rested, end);
            println!(
                "mixed: batch={batch} key={nth} repeats_ahead={repeats} wait_ms={} since_rest_ms={} waits={waits} \
                 periods={} appended_in_one_wait={in_one_wait}",
                end.saturating_sub(appended),
                end.saturating_sub(rested),
                periods[nth],
            );
            if !in_one_wait {
                continue;
            }
            assert_eq!(
                waits, periods[nth],
                "{name} {batch} {nth}: the loop's waits"
            );
            let most = periods[nth] as u64 * idle_ms() + MARGIN_MS;
            within(
                &format!("{name} {batch} {nth}: the new key's wait"),
                end.saturating_sub(rested),
                most,
            );
        }
    }
    println!("steps: case={name} [{}]", live.tail.kinds());
    live.rest();
    live.stop(name, "end", &root);
    assert!(
        whole(name, &data, &producer.ids),
        "{name}: an arrival is no handled event"
    );
    case.finish();
}

#[test]
fn repeats_under_a_pause_keep_a_new_key_out_of_the_pending_count_one_idle_period_a_page() {
    let name = "paused-repeats";
    let case = Case::new("hour-paused-repeats");
    let (root, data) = made(&case);
    let deadline = Duration::from_secs(600);
    let mut live = begin(&root, &case.root().join("steps-1.log"), deadline);
    let mut producer = Producer::over(&data);
    for nth in 0..BASE {
        producer.append(&format!("base-{nth:03}"));
    }
    producer.close();
    live.ended(BASE, IDLE * 3);
    let rested = live.rest();
    sleep_until(rested + 500);
    let (live, _, paused) = road(name, "pause", &root, &data, live, deadline);
    let mut live = live;
    let next = live.until(IDLE * 4, "a wait behind the pause", |tail| {
        tail.waits.iter().copied().find(|at| *at > paused.at)
    });
    producer.repeat(2 * PAGE);
    let appended = producer.append("fresh");
    producer.close();
    sleep_until(paused.began + WORD_GAP_MS);
    let unread = say(name, "status", &data);
    let word = now_ms();
    let stored = live.until(IDLE * 6, "the new key's event", |tail| {
        tail.first("paused-stored", appended)
    });
    let waits = live.tail.waits_between(next, stored);
    let mut steps = live.tail.steps.iter().filter(|step| step.at > next);
    let in_one_wait = steps.all(|step| step.at > appended) && word < stored;
    println!(
        "paused-repeats: appended_behind_wait_ms={} word_behind_append_ms={} stored_behind_append_ms={} \
         waits_ahead_of_the_event={waits} first_word_status={} appended_in_one_wait={in_one_wait}",
        appended - next,
        word - appended,
        stored - appended,
        unread.code,
    );
    sleep_until(word + WORD_GAP_MS);
    let read = say(name, "status", &data);
    let word = now_ms();
    if in_one_wait {
        assert_eq!(waits, 3, "{name}: the waits ahead of the event");
    }
    assert_eq!(
        (unread.code, read.code),
        (3, 3),
        "{name}: the words beside the paused service"
    );
    sleep_until(word + WORD_GAP_MS);
    let (live, read, resumed) = road(name, "resume", &root, &data, live, deadline);
    let mut live = live;
    assert_eq!(
        (read.state.as_str(), read.pending),
        ("paused", 1),
        "{name}: the word on the stopped root, behind the event"
    );
    let end = live.ended(BASE + 1, IDLE * 3);
    let wait = end.saturating_sub(resumed.at);
    println!(
        "resume: case={name} wait_ms={wait} steps=[{}]",
        live.tail.kinds()
    );
    within(
        &format!("{name}: the end behind the resume"),
        wait,
        idle_ms() + MARGIN_MS,
    );
    live.rest();
    live.stop(name, "end", &root);
    assert!(
        whole(name, &data, &producer.ids),
        "{name}: an arrival is no handled event"
    );
    case.finish();
}

const APPENDS: (&str, u64) = ("TOD_HOUR_APPENDS", 300);

const BACKLOG: (&str, u64) = ("TOD_HOUR_BACKLOG", 192);

const WINDOW_S: (&str, u64) = ("TOD_HOUR_WINDOW_S", 30);

const FEED: (&str, u64) = ("TOD_HOUR_FEED", 0);

fn seeks(tail: &Tail, from: u64) -> Vec<(usize, u64)> {
    let mut found = Vec::new();
    let mut ended = 0;
    for pair in tail.steps.windows(2) {
        if pair[1].at < from {
            continue;
        }
        ended += usize::from(is_end(&pair[1]));
        if is_end(&pair[0]) && pair[1].name == "claimed" {
            found.push((ended, pair[1].at - pair[0].at));
        }
    }
    found
}

#[test]
fn a_pending_backlog_behind_a_pause_is_bound_a_page_a_pass_and_slows_each_claim() {
    let name = "backlog";
    let count = usize::try_from(knob(BACKLOG)).expect("a count");
    let case = Case::new("hour-backlog");
    let (root, data) = made(&case);
    let deadline = Duration::from_secs(3_600);
    let mut live = begin(&root, &case.root().join("steps-1.log"), deadline);
    let mut producer = Producer::over(&data);
    for nth in 0..BASE + 3 * PAGE {
        producer.append(&format!("free-{nth:03}"));
    }
    producer.close();
    let free_limit = IDLE * 4 + Duration::from_millis((BASE + 3 * PAGE) as u64 * 250);
    live.ended(BASE + 3 * PAGE, free_limit);
    let free = seeks(&live.tail, 0);
    let free: Vec<u64> = free.iter().map(|(_, took)| *took).collect();
    let free_us = spread(name, "end-to-claim-with-no-backlog", 0, &free);
    let mut sorted = free.clone();
    sorted.sort_unstable();
    let slow_ms = (sorted[sorted.len() / 2] * 10).max(10);
    let rested = live.rest();
    sleep_until(rested + 500);
    let (live, _, paused) = road(name, "pause", &root, &data, live, deadline);
    let mut live = live;
    let began = Instant::now();
    let mut last = paused.at;
    for nth in 0..count {
        last = producer.append(&format!("held-{nth:06}"));
    }
    producer.close();
    let appended = began.elapsed().as_millis();
    let limit = IDLE * 6 + Duration::from_millis(count as u64 * 10);
    let stored = live.until(limit, "the take-in's rest under the pause", |tail| {
        let behind = |step: &&Step| is_wait(step) && step.at > last;
        let wait = tail.steps.iter().position(|step| behind(&step))?;
        let rest = tail.steps[wait..].iter().find(|step| step.name == "paused");
        rest.map(|step| step.at)
    });
    sleep_until(stored.max(paused.at + WORD_GAP_MS));
    let under = live.tail.steps.iter().filter(|step| step.at > paused.at);
    let claims = under.filter(|step| step.name == "claimed").count();
    let (live, held, resumed) = road(name, "resume", &root, &data, live, deadline);
    let mut live = live;
    println!(
        "backlog: case={name} count={count} append_ms={appended} stored_behind_last_append_ms={} \
         pending={} claims_under_the_pause={claims} no_backlog_seek_us={free_us}",
        stored.saturating_sub(last),
        held.pending,
    );
    assert_eq!(
        (held.state.as_str(), held.pending, claims),
        ("paused", count as u64, 0),
        "{name}: the word on the stopped root, under the pause"
    );
    let window = knob(WINDOW_S) * 1_000;
    let (feed, mut fed) = (knob(FEED), 0_u64);
    while now_ms() < resumed.at + window {
        live.tail.pull();
        assert!(live.child.running(), "{name}: the service ended");
        if live.tail.ends.len() >= producer.ids.len() && live.tail.resting().is_some() {
            break;
        }
        if feed > 0 && now_ms() >= resumed.at + fed / feed * 1_000 {
            for _ in 0..feed {
                producer.append(&format!("late-{fed:06}"));
                fed += 1;
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    producer.close();
    if feed > 0 {
        std::thread::sleep(IDLE);
        live.tail.pull();
        let ended = live.tail.ends.iter().filter(|at| **at > resumed.at).count();
        let beside = say(name, "status", &data);
        assert_eq!(beside.code, 3, "{name}: tod status beside the live service");
        println!(
            "feed: case={name} a_second={feed} appended_behind_the_resume={fed} ended_behind_the_resume={ended} \
             pending_at_the_resume={count} not_ended_behind_the_window={}",
            producer.ids.len() - live.tail.ends.len()
        );
    }
    let drained = live.tail.ends.len() >= producer.ids.len();
    let found = seeks(&live.tail, resumed.at);
    let slow = found.iter().filter(|(_, took)| *took >= slow_ms).count();
    let eighth = (count / 8).max(1);
    let mut parts: BTreeMap<usize, Vec<u64>> = BTreeMap::new();
    for (ended, took) in found.iter().skip(slow) {
        parts.entry(ended / eighth).or_default().push(*took);
    }
    for (part, took) in &parts {
        let left = count.saturating_sub(part * eighth);
        let mean_us = took.iter().sum::<u64>() * 1_000 / took.len() as u64;
        println!(
            "drain: case={name} pending_at_most={left} claims={} mean_end_to_claim_us={mean_us}",
            took.len()
        );
    }
    let first = live.tail.first("claimed", resumed.at).unwrap_or(resumed.at);
    let ends = live.tail.ends.iter().filter(|at| **at > resumed.at).count();
    let last_end = live.tail.ends.last().copied().unwrap_or(first);
    println!(
        "resume: case={name} first_claim_ms={} passes_of_{slow_ms}_ms_or_more={slow} pages={} ends={ends} of={count} \
         in_ms={} drained={drained} steps=[{}]",
        first.saturating_sub(resumed.at),
        count.div_ceil(PAGE),
        last_end.saturating_sub(first),
        live.tail.kinds()
    );
    if drained {
        live.rest();
    }
    live.stop(name, "end", &root);
    assert!(
        accounted(name, &data, &producer.ids, drained),
        "{name}: an arrival is no event, or a handled event has no finished task"
    );
    case.finish();
}

const RANGE: u64 = 1 << 20;

const RANGE_NEW: u64 = 200;

fn offer(name: &str, place: &str, data: &Path, id: &str) -> Result<u64, String> {
    let spool = IntakeSpool::open(&data.join(SPOOL)).expect("the case's spool handle");
    let appended = spool.append(&support::source(), &arrival(id));
    let left = spool.left(&support::source()).expect("the positions left");
    let answer = appended
        .map(|_| left)
        .map_err(|refusal| refusal.to_string());
    println!("offer: case={name} place={place} id={id} left={left} answer={answer:?}");
    answer
}

fn told(name: &str, place: &str, root: &Path, data: &Path, code: i32) -> String {
    let said = say(name, "status", data);
    assert_eq!(said.code, code, "{name} {place}: the status word");
    for line in said.out.lines() {
        println!("said: case={name} place={place} {line}");
    }
    let health = std::fs::read_to_string(root.join("var/tod/health.json"));
    let health = health.unwrap_or_default();
    println!("health: case={name} place={place} {}", health.trim());
    let source = said.out.lines().find(|line| line.starts_with("source="));
    if let Some(source) = source {
        let position: u64 = field(source, "position=")
            .parse()
            .expect("the position of the source's line");
        println!(
            "position: case={name} place={place} acknowledged_in_the_range={} of={RANGE}",
            position % RANGE
        );
    }
    format!("{}\n{health}", said.out)
}

#[test]
fn each_append_takes_one_position_of_the_spools_range_and_no_word_prints_what_is_left() {
    let name = "range";
    let asked = knob(APPENDS);
    let case = Case::new("hour-range");
    let (root, data) = made(&case);
    let deadline = Duration::from_secs(900);
    let mut live = begin(&root, &case.root().join("steps-1.log"), deadline);
    let mut producer = Producer::over(&data);
    for nth in 0..BASE {
        producer.append(&format!("base-{nth:03}"));
    }
    producer.close();
    live.ended(BASE, IDLE * 3);
    live.rest();
    live.stop(name, "ahead-of-the-appends", &root);
    let source = support::source();
    let spool = IntakeSpool::open(&data.join(SPOOL)).expect("the case's spool handle");
    let before = spool.left(&source).expect("the positions left");
    let began = Instant::now();
    let (mut accepted, mut refusal) = (0_u64, None);
    for nth in 0..asked {
        let id = if nth < RANGE_NEW {
            format!("range-{nth:04}")
        } else {
            producer.ids[usize::try_from(nth).expect("a count") % BASE].clone()
        };
        match spool.append(&source, &arrival(&id)) {
            Ok(_) if nth < RANGE_NEW => producer.ids.push(id),
            Ok(_) => {}
            Err(refused) => {
                refusal = Some(refused.to_string());
                break;
            }
        }
        accepted += 1;
        if accepted % 65_536 == 0 {
            let elapsed = began.elapsed().as_millis();
            println!("range: case={name} accepted={accepted} elapsed_ms={elapsed}");
        }
    }
    let left = spool.left(&source).expect("the positions left");
    drop(spool);
    println!(
        "range: case={name} asked={asked} accepted={accepted} left_before={before} left_behind={left} \
         refusal={refusal:?} took_ms={}",
        began.elapsed().as_millis()
    );
    assert_eq!(
        (before, before - left),
        (RANGE - BASE as u64, accepted),
        "{name}: each append takes one position"
    );
    let exhausted = refusal.as_ref();
    let exhausted = exhausted.is_some_and(|text| text.contains(tod_intake_spool::EXHAUSTED));
    assert_eq!(
        (exhausted, left == 0),
        (asked > before, asked >= before),
        "{name}: the refusal at the range's end"
    );
    let stopped = told(name, "stopped-root", &root, &data, 0);
    let word = now_ms();
    let mut live = begin(&root, &case.root().join("steps-2.log"), deadline);
    live.start_row(name, "behind-the-appends");
    live.ended(producer.ids.len() - BASE, IDLE * 8);
    sleep_until(word + WORD_GAP_MS);
    let beside = told(name, "beside-the-service", &root, &data, 3);
    let names = |text: &String| text.contains("left") || text.contains("exhaust");
    assert!(
        !names(&stopped) && !names(&beside),
        "{name}: a word or the health file names the range"
    );
    if exhausted {
        let late = offer(name, "beside-the-service", &data, "late-0");
        assert!(late.is_err(), "{name}: an append past the range");
        live.rest();
        live.stop(name, "exhausted", &root);
        live = begin(&root, &case.root().join("steps-3.log"), deadline);
        live.start_row(name, "next-start");
        let late = offer(name, "behind-the-next-start", &data, "late-1");
        assert!(late.is_err(), "{name}: an append behind the next start");
    }
    live.rest();
    live.stop(name, "end", &root);
    let at_the_end = told(name, "stopped-at-the-end", &root, &data, 0);
    assert!(
        !names(&at_the_end),
        "{name}: a word or the health file names the range"
    );
    assert!(
        whole(name, &data, &producer.ids),
        "{name}: an arrival is no handled event"
    );
    case.finish();
}
