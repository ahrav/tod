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
use std::fs::File;
use std::io::Write;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tod::serve::Host;
use tod::serve::host::HostFns;
use tod::serve::layout::SPOOL;
use tod::serve::run::{ALERTS_MS, IDLE, Stepped, Wait, Woke};
use tod::serve::setup::STALE_AFTER_MS;
use tod::serve::stop::Stop;
use tod::stores;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{Record, RecordKind};
use tod_core::records::{DeliveryKey, EventKind, EventStatus, PENDING_AFTER_MS, TaskState};
use tod_core::verbs::LEASE_TERM_MS;
use tod_intake_spool::IntakeSpool;
use tod_kernel::PassKind;

use support::{Case, Child, OUT};

const TOD: &str = env!("CARGO_BIN_EXE_tod");

const CHILD: &str = "child";

const START: &str = "TOD_FIGURES_START";

const PARENT: &str = "TOD_FIGURES_PARENT";

const STEPS: &str = "TOD_FIGURES_STEPS";

const TIMED: &str = "TOD_FIGURES_TIMED";

const ANSWERED: &str = "# child: entry answered";

const CHILD_DEADLINE: Duration = Duration::from_secs(900);

const MARGIN_MS: u64 = 1_000;

const PAGE: usize = 64;

const SINGLES: (&str, usize) = ("TOD_FIGURES_SINGLES", 12);

const BURST: (&str, usize) = ("TOD_FIGURES_BURST", 200);

const DRAIN: (&str, usize) = ("TOD_FIGURES_DRAIN", 300);

const KILLS: (&str, usize) = ("TOD_FIGURES_KILLS", 4);

const PAUSE_AFTER_MS: (&str, usize) = ("TOD_FIGURES_PAUSE_AFTER_MS", 0);

fn knob((name, default): (&str, usize)) -> usize {
    let set = std::env::var(name).ok();
    set.and_then(|text| text.parse().ok()).unwrap_or(default)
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
    let timed = std::env::var_os(TIMED).is_some();
    assert!(
        !timed || took <= bound,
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

fn read_steps(path: &Path) -> Vec<Step> {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let whole = text.rfind('\n').map_or("", |end| &text[..end]);
    let parsed = whole.lines().filter_map(|line| {
        let (at, name) = line.split_once(' ')?;
        Some(Step {
            at: at.parse().ok()?,
            name: name.to_owned(),
        })
    });
    parsed.collect()
}

fn is_wait(step: &Step) -> bool {
    step.name.starts_with("wait ")
}

fn is_end(step: &Step) -> bool {
    step.name == "ended-Finished"
}

fn ends(steps: &[Step]) -> Vec<u64> {
    let ended = steps.iter().filter(|step| is_end(step));
    ended.map(|step| step.at).collect()
}

fn resting(steps: &[Step]) -> Option<u64> {
    steps
        .last()
        .filter(|step| is_wait(step))
        .map(|step| step.at)
}

fn waits_between(steps: &[Step], from: u64, to: u64) -> usize {
    let inside = |step: &&Step| is_wait(step) && step.at >= from && step.at < to;
    steps.iter().filter(inside).count()
}

fn kinds(steps: &[Step]) -> String {
    let mut counts: BTreeMap<&str, (usize, u64)> = BTreeMap::new();
    let mut earlier: Option<&Step> = None;
    for step in steps {
        let name = step.name.split(' ').next().unwrap_or("-");
        let timed = earlier.filter(|before| !is_wait(before) && !is_wait(step));
        let took = timed.map_or(0, |before| step.at - before.at);
        let entry = counts.entry(name).or_default();
        *entry = (entry.0 + 1, entry.1 + took);
        earlier = Some(step);
    }
    let shown = counts.iter();
    let shown = shown.map(|(name, (count, took))| format!("{name}={count}/{took}ms"));
    shown.collect::<Vec<String>>().join(" ")
}

struct Live {
    child: Child,
    steps: PathBuf,
    spawned: u64,
    lined: u64,
}

fn begin(root: &Path, steps: &Path) -> Live {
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
    let mut child = Child::within(command, "start", CHILD_DEADLINE);
    child.feed(keys.as_bytes());
    loop {
        let line = child.read_line(OUT, "");
        let line = line.unwrap_or_else(|stopped| panic!("{}", stopped.why));
        if support::started(&line).is_some() {
            return Live {
                child,
                steps: steps.to_path_buf(),
                spawned,
                lined: now_ms(),
            };
        }
        assert!(!line.starts_with(ANSWERED), "the start ended: {line}");
    }
}

impl Live {
    fn steps(&self) -> Vec<Step> {
        read_steps(&self.steps)
    }

    fn until<T>(&mut self, limit: Duration, what: &str, found: impl Fn(&[Step]) -> Option<T>) -> T {
        let began = Instant::now();
        loop {
            let steps = self.steps();
            if let Some(value) = found(&steps) {
                return value;
            }
            assert!(self.child.running(), "{what}: the service ended");
            let tail = &steps[steps.len().saturating_sub(6)..];
            assert!(
                began.elapsed() < limit,
                "{what}: not within {limit:?}, last steps {tail:?}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn rest(&mut self) -> u64 {
        let limit = IDLE * 4;
        self.until(limit, "a wait of the loop", resting)
    }

    fn stop(mut self) -> Down {
        let pid = self.child.id();
        let began = Instant::now();
        assert!(self.child.signal(support::SIGTERM), "the signal is sent");
        let ran = self.child.ended();
        let took = began.elapsed().as_millis();
        Down {
            pid,
            signal: ran.status.signal(),
            code: ran.status.code(),
            took,
            steps: read_steps(&self.steps),
        }
    }
}

struct Down {
    pid: u32,
    signal: Option<i32>,
    code: Option<i32>,
    took: u128,
    steps: Vec<Step>,
}

fn stopped(case: &str, place: &str, root: &Path, live: Live) -> Down {
    let before = std::fs::read(root.join("var/tod/health.json")).ok();
    let down = live.stop();
    let after = std::fs::read(root.join("var/tod/health.json")).ok();
    let line = after.as_deref().map(String::from_utf8_lossy);
    let line = line.map_or_else(|| "none".to_owned(), |line| line.trim().to_owned());
    let names_pid = line.contains(&format!("\"pid\":{}", down.pid));
    let last = down.steps.last().map_or("-", |step| step.name.as_str());
    println!(
        "stop: case={case} place={place} signal={:?} code={:?} took_ms={} last_step={last:?} \
         health_kept={} health_names_the_stopped_pid={names_pid} health={line}",
        down.signal,
        down.code,
        down.took,
        before == after,
    );
    assert_eq!(
        (down.signal, down.code),
        (Some(support::SIGTERM), None),
        "{case} {place}: the stop"
    );
    let took = u64::try_from(down.took).expect("a stop's time");
    within(&format!("{case} {place}: the stop"), took, MARGIN_MS);
    assert_eq!(
        before, after,
        "{case} {place}: the stop wrote the health file"
    );
    down
}

fn road(
    name: &str,
    word: &str,
    root: &Path,
    data: &Path,
    live: Live,
    steps: &Path,
) -> (Live, Said) {
    let beside = say(name, word, data);
    assert_eq!(beside.code, 3, "{name}: tod {word} beside the live service");
    let sent = now_ms();
    let down = stopped(name, &format!("for-the-{word}"), root, live);
    let said = say(name, word, data);
    assert_eq!(said.code, 0, "{name}: tod {word} on the stopped root");
    let live = begin(root, steps);
    println!(
        "road: case={name} word={word} stop_ms={} start_ms={} out_of_service_ms={}",
        down.took,
        live.lined.saturating_sub(live.spawned),
        live.lined.saturating_sub(sent)
    );
    (live, said)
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
}

impl Producer {
    fn over(data: &Path) -> Self {
        Self {
            dir: data.join(SPOOL),
            spool: None,
            ids: Vec::new(),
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
        at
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
    let opened = stores::open_on(data, tod::load::host_clock()).expect("the stores open");
    let events = support::events(&opened.records);
    let tasks = support::tasks(&opened.records);
    let done = |task: &&tod_core::records::Task| task.state == TaskState::Done;
    let done: Vec<String> = tasks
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
         unbound={unbound} unheld={unheld} doubled={doubled} missing={missing}"
    );
    let faults = [unhandled, unbound, unheld, doubled, missing];
    (events, tasks, done) == (arrivals, arrivals, arrivals)
        && faults.iter().all(|count| *count == 0)
}

struct Said {
    code: i32,
    out: String,
    at: u64,
}

fn say(case: &str, word: &str, data: &Path) -> Said {
    let began = Instant::now();
    let mut command = Command::new(TOD);
    command.arg(word).arg(data).stdin(Stdio::null());
    let output = command.output().expect("the built binary runs");
    let (took, at) = (began.elapsed().as_millis(), now_ms());
    let shown = data.to_str().expect("a UTF-8 case path");
    let err = String::from_utf8_lossy(&output.stderr).replace(shown, "<data>");
    let said = Said {
        code: output.status.code().expect("an exit status"),
        out: String::from_utf8_lossy(&output.stdout).into_owned(),
        at,
    };
    println!(
        "word: case={case} word={word} status={} took_ms={took} out_lines={} stderr={:?}",
        said.code,
        said.out.lines().count(),
        err.lines().next().unwrap_or("-")
    );
    for line in said.out.lines() {
        println!("said: case={case} word={word} {line}");
    }
    said
}

fn field<'a>(text: &'a str, name: &str) -> &'a str {
    let found = text
        .split_whitespace()
        .find_map(|word| word.strip_prefix(name));
    found.unwrap_or("-")
}

fn spread(case: &str, what: &str, values: &[u64]) {
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    let (Some(least), Some(most)) = (sorted.first(), sorted.last()) else {
        return;
    };
    let middle = sorted[sorted.len() / 2];
    let count = sorted.len();
    println!(
        "spread: case={case} of={what} count={count} min_ms={least} median_ms={middle} max_ms={most}"
    );
}

fn last_wait_before(steps: &[Step], at: u64) -> Option<u64> {
    let earlier = steps.iter().filter(|step| is_wait(step) && step.at <= at);
    earlier.map(|step| step.at).next_back()
}

fn finish(case: Case, name: &str, root: &Path, data: &Path, live: Live, ids: &[String]) {
    let mut live = live;
    live.rest();
    stopped(name, "end", root, live);
    assert!(
        whole(name, data, ids),
        "{name}: an arrival is no handled event"
    );
    case.finish();
}

#[test]
fn an_arrival_into_an_idle_service_waits_at_most_one_idle_period() {
    let name = "single";
    let case = Case::new("figures-single");
    let (root, data) = made(&case);
    let mut live = begin(&root, &case.root().join("steps-1.log"));
    let mut producer = Producer::over(&data);
    let bound = idle_ms() + MARGIN_MS;
    let mut waited = Vec::new();
    for nth in 0..knob(SINGLES) {
        let rested = live.rest();
        let offset = (nth as u64 * 1_300) % idle_ms();
        sleep_until(rested + offset);
        let appended = producer.append(&format!("single-{nth:03}"));
        producer.close();
        let limit = Duration::from_millis(bound * 3);
        let end = live.until(limit, "the end of one arrival", |steps| {
            ends(steps).get(nth).copied()
        });
        let steps = live.steps();
        let phase = last_wait_before(&steps, appended).map(|at| appended - at);
        let wait = end.saturating_sub(appended);
        let waits = waits_between(&steps, appended, end);
        let claim = |step: &&Step| step.name == "claimed" && step.at >= appended;
        let event = steps
            .iter()
            .find(claim)
            .map_or(wait, |step| step.at - appended);
        println!(
            "single: nth={nth} phase_ms={phase:?} event_ms={event} wait_ms={wait} waits_inside={waits} \
             bound_ms={bound}"
        );
        assert!(waits <= 1, "{name} {nth}: the loop waited {waits} times");
        within(&format!("{name} {nth}: the arrival's wait"), wait, bound);
        waited.push(wait);
    }
    spread(name, "wait", &waited);
    let steps = live.steps();
    let starts: Vec<u64> = steps.iter().filter(|s| is_wait(s)).map(|s| s.at).collect();
    let gaps: Vec<u64> = starts.windows(2).map(|pair| pair[1] - pair[0]).collect();
    spread(name, "wait-to-wait", &gaps);
    println!("steps: case={name} {}", kinds(&steps));
    let asked = steps.iter().filter(|s| is_wait(s));
    let asked = asked.filter(|s| field(&s.name, "asked_ms=") != idle_ms().to_string());
    assert_eq!(asked.count(), 0, "{name}: a wait of another period");
    finish(case, name, &root, &data, live, &producer.ids);
}

#[test]
fn a_burst_drains_with_no_idle_wait_inside() {
    let name = "burst";
    let case = Case::new("figures-burst");
    let (root, data) = made(&case);
    let mut live = begin(&root, &case.root().join("steps-1.log"));
    let mut producer = Producer::over(&data);
    let count = knob(BURST);
    live.rest();
    let first = now_ms();
    let mut last = first;
    for nth in 0..count {
        last = producer.append(&format!("burst-{nth:04}"));
    }
    producer.close();
    let limit = Duration::from_secs(300);
    let ended = live.until(limit, "the burst's last end", |steps| {
        let ended = ends(steps);
        (ended.len() >= count).then_some(ended)
    });
    let steps = live.steps();
    let (first_end, last_end) = (ended[0], ended[count - 1]);
    let inside = waits_between(&steps, first_end.max(last), last_end);
    let drain = last_end - first_end;
    let rate = (count as u64 - 1) * 1_000 / drain.max(1);
    println!(
        "burst: count={count} append_ms={} first_end_ms={} last_end_ms={} drain_ms={drain} ends_per_s={rate} \
         waits_inside={inside}",
        last - first,
        first_end.saturating_sub(first),
        last_end.saturating_sub(first),
    );
    println!("steps: case={name} {}", kinds(&steps));
    assert_eq!(inside, 0, "{name}: the loop waited inside the drain");
    let bound = idle_ms() + MARGIN_MS;
    let waited = first_end.saturating_sub(first);
    within(&format!("{name}: the first end"), waited, bound);
    finish(case, name, &root, &data, live, &producer.ids);
}

const REPEATS: [usize; 5] = [0, 64, 128, 320, 896];

const BASE: usize = 10;

fn beside(name: &str, repeats: usize, data: &Path, appended: u64, behind: u64) -> u64 {
    sleep_until(appended + behind);
    let said = say(name, "status", data);
    let source = said.out.lines().find(|line| line.starts_with("source="));
    let source = source.unwrap_or("-");
    let alerts = said.out.lines().filter(|line| line.starts_with("alert "));
    let read = (
        said.code,
        field(source, "state="),
        field(source, "pending="),
        alerts.count(),
    );
    println!(
        "beside: count={repeats} status={} state={} pending={} alerts={} last_good_check_age_ms={} \
         behind_append_ms={}",
        read.0,
        read.1,
        read.2,
        read.3,
        field(source, "last_good_check_age_ms="),
        said.at.saturating_sub(appended),
    );
    assert_eq!(read, (3, "-", "-", 0), "{name} {repeats}: {source}");
    said.at
}

#[test]
fn a_new_arrival_behind_repeats_waits_one_idle_period_a_page() {
    let name = "repeats";
    let case = Case::new("figures-repeats");
    let (root, data) = made(&case);
    let mut live = begin(&root, &case.root().join("steps-1.log"));
    let mut producer = Producer::over(&data);
    for nth in 0..BASE {
        producer.append(&format!("base-{nth:03}"));
    }
    producer.close();
    let limit = Duration::from_millis(idle_ms() * 3);
    live.until(limit, "the base's ends", |steps| {
        (ends(steps).len() >= BASE).then_some(())
    });
    for (handled, repeats) in (BASE..).zip(REPEATS) {
        let rested = live.rest();
        for nth in 0..repeats {
            producer.send(&format!("base-{:03}", nth % BASE));
        }
        let appended = producer.append(&format!("fresh-{repeats:03}"));
        producer.close();
        let pages = (repeats / PAGE) as u64;
        let mut said = Vec::new();
        if pages >= 2 {
            said.push(beside(name, repeats, &data, appended, idle_ms() + 2_000));
        }
        if pages * idle_ms() > PENDING_AFTER_MS + idle_ms() {
            let behind = PENDING_AFTER_MS + idle_ms();
            said.push(beside(name, repeats, &data, appended, behind));
        }
        let limit = Duration::from_millis((pages + 3) * idle_ms());
        let end = live.until(limit, "the new arrival's end", |steps| {
            ends(steps).get(handled).copied()
        });
        let steps = live.steps();
        let (wait, since_rest) = (end.saturating_sub(appended), end.saturating_sub(rested));
        let waits = waits_between(&steps, rested, end) as u64;
        let periods = pages + 1;
        let (least, most) = (periods * idle_ms(), periods * idle_ms() + MARGIN_MS);
        println!(
            "repeats: count={repeats} pages={pages} append_ms={} wait_ms={wait} since_rest_ms={since_rest} \
             waits={waits} least_ms={least} most_ms={most} words={} words_ahead_of_end={}",
            appended.saturating_sub(rested),
            said.len(),
            said.iter().filter(|at| **at < end).count(),
        );
        assert_eq!(waits, periods, "{name} {repeats}: the waits of the loop");
        assert!(
            since_rest >= least,
            "{name} {repeats}: the new arrival ended {since_rest} ms behind the loop's wait"
        );
        within(
            &format!("{name} {repeats}: the new arrival's wait"),
            wait,
            most,
        );
    }
    println!("steps: case={name} {}", kinds(&live.steps()));
    live.rest();
    stopped(name, "end", &root, live);
    assert!(
        whole(name, &data, &producer.ids),
        "{name}: an arrival is no handled event"
    );
    let (notes, _) = notes(&data);
    println!("notes: case={name} count={}", notes.len());
    assert_eq!(notes.len(), 0, "{name}: a note stands");
    case.finish();
}

fn signed(later: u64, earlier: u64) -> i64 {
    let (later, earlier) = (i64::try_from(later), i64::try_from(earlier));
    later.expect("a time") - earlier.expect("a time")
}

fn start_row(case: &str, live: &Live, last_end: u64) -> (i64, usize) {
    let steps = live.steps();
    let entry = steps.first().map_or(live.spawned, |step| step.at);
    let first = steps.get(1).map_or(entry, |step| step.at);
    let waits = waits_between(&steps, entry, last_end);
    let left = signed(last_end, live.lined);
    println!(
        "start: case={case} spawn_to_entry_ms={} entry_to_first_step_ms={} entry_to_line_ms={} \
         line_to_last_end_ms={left} waits_before_last_end={waits}",
        signed(entry, live.spawned),
        signed(first, entry),
        signed(live.lined, entry),
    );
    (left, waits)
}

#[test]
fn a_stop_in_the_idle_wait_ends_at_once_and_the_next_start_takes_what_arrived() {
    let name = "stop-idle";
    let case = Case::new("figures-stop-idle");
    let (root, data) = made(&case);
    let mut live = begin(&root, &case.root().join("steps-1.log"));
    let mut producer = Producer::over(&data);
    for nth in 0..3 {
        producer.append(&format!("up-{nth:03}"));
    }
    producer.close();
    let limit = Duration::from_millis(idle_ms() * 3);
    live.until(limit, "the first ends", |steps| {
        (ends(steps).len() >= 3).then_some(())
    });
    let rested = live.rest();
    sleep_until(rested + 1_000);
    stopped(name, "idle-wait", &root, live);
    for nth in 0..2 {
        producer.append(&format!("down-{nth:03}"));
    }
    producer.close();
    let mut live = begin(&root, &case.root().join("steps-2.log"));
    let ended = live.until(limit, "the ends behind the start", |steps| {
        let ended = ends(steps);
        (ended.len() >= 2).then_some(ended)
    });
    let (left, waits) = start_row(name, &live, ended[1]);
    assert_eq!(waits, 0, "{name}: the start waited ahead of the arrivals");
    let left = u64::try_from(left.max(0)).expect("a time");
    within(
        &format!("{name}: the arrivals of the stop"),
        left,
        MARGIN_MS,
    );
    finish(case, name, &root, &data, live, &producer.ids);
}

fn logged(files: &[PathBuf]) -> usize {
    let counts = files.iter().map(|file| ends(&read_steps(file)).len());
    counts.sum()
}

#[test]
fn a_stop_in_a_drain_leaves_work_that_the_next_start_handles_within_the_lease_term() {
    let name = "stop-drain";
    let case = Case::new("figures-stop-drain");
    let (root, data) = made(&case);
    let mut files = vec![case.root().join("steps-0.log")];
    let mut live = begin(&root, &files[0]);
    let mut producer = Producer::over(&data);
    let count = knob(DRAIN);
    let bound = LEASE_TERM_MS + idle_ms() + 2 * MARGIN_MS;
    for round in 0..knob(KILLS) {
        live.rest();
        let first = now_ms();
        for nth in 0..count {
            producer.append(&format!("drain-{round}-{nth:04}"));
        }
        producer.close();
        let limit = Duration::from_millis(idle_ms() * 3);
        live.until(limit, "the drain's first claim", |steps| {
            let claim = |step: &&Step| step.at >= first && step.name == "claimed";
            steps.iter().find(claim).map(|step| step.at)
        });
        std::thread::sleep(Duration::from_millis(400 + (round as u64 * 337) % 3_000));
        let down = stopped(name, "drain", &root, live);
        let last = down.steps.last().map_or("-", |step| step.name.as_str());
        let held = matches!(last, "claimed" | "started" | "relayed");
        files.push(case.root().join(format!("steps-{}.log", round + 1)));
        live = begin(&root, &files[round + 1]);
        let total = producer.ids.len();
        let mut next_word = live.lined + 10_000;
        loop {
            let late = now_ms() > live.lined + bound + idle_ms();
            if logged(&files) >= total || (late && resting(&live.steps()).is_some()) {
                break;
            }
            assert!(live.child.running(), "{name} {round}: the service ended");
            if now_ms() >= next_word {
                say(name, "status", &data);
                next_word += 10_000;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let steps = live.steps();
        let ended = ends(&steps);
        let last_end = ended.last().copied().unwrap_or(live.lined);
        let gaps = ended.windows(2).map(|pair| pair[1] - pair[0]);
        let gap = gaps.max().unwrap_or(0);
        let (left, waits) = start_row(name, &live, last_end);
        println!(
            "restart: case={name} round={round} run_held_at_stop={held} ended_here={} logged={} of={total} \
             largest_gap_ms={gap} line_to_last_end_ms={left} waits_before_last_end={waits} bound_ms={bound}",
            ended.len(),
            logged(&files),
        );
        println!("steps: case={name} start={} {}", round + 1, kinds(&steps));
        let most = (LEASE_TERM_MS / idle_ms() + 1) as usize;
        assert!(
            waits <= most,
            "{name} {round}: the loop waited {waits} times ahead of the last end"
        );
        let left = u64::try_from(left.max(0)).expect("a time");
        within(&format!("{name} {round}: the stop's work"), left, bound);
    }
    finish(case, name, &root, &data, live, &producer.ids);
}

fn notes(data: &Path) -> (Vec<(u64, String)>, Option<u64>) {
    let opened = stores::open_on(data, tod::load::host_clock()).expect("the stores open");
    let rows = support::rows(&opened.records, RecordKind::Note).into_iter();
    let notes = rows.filter_map(|row| match row {
        Record::Note(note) => {
            let sources = format!("{:?}", note.sources).replace(' ', "");
            Some((note.created_at.as_millis(), sources))
        }
        _ => None,
    });
    let events = support::events(&opened.records).into_iter();
    let pending = events.filter(|event| event.status == EventStatus::Pending);
    let oldest = pending.map(|event| event.created_at.as_millis()).min();
    (notes.collect(), oldest)
}

#[test]
fn the_service_alone_records_old_work_under_a_pause_within_one_alerts_period() {
    let name = "alerts";
    let case = Case::new("figures-alerts");
    let (root, data) = made(&case);
    let mut live = begin(&root, &case.root().join("steps-1.log"));
    let mut producer = Producer::over(&data);
    for nth in 0..2 {
        producer.append(&format!("base-{nth:03}"));
    }
    producer.close();
    let limit = Duration::from_millis(idle_ms() * 3);
    live.until(limit, "the base's ends", |steps| {
        (ends(steps).len() >= 2).then_some(())
    });
    live.rest();
    std::thread::sleep(Duration::from_millis(knob(PAUSE_AFTER_MS) as u64));
    let (live, paused) = road(
        name,
        "pause",
        &root,
        &data,
        live,
        &case.root().join("steps-2.log"),
    );
    let mut live = live;
    let mut appended = 0;
    for nth in 0..3 {
        appended = producer.append(&format!("held-{nth:03}"));
    }
    producer.close();
    let taken = live.until(limit, "the take-in under the pause", |steps| {
        let stored = |step: &&Step| step.name == "paused-stored";
        steps.iter().find(stored).map(|step| step.at)
    });
    let bound = ALERTS_MS + idle_ms() + MARGIN_MS;
    sleep_until(taken + PENDING_AFTER_MS + bound + MARGIN_MS);
    live.rest();
    println!("steps: case={name} start=2 {}", kinds(&live.steps()));
    let down = stopped(name, "paused", &root, live);
    let claims = claims_behind(&down.steps, paused.at);
    println!("pause: case={name} place=idle claims_behind_the_word={claims}");
    assert_eq!(claims, 0, "{name}: a claim under the pause");
    let (notes, oldest) = notes(&data);
    let oldest = oldest.expect("a pending event under the pause");
    let onset = oldest + PENDING_AFTER_MS;
    for (created, sources) in &notes {
        let behind = signed(*created, onset);
        println!(
            "note: case={name} created_at_ms={created} behind_onset_ms={behind} sources={sources}"
        );
    }
    let own = |(_, sources): &&(u64, String)| sources.contains("SourceCursor");
    let own: Vec<i64> = notes
        .iter()
        .filter(own)
        .map(|(at, _)| signed(*at, onset))
        .collect();
    println!(
        "alerts: case={name} notes={} taken_behind_append_ms={} oldest_pending_at_ms={oldest} onset_ms={onset} \
         recorded_behind_onset_ms={own:?} bound_ms={bound}",
        notes.len(),
        signed(taken, appended),
    );
    let [behind] = own[..] else {
        panic!("{name}: the notes of the source are {own:?}");
    };
    let behind = u64::try_from(behind).expect("a note at or behind its onset");
    within(&format!("{name}: the note of old work"), behind, bound);
    let said = say(name, "status", &data);
    let alert = |line: &&str| line.starts_with("alert kind=pending");
    let alert = said.out.lines().find(alert).expect("the old-work alert");
    let read = (field(alert, "onset_ms="), field(alert, "recorded="));
    assert_eq!(read, (onset.to_string().as_str(), "yes"), "{name}: {alert}");
    let mut live = begin(&root, &case.root().join("steps-3.log"));
    let rested = live.rest();
    sleep_until(rested + 1_000);
    let (live, resumed) = road(
        name,
        "resume",
        &root,
        &data,
        live,
        &case.root().join("steps-4.log"),
    );
    let mut live = live;
    let ended = live.until(limit, "the ends behind the resume", |steps| {
        let ended = ends(steps);
        (ended.len() >= 3).then_some(ended)
    });
    let wait = ended[2].saturating_sub(resumed.at);
    let most = idle_ms() + MARGIN_MS;
    let waits = waits_between(&live.steps(), resumed.at, ended[2]);
    println!("resume: case={name} wait_ms={wait} waits_inside={waits} bound_ms={most}");
    println!("steps: case={name} start=4 {}", kinds(&live.steps()));
    assert!(
        waits <= 1,
        "{name}: the loop waited {waits} times behind the resume"
    );
    within(
        &format!("{name}: the held arrivals behind the resume"),
        wait,
        most,
    );
    live.rest();
    stopped(name, "end", &root, live);
    assert!(
        whole(name, &data, &producer.ids),
        "{name}: an arrival is no handled event"
    );
    say(name, "status", &data);
    case.finish();
}

fn claims_behind(steps: &[Step], at: u64) -> usize {
    let claim = |step: &&Step| step.name == "claimed" && step.at > at;
    steps.iter().filter(claim).count()
}

fn source_line(said: &Said) -> &str {
    let source = said.out.lines().find(|line| line.starts_with("source="));
    source.unwrap_or("-")
}

#[test]
fn a_pause_in_a_drain_stops_new_claims_and_a_resume_restarts_them_within_one_idle_period() {
    let name = "pause-drain";
    let case = Case::new("figures-pause-drain");
    let (root, data) = made(&case);
    let mut live = begin(&root, &case.root().join("steps-1.log"));
    let mut producer = Producer::over(&data);
    let count = knob(DRAIN);
    live.rest();
    let first = now_ms();
    for nth in 0..count {
        producer.append(&format!("held-{nth:04}"));
    }
    producer.close();
    let limit = Duration::from_millis(idle_ms() * 3);
    live.until(limit, "the drain's first claim", |steps| {
        let claim = |step: &&Step| step.at >= first && step.name == "claimed";
        steps.iter().find(claim).map(|step| step.at)
    });
    std::thread::sleep(Duration::from_millis(700));
    let steps_2 = case.root().join("steps-2.log");
    let (live, paused) = road(name, "pause", &root, &data, live, &steps_2);
    let mut live = live;
    let stored = Duration::from_secs(120);
    live.until(stored, "a wait under the pause", |steps| {
        let wait = |step: &&Step| is_wait(step) && step.at >= paused.at;
        steps.iter().find(wait).map(|step| step.at)
    });
    let steps = live.steps();
    let claims = claims_behind(&steps, paused.at);
    let ended = ends(&read_steps(&case.root().join("steps-1.log"))).len();
    let later = ends(&steps).len();
    println!(
        "pause: case={name} place=drain claims_behind_the_word={claims} ends_behind_the_word={later} \
         ended={ended} of={count}"
    );
    assert!(
        claims == 0 && later == 0,
        "{name}: the drain went on under the pause"
    );
    sleep_until(paused.at + 10_000);
    let beside = say(name, "status", &data);
    assert_eq!(beside.code, 3, "{name}: tod status beside the live service");
    assert_eq!(
        claims_behind(&live.steps(), paused.at),
        0,
        "{name}: a claim"
    );
    sleep_until(beside.at + 12_500);
    let sent = now_ms();
    stopped(name, "for-the-resume", &root, live);
    let said = say(name, "status", &data);
    let source = source_line(&said);
    let read = (field(source, "state="), field(source, "pending="));
    let left = [(count - ended).to_string(), (count - ended - 1).to_string()];
    println!(
        "paused-root: case={name} state={} pending={} not_ended={}",
        read.0, read.1, left[0]
    );
    assert!(
        read.0 == "paused" && left.iter().any(|left| left == read.1),
        "{name}: {source}"
    );
    let resumed = say(name, "resume", &data);
    assert_eq!(resumed.code, 0, "{name}: the resume");
    let mut live = begin(&root, &case.root().join("steps-3.log"));
    println!(
        "road: case={name} word=resume start_ms={} out_of_service_ms={}",
        live.lined.saturating_sub(live.spawned),
        live.lined.saturating_sub(sent)
    );
    let claimed = live.until(limit, "the first claim behind the resume", |steps| {
        let claim = |step: &&Step| step.name == "claimed" && step.at > resumed.at;
        steps.iter().find(claim).map(|step| step.at)
    });
    let wait = claimed.saturating_sub(resumed.at);
    let waits = waits_between(&live.steps(), resumed.at, claimed);
    let most = idle_ms() + MARGIN_MS;
    println!("resume: case={name} wait_ms={wait} waits_inside={waits} bound_ms={most}");
    assert!(
        waits <= 1,
        "{name}: the loop waited {waits} times behind the resume"
    );
    within(
        &format!("{name}: the first claim behind the resume"),
        wait,
        most,
    );
    let limit = Duration::from_secs(300);
    live.until(limit, "the drain's last end", |steps| {
        let (done, late) = (ended + ends(steps).len(), now_ms() > resumed.at + 60_000);
        (done >= count || (late && done + 1 == count)).then_some(())
    });
    println!("steps: case={name} start=3 {}", kinds(&live.steps()));
    finish(case, name, &root, &data, live, &producer.ids);
}

#[test]
fn a_stopped_service_reads_stale_one_staleness_bound_behind_its_last_check() {
    let name = "stale";
    let case = Case::new("figures-stale");
    let (root, data) = made(&case);
    let mut live = begin(&root, &case.root().join("steps-1.log"));
    let mut producer = Producer::over(&data);
    for nth in 0..2 {
        producer.append(&format!("up-{nth:03}"));
    }
    producer.close();
    let limit = Duration::from_millis(idle_ms() * 3);
    live.until(limit, "the first ends", |steps| {
        (ends(steps).len() >= 2).then_some(())
    });
    let rested = live.rest();
    sleep_until(rested + 1_000);
    stopped(name, "idle-wait", &root, live);
    let stopped_at = now_ms();
    let mut first = None;
    let mut earlier = (String::new(), 0);
    for nth in 0..9 {
        sleep_until(rested + STALE_AFTER_MS - 2_000 + nth * 500);
        let said = say(name, "status", &data);
        let source = source_line(&said);
        let state = field(source, "state=").to_owned();
        let age: u64 = field(source, "last_good_check_age_ms=")
            .parse()
            .expect("an age");
        let alert = said
            .out
            .lines()
            .find(|line| line.starts_with("alert kind=stale"));
        let recorded = alert.map_or("-", |line| field(line, "recorded="));
        println!(
            "stale: nth={nth} behind_stop_ms={} state={state} last_good_check_age_ms={age} alert_recorded={recorded}",
            said.at.saturating_sub(stopped_at),
        );
        if state == "stale" && first.is_none() {
            assert!(
                age > STALE_AFTER_MS && earlier.1 <= STALE_AFTER_MS && earlier.0 == "quiet",
                "{name}: stale at an age of {age} ms behind {earlier:?}"
            );
            first = Some(said.at.saturating_sub(stopped_at));
        }
        earlier = (state, age);
    }
    let first = first.expect("a word that reads stale");
    println!(
        "stale: case={name} first_stale_behind_stop_ms={first} last_check_ahead_of_stop_ms=1000"
    );
    within(
        &format!("{name}: the first stale word"),
        first,
        STALE_AFTER_MS,
    );
    let mut live = begin(&root, &case.root().join("steps-2.log"));
    live.rest();
    stopped(name, "end", &root, live);
    assert!(
        whole(name, &data, &producer.ids),
        "{name}: an arrival is no handled event"
    );
    let said = say(name, "status", &data);
    assert_eq!(
        field(source_line(&said), "state="),
        "quiet",
        "{name}: the state behind a start"
    );
    case.finish();
}
