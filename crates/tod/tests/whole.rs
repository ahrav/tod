#![cfg(target_os = "linux")]

#[path = "whole/fixture.rs"]
mod fixture;
#[path = "whole/host.rs"]
mod host;
#[path = "whole/peer.rs"]
mod peer;
#[path = "whole/sites.rs"]
mod sites;

use std::fs::{self, File};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tod_core::records::{DestinationId, EffectKind, SourceId};
use tod_core::verbs::EffectRequest;

pub const ROLE: &str = "TOD_WHOLE_ROLE";
pub const ROOT: &str = "TOD_WHOLE_ROOT";
pub const KILL_AT: &str = "TOD_WHOLE_KILL_AT";
pub const LIMIT_MS: &str = "TOD_WHOLE_LIMIT_MS";
pub const GOALS: &str = "TOD_WHOLE_GOALS";
pub const PLAN: &str = "TOD_WHOLE_PLAN";
pub const CLAIM_WOKEN: &str = "TOD_WHOLE_CLAIM_WOKEN";
pub const FEED: &str = "TOD_WHOLE_FEED";
pub const STALE_MS: &str = "TOD_WHOLE_STALE_MS";
pub const NAP_MS: &str = "TOD_WHOLE_NAP_MS";
const TIMED: &str = "TOD_WHOLE_TIMED";
const RACES: &str = "TOD_WHOLE_RACES";
const CUTS: &str = "TOD_WHOLE_CUTS";
const LIMITS: &str = "TOD_WHOLE_LIMITS";
pub const STORES: &str = "stores";
pub const SPOOL: &str = "spool";
pub const DESTINATION_FILE: &str = "destination.jsonl";
pub const SITE_LOG: &str = "sites.log";
pub const PEER_LOG: &str = "peer.log";
const WAIT: &str = "wait";

static HELD: OnceLock<Vec<u32>> = OnceLock::new();

pub fn number(name: &str) -> Option<usize> {
    std::env::var(name).ok().and_then(|text| text.parse().ok())
}

pub fn goals() -> usize {
    number(GOALS).unwrap_or(1)
}

/// The count of goals that the `feed` role appends while the hosts run, at most `goals()`.
pub fn fed() -> usize {
    number(FEED).unwrap_or(0).min(goals())
}

pub fn waits() -> bool {
    std::env::var(PLAN).is_ok_and(|plan| plan == WAIT)
}

pub fn source() -> SourceId {
    SourceId::new("whole-source").expect("a source name")
}

pub fn destination() -> DestinationId {
    DestinationId::new("whole-file").expect("a destination text")
}

pub fn effect() -> EffectRequest {
    let kind = EffectKind::new("report").expect("a label");
    EffectRequest::new(kind, destination(), b"the task's report".to_vec())
}

#[derive(Debug, Clone, Copy)]
struct Shape {
    goals: usize,
    waits: bool,
    /// The cursor's `stale_after_ms`, and the time the peer sleeps behind its wake context.
    held: Option<(u64, u64)>,
}

impl Shape {
    fn of_env() -> Self {
        Self {
            goals: goals(),
            waits: waits(),
            held: None,
        }
    }

    fn settled(self) -> Vec<String> {
        let n = self.goals;
        let (events, waits) = if self.waits { (2 * n, n) } else { (n, 0) };
        vec![
            format!("tasks total={n} done={n} cancelled=0"),
            format!("events total={events} handled={events} bound={events}"),
            format!("operations total={n} confirmed={n} receipts={n}"),
            format!("waits total={waits} open=0"),
            "cursor failure=false".to_owned(),
            "spool drained=true unread=Ok(0)".to_owned(),
            format!("destination lines={n} unowned=0 whole=true"),
            "blobs event=true operation=true".to_owned(),
            "oracle state=[] end=[]".to_owned(),
        ]
    }
}

/// The role starts under a shell that closes each descriptor the driver holds open across exec, so the role's
/// own table lists only what the role opened.
fn role(root: &Path, role: &str, shape: Shape) -> Command {
    role_within(root, role, shape, None)
}

/// With a limit of `(bytes, false)`, the role starts under `prlimit --fsize=<bytes>`, so the write that would
/// take one of its files past `bytes` is cut there and the role then ends by `SIGXFSZ`. With `(bytes, true)`
/// the limit is the soft one alone and the role ignores `SIGXFSZ`, so that write fails and the role runs on.
fn role_within(root: &Path, role: &str, shape: Shape, limit: Option<(u64, bool)>) -> Command {
    let exe = std::env::current_exe().expect("the test binary's path");
    let held =
        HELD.get_or_init(|| tod::descriptors::inherited().expect("the descriptor table reads"));
    let shell = if held.iter().all(|fd| *fd <= 9) {
        "/bin/sh"
    } else {
        "/bin/bash"
    };
    let closes: String = held.iter().map(|fd| format!(" {fd}<&-")).collect();
    let mut command = match limit {
        None => Command::new(shell),
        Some((bytes, soft)) => {
            let size = if soft {
                format!("--fsize={bytes}:unlimited")
            } else {
                format!("--fsize={bytes}")
            };
            let mut limited = Command::new("prlimit");
            limited.arg(size).arg("--core=0").arg(shell);
            limited
        }
    };
    let ignores = match limit {
        Some((_, true)) => "trap '' XFSZ; ",
        _ => "",
    };
    command
        .arg("-c")
        .arg(format!("{ignores}exec \"$0\"{closes}"))
        .arg(exe)
        .env(ROLE, role)
        .env(ROOT, root)
        .env(GOALS, shape.goals.to_string())
        .env(PLAN, if shape.waits { WAIT } else { "effect" })
        .env_remove(KILL_AT)
        .stdin(Stdio::null());
    if let Some((stale, nap)) = shape.held {
        command.env(STALE_MS, stale.to_string());
        command.env(NAP_MS, nap.to_string());
    }
    command
}

fn scratch(run: &Path, name: &str, shape: Shape) -> PathBuf {
    let root = run.join(name);
    fs::create_dir_all(&root).expect("the root's directory is made");
    let made = role(&root, "create", shape)
        .status()
        .expect("the create role runs");
    assert!(made.success(), "the create role made {root:?}");
    root
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Cut {
    None,
    Site(u64),
    After(Duration),
    /// The host stands still at the site while a second host settles the root, and then runs on.
    Stall(u64),
    /// The host stands still at the site while `tod cancel` names the root's first task, and then runs on.
    Cancel(u64),
    /// The host stands still at the site while `tod pause` runs, and runs on; `tod resume` follows.
    Pause(u64),
    /// The host runs under a file size limit of this many bytes.
    Limit(u64),
    /// The host's writes past this many bytes fail until the driver lifts the limit after the delay.
    Starved(u64, Duration),
}

#[derive(Debug)]
struct HostEnd {
    code: Option<i32>,
    signal: Option<i32>,
    took: Duration,
}

fn report(root: &Path, shape: Shape) -> Vec<String> {
    let output = role(root, "report", shape)
        .stderr(Stdio::inherit())
        .output()
        .expect("the report role runs");
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    if !output.status.success() {
        lines.push(format!("report status={:?}", output.status.code()));
    }
    lines
}

/// Runs the operator's binary on the root's stores and returns its exit status and its two outputs.
fn operator(root: &Path, word: &str, task: Option<&str>) -> String {
    let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
    command.arg(word).arg(root.join(STORES));
    if let Some(task) = task {
        command.arg(task);
    }
    let output = command.output().expect("the operator's binary runs");
    format!(
        "tod {word}: status {:?} out {:?} err {:?}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout).trim(),
        String::from_utf8_lossy(&output.stderr).trim()
    )
}

fn first_task(root: &Path, shape: Shape) -> Option<String> {
    let lines = report(root, shape);
    let ids = lines
        .iter()
        .find_map(|line| line.strip_prefix("~ tasks="))?;
    ids.split(',')
        .next()
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
}

/// A host that reaches the site of a `Stall`, `Cancel` or `Pause` cut leaves what ran beside it in `beside`:
/// the second host's end, or the operator's line.
fn run_host(
    root: &Path,
    shape: Shape,
    cut: &Cut,
    tag: &str,
    beside: &mut (Option<HostEnd>, Vec<String>),
) -> HostEnd {
    run_host_with(root, shape, cut, tag, beside, None)
}

/// `limit_ms` sets the time the host gives itself to settle the root.
fn run_host_with(
    root: &Path,
    shape: Shape,
    cut: &Cut,
    tag: &str,
    beside: &mut (Option<HostEnd>, Vec<String>),
    limit_ms: Option<u64>,
) -> HostEnd {
    let err = File::create(root.join(format!("host-{tag}.err"))).expect("the host's log");
    let limit = match cut {
        Cut::Limit(bytes) => Some((*bytes, false)),
        Cut::Starved(bytes, _) => Some((*bytes, true)),
        _ => None,
    };
    let mut command = role_within(root, "host", shape, limit);
    command.stdout(Stdio::piped()).stderr(err);
    if let Some(limit_ms) = limit_ms {
        command.env(LIMIT_MS, limit_ms.to_string());
    }
    let site = match cut {
        Cut::Site(site) | Cut::Stall(site) | Cut::Cancel(site) | Cut::Pause(site) => Some(*site),
        Cut::None | Cut::After(_) | Cut::Limit(_) | Cut::Starved(..) => None,
    };
    if let Some(site) = site {
        command.env(KILL_AT, site.to_string());
    }
    if matches!(cut, Cut::Stall(_) | Cut::Cancel(_) | Cut::Pause(_)) {
        command.stdin(Stdio::piped());
    }
    let started = Instant::now();
    let mut child = command.spawn().expect("the host starts");
    let out = child.stdout.take().expect("the host's output is piped");
    let at_site = || {
        let mut reader = BufReader::new(out);
        let mut line = String::new();
        while reader.read_line(&mut line).is_ok_and(|read| read > 0) {
            if line.starts_with("AT ") {
                return true;
            }
            line.clear();
        }
        false
    };
    let resume = |child: &mut std::process::Child| {
        let mut input = child.stdin.take().expect("the host's input is piped");
        let _ = input.write_all(b"\n");
    };
    match cut {
        Cut::None | Cut::Limit(_) => {}
        Cut::Starved(_, delay) => {
            std::thread::sleep(*delay);
            let lifted = Command::new("prlimit")
                .arg(format!("--pid={}", child.id()))
                .arg("--fsize=unlimited:unlimited")
                .status();
            assert!(
                lifted.is_ok_and(|status| status.success()),
                "the limit is lifted"
            );
        }
        Cut::Site(_) => {
            if at_site() {
                child.kill().expect("the kill is sent");
            }
        }
        Cut::After(delay) => {
            std::thread::sleep(*delay);
            let _ = child.kill();
        }
        Cut::Stall(_) => {
            if at_site() {
                let mut none = (None, Vec::new());
                beside.0 = Some(run_host(root, shape, &Cut::None, "second", &mut none));
                resume(&mut child);
            }
        }
        Cut::Cancel(_) => {
            if at_site() {
                if let Some(task) = first_task(root, shape) {
                    beside.1.push(operator(root, "cancel", Some(&task)));
                }
                resume(&mut child);
            }
        }
        Cut::Pause(_) => {
            if at_site() {
                beside.1.push(operator(root, "pause", None));
                resume(&mut child);
                std::thread::sleep(Duration::from_millis(300));
                beside.1.push(operator(root, "resume", None));
            }
        }
    }
    let status = child.wait().expect("the host is collected");
    HostEnd {
        code: status.code(),
        signal: status.signal(),
        took: started.elapsed(),
    }
}

fn lines_of(path: &Path) -> Vec<String> {
    fs::read_to_string(path)
        .map(|text| text.lines().map(str::to_owned).collect())
        .unwrap_or_default()
}

/// The count of peers named in the peer log that still stand under `/proc` when `within` has passed.
fn standing_peers(root: &Path, within: Duration) -> usize {
    let started = Instant::now();
    loop {
        let mut pids: Vec<String> = lines_of(&root.join(PEER_LOG))
            .iter()
            .filter_map(|line| line.split(' ').next().map(str::to_owned))
            .filter(|pid| pid.parse::<u32>().is_ok())
            .collect();
        pids.sort_unstable();
        pids.dedup();
        let standing = pids
            .iter()
            .filter(|pid| Path::new("/proc").join(pid).exists())
            .count();
        if standing == 0 || started.elapsed() >= within {
            for pid in pids
                .iter()
                .filter(|pid| Path::new("/proc").join(pid).exists())
            {
                let status = fs::read_to_string(Path::new("/proc").join(pid).join("stat"));
                let noted: Vec<String> = lines_of(&root.join(PEER_LOG))
                    .into_iter()
                    .filter(|line| line.starts_with(&format!("{pid} ")))
                    .collect();
                println!("standing peer under {root:?}: stat {status:?}, noted {noted:?}");
            }
            return standing;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn differences(report: &[String], settled: &[String]) -> Vec<String> {
    let compared: Vec<&String> = report
        .iter()
        .filter(|line| !line.starts_with('~'))
        .collect();
    if compared.iter().copied().eq(settled.iter()) {
        return Vec::new();
    }
    let mut differing: Vec<String> = compared
        .iter()
        .filter(|line| !settled.contains(line))
        .map(|line| (*line).clone())
        .collect();
    if differing.is_empty() {
        differing.push(format!("{} lines of {}", compared.len(), settled.len()));
    }
    differing
}

fn new_run() -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("a time after the epoch")
        .as_nanos();
    let name = format!("whole-{}-{nanos}", std::process::id());
    let run = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    fs::create_dir_all(&run).expect("the run's directory is made");
    run
}

/// Returns the clean run's site names in order and the time its host took.
fn clean(run: &Path, shape: Shape) -> (Vec<String>, Duration) {
    let root = scratch(run, "clean", shape);
    let end = run_host(&root, shape, &Cut::None, "clean", &mut (None, Vec::new()));
    let report = report(&root, shape);
    let sites = lines_of(&root.join(SITE_LOG));
    println!(
        "clean run of {shape:?}: host {end:?}, {} sites",
        sites.len()
    );
    for line in &report {
        println!("  {line}");
    }
    assert_eq!(end.code, Some(0), "the clean host settles, root {root:?}");
    let differing = differences(&report, &shape.settled());
    assert!(differing.is_empty(), "the clean run differs: {differing:?}");
    assert_eq!(standing_peers(&root, Duration::from_secs(5)), 0);
    (sites, end.took)
}

fn clean_run_settles() {
    let run = new_run();
    let (sites, _) = clean(&run, Shape::of_env());
    for site in &sites {
        println!("  site {site}");
    }
    assert!(!sites.is_empty(), "the clean run passes a site");
}

/// The cursor's `stale_after_ms` is 2,000 and the one run lasts 8,000 ms. The operator's status is read
/// 4,000 ms into the run, while the host is alive and the spool holds nothing unread.
fn a_held_run_keeps_its_source_fresh() {
    let run = new_run();
    let shape = Shape {
        held: Some((2_000, 8_000)),
        ..Shape::of_env()
    };
    let root = scratch(&run, "held", shape);
    let (status, end) = std::thread::scope(|scope| {
        let host =
            scope.spawn(|| run_host(&root, shape, &Cut::None, "held", &mut (None, Vec::new())));
        std::thread::sleep(Duration::from_millis(4_000));
        let status = operator(&root, "status", None);
        (status, host.join().expect("the host's thread"))
    });
    println!("{status}");
    println!("host {end:?}");
    for line in report(&root, shape) {
        println!("  {line}");
    }
    assert_eq!(end.code, Some(0), "the host settles, root {root:?}");
    assert!(
        !status.contains("alert kind=stale"),
        "the status read during the run names no stale source"
    );
}

/// The run parks behind one wait whose completion the producer appends as soon as the wait is stored. The
/// limit of 5,000 ms stands far above the time the two runs take and far below the lease term.
fn a_parked_task_runs_again_soon_after_its_wait_settles() {
    let run = new_run();
    let shape = Shape {
        waits: true,
        ..Shape::of_env()
    };
    let (_, took) = clean(&run, shape);
    assert!(
        took < Duration::from_millis(5_000),
        "the host settled the root in {} ms",
        took.as_millis()
    );
}

/// The peer sleeps 20,000 ms behind its wake context, and the host is killed at the site behind that reply.
/// The case counts the peers that stand 5,000 ms after the kill. A sleeping peer ends at its next write.
fn a_killed_host_leaves_no_peer_running() {
    let run = new_run();
    let shape = Shape::of_env();
    let (sites, _) = clean(&run, shape);
    let answered = sites
        .iter()
        .position(|site| site.ends_with("runner.answer:after"))
        .expect("the clean run answers its peer");
    let busy = Shape {
        held: Some((3_600_000, 20_000)),
        ..shape
    };
    let root = scratch(&run, "busy", busy);
    let cut = Cut::Site(answered as u64 + 1);
    let killed = run_host(&root, busy, &cut, "killed", &mut (None, Vec::new()));
    let standing = standing_peers(&root, Duration::from_millis(5_000));
    println!("host {killed:?}, peers standing 5,000 ms after the kill: {standing}");
    for line in lines_of(&root.join(PEER_LOG)) {
        println!("  peer {line}");
    }
    assert_eq!(killed.signal, Some(9), "the host was killed at its site");
    assert_eq!(standing, 0, "no peer of the killed host runs on");
}

/// The host's writes past 100,000 bytes of a file fail for its first 2,000 ms and succeed from then on. The
/// host has 45,000 ms to settle the root, which holds one goal. A second host then runs the root to its end.
fn a_host_settles_its_root_after_a_failed_write() {
    let run = new_run();
    let shape = Shape::of_env();
    let root = scratch(&run, "starved", shape);
    let cut = Cut::Starved(100_000, Duration::from_millis(2_000));
    let none = &mut (None, Vec::new());
    let first = run_host_with(&root, shape, &cut, "starved", none, Some(45_000));
    println!("first host {first:?}");
    for line in lines_of(&root.join("host-starved.err")) {
        if !line.contains("Quiet") {
            println!("  {line}");
        }
    }
    let second = run_host(&root, shape, &Cut::None, "second", &mut (None, Vec::new()));
    let differing = differences(&report(&root, shape), &shape.settled());
    println!("second host {second:?}, differing {differing:?}");
    assert_eq!(second.code, Some(0), "a second host settles the root");
    assert!(
        differing.is_empty(),
        "the root ends in the clean run's state"
    );
    assert_eq!(
        first.code,
        Some(0),
        "the first host settles the root once its writes succeed again"
    );
}

struct Outcome {
    label: String,
    first: HostEnd,
    orphans: usize,
    second: Option<HostEnd>,
    beside: Vec<String>,
    differing: Vec<String>,
}

/// A `Cancel` cut whose operator call ran ends with the task cancelled and the oracle's lines clean. Every
/// other cut ends in the clean run's lines.
fn cut_run(run: &Path, shape: Shape, name: &str, label: String, cut: &Cut) -> Outcome {
    let root = scratch(run, name, shape);
    let mut beside = (None, Vec::new());
    let first = run_host(&root, shape, cut, "first", &mut beside);
    let orphans = standing_peers(&root, Duration::from_secs(5));
    let killed = matches!(cut, Cut::Site(_) | Cut::After(_) | Cut::Limit(_));
    let second = match beside.0 {
        Some(second) => Some(second),
        None if killed => Some(run_host(
            &root,
            shape,
            &Cut::None,
            "restart",
            &mut (None, Vec::new()),
        )),
        None => None,
    };
    let report = report(&root, shape);
    let cancelled = report
        .iter()
        .any(|line| line.starts_with("tasks ") && !line.ends_with("cancelled=0"));
    let mut differing = if cancelled {
        let clean = |line: &&String| line.starts_with("oracle ") && !line.ends_with("end=[]");
        report.iter().filter(clean).cloned().collect()
    } else {
        differences(&report, &shape.settled())
    };
    if second.as_ref().is_some_and(|end| end.code != Some(0)) {
        differing.insert(0, "the second host's status".to_owned());
    }
    if !killed && first.code != Some(0) {
        differing.insert(0, "the first host's status".to_owned());
    }
    Outcome {
        label,
        first,
        orphans,
        second,
        beside: beside.1,
        differing,
    }
}

fn sweep(shape: Shape, kinds: &str) {
    let run = new_run();
    let (sites, took) = clean(&run, shape);
    let timed = number(TIMED).unwrap_or(48) as u32;
    let mut cuts: Vec<(String, String, Cut)> = Vec::new();
    let mut by_site = |kind: &str, make: fn(u64) -> Cut| {
        for (at, site) in sites.iter().enumerate() {
            let ordinal = at as u64 + 1;
            let name = format!("{kind}-{ordinal:03}");
            cuts.push((name, format!("{kind} {site}"), make(ordinal)));
        }
    };
    for kind in kinds.split(',') {
        match kind {
            "kill" => by_site("kill", Cut::Site),
            "stall" => by_site("stall", Cut::Stall),
            "cancel" => by_site("cancel", Cut::Cancel),
            "pause" => by_site("pause", Cut::Pause),
            "timed" | "limit" => {}
            other => panic!("no cut is named {other}"),
        }
    }
    if kinds.split(',').any(|kind| kind == "limit") {
        let (first, step, count) = (4_096, 3_001, number(LIMITS).unwrap_or(100) as u64);
        for nth in 0..count {
            let bytes = first + nth * step;
            let label = format!("limit {bytes} bytes");
            cuts.push((format!("limit-{nth:03}"), label, Cut::Limit(bytes)));
        }
    }
    if kinds.split(',').any(|kind| kind == "timed") {
        for nth in 0..timed {
            let delay = took * 4 * nth / timed.max(1);
            let label = format!("timed {} us", delay.as_micros());
            cuts.push((format!("timed-{nth:03}"), label, Cut::After(delay)));
        }
    }
    println!("sweep of {shape:?}: {} cuts under {run:?}", cuts.len());
    let next = AtomicUsize::new(0);
    let outcomes = Mutex::new(Vec::new());
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get().min(16));
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let at = next.fetch_add(1, Ordering::SeqCst);
                    let Some((name, label, cut)) = cuts.get(at) else {
                        return;
                    };
                    let outcome = cut_run(&run, shape, name, label.clone(), cut);
                    outcomes
                        .lock()
                        .expect("no worker panicked")
                        .push((at, outcome));
                }
            });
        }
    });
    let mut outcomes = outcomes.into_inner().expect("no worker panicked");
    outcomes.sort_by_key(|(at, _)| *at);
    let mut failed = 0;
    for (_, outcome) in &outcomes {
        let verdict = if outcome.differing.is_empty() && outcome.orphans == 0 {
            "same".to_owned()
        } else {
            failed += 1;
            format!("DIFFERS {:?}", outcome.differing)
        };
        let second = outcome
            .second
            .as_ref()
            .map(|end| (end.code, end.took.as_millis()));
        println!(
            "{:<36} first {:?}/{:?} in {:>5} ms, orphans {}, second {second:?}: {verdict}",
            outcome.label,
            outcome.first.code,
            outcome.first.signal,
            outcome.first.took.as_millis(),
            outcome.orphans,
        );
        for line in &outcome.beside {
            println!("    {line}");
        }
    }
    println!(
        "sweep of {shape:?}: {} cuts, {failed} differ",
        outcomes.len()
    );
    assert_eq!(failed, 0, "every cut ends in its expected state");
}

fn kill_sweep_matches_the_clean_run() {
    let kinds = std::env::var(CUTS).unwrap_or_else(|_| "kill,timed,stall".to_owned());
    sweep(Shape::of_env(), &kinds);
}

fn operator_sweep_ends_in_a_judged_state() {
    let kinds = std::env::var(CUTS).unwrap_or_else(|_| "cancel,pause".to_owned());
    sweep(Shape::of_env(), &kinds);
}

const RACERS: usize = 3;

/// Each root takes `RACERS` hosts started together, and every host runs until the root is settled.
fn hosts_started_together_settle_one_root() {
    let run = new_run();
    let shape = Shape::of_env();
    let roots = number(RACES).unwrap_or(32);
    let next = AtomicUsize::new(0);
    let failed = AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(2, |n| n.get().min(8));
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let at = next.fetch_add(1, Ordering::SeqCst);
                    if at >= roots {
                        return;
                    }
                    let root = scratch(&run, &format!("race-{at:03}"), shape);
                    let ends: Vec<HostEnd> = std::thread::scope(|hosts| {
                        if fed() > 0 {
                            let root = &root;
                            hosts.spawn(move || {
                                let err = File::create(root.join("feed.err")).expect("the feeder's log");
                                let fed = role(root, "feed", shape).stderr(err).status();
                                assert!(fed.is_ok_and(|status| status.success()), "the feeder ends");
                            });
                        }
                        let started: Vec<_> = (0..RACERS)
                            .map(|nth| {
                                let root = &root;
                                hosts.spawn(move || {
                                    let tag = format!("racer-{nth}");
                                    run_host(root, shape, &Cut::None, &tag, &mut (None, Vec::new()))
                                })
                            })
                            .collect();
                        started
                            .into_iter()
                            .map(|host| host.join().expect("a racer's thread"))
                            .collect()
                    });
                    let mut differing = differences(&report(&root, shape), &shape.settled());
                    let codes: Vec<_> = ends.iter().map(|end| end.code).collect();
                    if codes.iter().any(|code| *code != Some(0)) {
                        differing.insert(0, format!("host statuses={codes:?}"));
                    }
                    let orphans = standing_peers(&root, Duration::from_secs(5));
                    let took = ends.iter().map(|end| end.took.as_millis()).max();
                    let same = differing.is_empty() && orphans == 0;
                    failed.fetch_add(usize::from(!same), Ordering::SeqCst);
                    let verdict = if same {
                        "same".to_owned()
                    } else {
                        format!("DIFFERS {differing:?}")
                    };
                    println!(
                        "race {at:03}: statuses {codes:?}, longest {took:?} ms, orphans {orphans}: {verdict}"
                    );
                }
            });
        }
    });
    let failed = failed.into_inner();
    println!("races of {shape:?}: {roots} roots of {RACERS} hosts, {failed} differ, under {run:?}");
    assert_eq!(failed, 0, "every raced root ends in the clean run's state");
}

/// SplitMix64 over `state`.
fn draw(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// Each root takes `RACERS` slots. A slot's first host is killed after a drawn delay of up to 3,000 ms, its
/// second after a drawn delay of up to 8,000 ms, and its third runs until the root is settled. `TOD_SEED`
/// seeds the delays, 0 when unset.
fn hosts_killed_at_drawn_times_settle_one_root() {
    let run = new_run();
    let shape = Shape::of_env();
    let roots = number(RACES).unwrap_or(8);
    let seed = number("TOD_SEED").unwrap_or(0) as u64;
    let next = AtomicUsize::new(0);
    let failed = AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(2, |n| n.get().min(8));
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let at = next.fetch_add(1, Ordering::SeqCst);
                    if at >= roots {
                        return;
                    }
                    let root = scratch(&run, &format!("drawn-{at:03}"), shape);
                    let ends: Vec<Vec<HostEnd>> = std::thread::scope(|hosts| {
                        if fed() > 0 {
                            let root = &root;
                            hosts.spawn(move || {
                                let err = File::create(root.join("feed.err")).expect("the feeder's log");
                                let fed = role(root, "feed", shape).stderr(err).status();
                                assert!(fed.is_ok_and(|status| status.success()), "the feeder ends");
                            });
                        }
                        let slots: Vec<_> = (0..RACERS)
                            .map(|slot| {
                                let root = &root;
                                hosts.spawn(move || {
                                    let mut state = seed ^ ((at as u64) << 32) ^ ((slot as u64) << 16);
                                    let delays = [draw(&mut state) % 3_000, draw(&mut state) % 8_000];
                                    let mut ends = Vec::new();
                                    for (nth, millis) in delays.into_iter().enumerate() {
                                        let cut = Cut::After(Duration::from_millis(millis));
                                        let tag = format!("slot-{slot}-{nth}");
                                        let none = &mut (None, Vec::new());
                                        ends.push(run_host(root, shape, &cut, &tag, none));
                                    }
                                    let tag = format!("slot-{slot}-last");
                                    let none = &mut (None, Vec::new());
                                    ends.push(run_host(root, shape, &Cut::None, &tag, none));
                                    ends
                                })
                            })
                            .collect();
                        slots
                            .into_iter()
                            .map(|slot| slot.join().expect("a slot's thread"))
                            .collect()
                    });
                    let mut differing = differences(&report(&root, shape), &shape.settled());
                    let last: Vec<_> = ends.iter().filter_map(|slot| slot.last()).collect();
                    if last.iter().any(|end| end.code != Some(0)) {
                        differing.insert(0, "a last host's status".to_owned());
                    }
                    let kills = ends.iter().flatten().filter(|end| end.signal.is_some()).count();
                    let orphans = standing_peers(&root, Duration::from_secs(5));
                    let took = last.iter().map(|end| end.took.as_millis()).max();
                    let same = differing.is_empty() && orphans == 0;
                    failed.fetch_add(usize::from(!same), Ordering::SeqCst);
                    let verdict = if same {
                        "same".to_owned()
                    } else {
                        format!("DIFFERS {differing:?}")
                    };
                    println!(
                        "drawn {at:03}: {kills} kills, last hosts up to {took:?} ms, orphans {orphans}: {verdict}"
                    );
                }
            });
        }
    });
    let failed = failed.into_inner();
    println!(
        "drawn kills of {shape:?}, seed {seed}: {roots} roots, {failed} differ, under {run:?}"
    );
    assert_eq!(failed, 0, "every root ends in the clean run's state");
}

type Case = (&'static str, bool, fn());

const CASES: [Case; 9] = [
    ("clean_run_settles", false, clean_run_settles),
    (
        "a_host_settles_its_root_after_a_failed_write",
        true,
        a_host_settles_its_root_after_a_failed_write,
    ),
    (
        "a_killed_host_leaves_no_peer_running",
        true,
        a_killed_host_leaves_no_peer_running,
    ),
    (
        "a_parked_task_runs_again_soon_after_its_wait_settles",
        true,
        a_parked_task_runs_again_soon_after_its_wait_settles,
    ),
    (
        "a_held_run_keeps_its_source_fresh",
        true,
        a_held_run_keeps_its_source_fresh,
    ),
    (
        "hosts_killed_at_drawn_times_settle_one_root",
        true,
        hosts_killed_at_drawn_times_settle_one_root,
    ),
    (
        "hosts_started_together_settle_one_root",
        true,
        hosts_started_together_settle_one_root,
    ),
    (
        "kill_sweep_matches_the_clean_run",
        true,
        kill_sweep_matches_the_clean_run,
    ),
    (
        "operator_sweep_ends_in_a_judged_state",
        true,
        operator_sweep_ends_in_a_judged_state,
    ),
];

fn main() {
    if let Some(role) = std::env::var_os(ROLE) {
        let root = PathBuf::from(std::env::var_os(ROOT).expect("the role's root"));
        match role.to_str() {
            Some("peer") => peer::play(&root),
            Some("host") => std::process::exit(host::run(&root)),
            Some("create") => fixture::create(&root),
            Some("feed") => fixture::feed(&root),
            Some("report") => fixture::report(&root)
                .iter()
                .for_each(|line| println!("{line}")),
            _ => panic!("no role is named {role:?}"),
        }
        return;
    }
    HELD.get_or_init(|| tod::descriptors::inherited().expect("the descriptor table reads"));
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |flag: &str| args.iter().any(|arg| arg == flag);
    let (list, ignored, both) = (has("--list"), has("--ignored"), has("--include-ignored"));
    let mut named = Vec::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--format" | "--skip" | "--test-threads" | "--color" => drop(args.next()),
            flag if flag.starts_with("--") => {}
            name => named.push(name),
        }
    }
    let mut failed = false;
    for (name, slow, case) in CASES {
        let chosen = named.is_empty() || named.iter().any(|text| name.contains(*text));
        if !chosen || (!both && slow != ignored) {
            continue;
        }
        if list {
            println!("{name}: test");
        } else if std::panic::catch_unwind(case).is_err() {
            eprintln!("test {name} ... FAILED");
            failed = true;
        } else {
            println!("test {name} ... ok");
        }
    }
    if failed {
        std::process::exit(101);
    }
}
