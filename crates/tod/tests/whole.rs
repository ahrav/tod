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
use std::sync::{Mutex, OnceLock};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tod_core::records::{DestinationId, EffectKind, SourceId};
use tod_core::verbs::EffectRequest;

pub const ROLE: &str = "TOD_WHOLE_ROLE";
pub const ROOT: &str = "TOD_WHOLE_ROOT";
pub const KILL_AT: &str = "TOD_WHOLE_KILL_AT";
pub const LIMIT_MS: &str = "TOD_WHOLE_LIMIT_MS";
const TIMED: &str = "TOD_WHOLE_TIMED";
const RACES: &str = "TOD_WHOLE_RACES";
pub const STORES: &str = "stores";
pub const SPOOL: &str = "spool";
pub const DESTINATION_FILE: &str = "destination.jsonl";
pub const SITE_LOG: &str = "sites.log";
pub const PEER_LOG: &str = "peer.log";
pub const DELIVERY: &str = "goal-1";

const SETTLED: [&str; 9] = [
    "tasks total=1 done=1",
    "events total=1 handled=1 bound=1",
    "operations total=1 confirmed=1 receipts=[\"line-1\"]",
    "waits total=0 open=0",
    "cursor ordinal=1 failure=false",
    "spool acked=1 last=1 unread=Ok(0)",
    "destination lines=1 unowned=0 whole=true",
    "blobs event=true operation=true",
    "oracle state=[] end=[]",
];

/// The descriptors the driver holds open across exec, read once on the main thread before the driver starts
/// a thread or a child.
static HELD: OnceLock<Vec<u32>> = OnceLock::new();

pub fn source() -> SourceId {
    SourceId::new("whole-source").expect("a source name")
}

pub fn destination() -> DestinationId {
    DestinationId::new("whole-file").expect("a destination text")
}

pub fn effect() -> EffectRequest {
    let kind = EffectKind::new("report").expect("a label");
    EffectRequest::new(kind, destination(), b"report for goal-1".to_vec())
}

/// The role starts under a shell that closes each descriptor the driver holds open across exec, so the role's
/// own table lists only what the role opened.
fn role(root: &Path, role: &str) -> Command {
    let exe = std::env::current_exe().expect("the test binary's path");
    let held = HELD.get_or_init(|| {
        tod::descriptors::inherited().expect("the descriptor table reads")
    });
    let shell = if held.iter().all(|fd| *fd <= 9) {
        "/bin/sh"
    } else {
        "/bin/bash"
    };
    let closes: String = held.iter().map(|fd| format!(" {fd}<&-")).collect();
    let mut command = Command::new(shell);
    command
        .arg("-c")
        .arg(format!("exec \"$0\"{closes}"))
        .arg(exe)
        .env(ROLE, role)
        .env(ROOT, root)
        .env_remove(KILL_AT)
        .stdin(Stdio::null());
    command
}

fn scratch(run: &Path, name: &str) -> PathBuf {
    let root = run.join(name);
    fs::create_dir_all(&root).expect("the root's directory is made");
    let made = role(&root, "create").status().expect("the create role runs");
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
}

#[derive(Debug)]
struct HostEnd {
    code: Option<i32>,
    signal: Option<i32>,
    took: Duration,
}

/// A `Cut::Stall` host that reaches its site leaves the second host's end in `second`.
fn run_host(root: &Path, cut: &Cut, tag: &str, second: &mut Option<HostEnd>) -> HostEnd {
    let err = File::create(root.join(format!("host-{tag}.err"))).expect("the host's log");
    let mut command = role(root, "host");
    command.stdout(Stdio::piped()).stderr(err);
    if let Cut::Site(site) | Cut::Stall(site) = cut {
        command.env(KILL_AT, site.to_string());
    }
    if matches!(cut, Cut::Stall(_)) {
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
    match cut {
        Cut::None => {}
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
                *second = Some(run_host(root, &Cut::None, "second", &mut None));
                let mut input = child.stdin.take().expect("the host's input is piped");
                let _ = input.write_all(b"\n");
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

fn report(root: &Path) -> Vec<String> {
    let output = role(root, "report")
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
            .collect();
        pids.sort_unstable();
        pids.dedup();
        let standing = pids
            .iter()
            .filter(|pid| Path::new("/proc").join(pid).exists())
            .count();
        if standing == 0 || started.elapsed() >= within {
            return standing;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn differences(report: &[String]) -> Vec<String> {
    let compared: Vec<&str> = report
        .iter()
        .map(String::as_str)
        .filter(|line| !line.starts_with('~'))
        .collect();
    if compared == SETTLED {
        return Vec::new();
    }
    let mut differing: Vec<String> = compared
        .iter()
        .filter(|line| !SETTLED.contains(line))
        .map(|line| (*line).to_owned())
        .collect();
    if differing.is_empty() {
        differing.push(format!("{} lines of {}", compared.len(), SETTLED.len()));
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
fn clean(run: &Path) -> (Vec<String>, Duration) {
    let root = scratch(run, "clean");
    let end = run_host(&root, &Cut::None, "clean", &mut None);
    let report = report(&root);
    let sites = lines_of(&root.join(SITE_LOG));
    println!("clean run: host {end:?}, {} sites", sites.len());
    for line in &report {
        println!("  {line}");
    }
    assert_eq!(end.code, Some(0), "the clean host settles, root {root:?}");
    let differing = differences(&report);
    assert!(differing.is_empty(), "the clean run differs: {differing:?}");
    assert_eq!(standing_peers(&root, Duration::from_secs(5)), 0);
    (sites, end.took)
}

fn clean_run_settles() {
    let run = new_run();
    let (sites, _) = clean(&run);
    for site in &sites {
        println!("  site {site}");
    }
    assert!(!sites.is_empty(), "the clean run passes a site");
}

struct Outcome {
    label: String,
    killed: HostEnd,
    orphans: usize,
    restart: HostEnd,
    differing: Vec<String>,
}

fn cut_run(run: &Path, name: &str, label: String, cut: &Cut) -> Outcome {
    let root = scratch(run, name);
    let mut second = None;
    let killed = run_host(&root, cut, "killed", &mut second);
    let orphans = standing_peers(&root, Duration::from_secs(5));
    let restart = match second {
        Some(second) => second,
        None => run_host(&root, &Cut::None, "restart", &mut None),
    };
    let mut differing = differences(&report(&root));
    if restart.code != Some(0) {
        differing.insert(0, format!("restart status={:?}", restart.code));
    }
    if matches!(cut, Cut::Stall(_)) && killed.code != Some(0) {
        differing.insert(0, format!("stalled host status={:?}", killed.code));
    }
    Outcome {
        label,
        killed,
        orphans,
        restart,
        differing,
    }
}

fn kill_sweep_matches_the_clean_run() {
    let run = new_run();
    let (sites, took) = clean(&run);
    let timed: u32 = std::env::var(TIMED)
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(48);
    let mut cuts: Vec<(String, String, Cut)> = sites
        .iter()
        .enumerate()
        .map(|(at, site)| {
            let ordinal = at as u64 + 1;
            let name = format!("site-{ordinal:03}");
            (name, format!("site {site}"), Cut::Site(ordinal))
        })
        .collect();
    for nth in 0..timed {
        let delay = took * 4 * nth / timed.max(1);
        let name = format!("timed-{nth:03}");
        let label = format!("timed {} us", delay.as_micros());
        cuts.push((name, label, Cut::After(delay)));
    }
    for (at, site) in sites.iter().enumerate() {
        let ordinal = at as u64 + 1;
        let name = format!("stall-{ordinal:03}");
        cuts.push((name, format!("stall {site}"), Cut::Stall(ordinal)));
    }
    println!("sweep: {} cuts under {run:?}", cuts.len());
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
                    let outcome = cut_run(&run, name, label.clone(), cut);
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
        println!(
            "{:<34} killed {:?}/{:?} in {:>5} ms, orphans {}, restart {:?} in {:>6} ms: {verdict}",
            outcome.label,
            outcome.killed.code,
            outcome.killed.signal,
            outcome.killed.took.as_millis(),
            outcome.orphans,
            outcome.restart.code,
            outcome.restart.took.as_millis(),
        );
    }
    println!("sweep: {} cuts, {failed} differ", outcomes.len());
    assert_eq!(failed, 0, "every cut ends in the clean run's state");
}

const RACERS: usize = 3;

/// Each root takes `RACERS` hosts started together, and every host runs until the root is settled.
fn hosts_started_together_settle_one_root() {
    let run = new_run();
    let roots: usize = std::env::var(RACES)
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(32);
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
                    let root = scratch(&run, &format!("race-{at:03}"));
                    let ends: Vec<HostEnd> = std::thread::scope(|hosts| {
                        let started: Vec<_> = (0..RACERS)
                            .map(|nth| {
                                let root = &root;
                                hosts.spawn(move || {
                                    run_host(root, &Cut::None, &format!("racer-{nth}"), &mut None)
                                })
                            })
                            .collect();
                        started
                            .into_iter()
                            .map(|host| host.join().expect("a racer's thread"))
                            .collect()
                    });
                    let mut differing = differences(&report(&root));
                    let codes: Vec<_> = ends.iter().map(|end| end.code).collect();
                    if codes.iter().any(|code| *code != Some(0)) {
                        differing.insert(0, format!("host statuses={codes:?}"));
                    }
                    let orphans = standing_peers(&root, Duration::from_secs(5));
                    let took = ends.iter().map(|end| end.took.as_millis()).max();
                    let same = differing.is_empty() && orphans == 0;
                    failed.fetch_add(usize::from(!same), Ordering::SeqCst);
                    println!(
                        "race {at:03}: statuses {codes:?}, longest {took:?} ms, orphans {orphans}: {}",
                        if same {
                            "same".to_owned()
                        } else {
                            format!("DIFFERS {differing:?}")
                        }
                    );
                }
            });
        }
    });
    let failed = failed.into_inner();
    println!("races: {roots} roots of {RACERS} hosts, {failed} differ, under {run:?}");
    assert_eq!(failed, 0, "every raced root ends in the clean run's state");
}

type Case = (&'static str, bool, fn());

const CASES: [Case; 3] = [
    ("clean_run_settles", false, clean_run_settles),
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
];

fn main() {
    if let Some(role) = std::env::var_os(ROLE) {
        let root = PathBuf::from(std::env::var_os(ROOT).expect("the role's root"));
        match role.to_str() {
            Some("peer") => peer::play(&root),
            Some("host") => std::process::exit(host::run(&root)),
            Some("create") => fixture::create(&root),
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
