#[path = "agent.rs"]
mod agent;
#[path = "attack.rs"]
mod attack;
#[path = "copy.rs"]
mod copy;
#[path = "crowd.rs"]
mod crowd;
#[path = "entry.rs"]
mod entry;
#[path = "feed.rs"]
mod feed;
#[path = "fixture.rs"]
mod fixture;
#[path = "halt.rs"]
mod halt;
#[path = "hold.rs"]
mod hold;
#[path = "host.rs"]
mod host;
#[path = "list.rs"]
mod list;
#[path = "lookup.rs"]
mod lookup;
#[path = "many.rs"]
mod many;
#[path = "pace.rs"]
mod pace;
#[path = "peer.rs"]
mod peer;
#[path = "replace.rs"]
mod replace;
#[path = "retire.rs"]
mod retire;
#[path = "scan.rs"]
mod scan;
#[path = "serve.rs"]
mod serve;
#[path = "sites.rs"]
mod sites;
#[path = "soak.rs"]
mod soak;
#[path = "standins.rs"]
mod standins;
#[path = "../service/support.rs"]
mod support;
#[path = "word.rs"]
mod word;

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
pub const FEED: &str = "TOD_WHOLE_FEED";
pub const STALE_MS: &str = "TOD_WHOLE_STALE_MS";
pub const NAP_MS: &str = "TOD_WHOLE_NAP_MS";
const NAP_HOST_MS: &str = "TOD_WHOLE_NAP_HOST_MS";
const SECOND_KILL_MS: &str = "TOD_WHOLE_SECOND_KILL_MS";
pub const WAIT_MS: &str = "TOD_WHOLE_WAIT_MS";
pub const KILL_NAME: &str = "TOD_WHOLE_KILL_NAME";
pub const CAP: &str = "TOD_WHOLE_CAP";
pub const REFUSE_SPEND: &str = "TOD_WHOLE_REFUSE_SPEND";
pub const RETOOL: &str = "TOD_WHOLE_RETOOL";
pub const RECALL: &str = "TOD_WHOLE_RECALL";
pub const ADAPTERS: &str = "TOD_WHOLE_ADAPTERS";
pub const FAULT: &str = "TOD_WHOLE_FAULT";
pub const LOSE_SUBMIT: &str = "TOD_WHOLE_LOSE_SUBMIT";
pub const JOB_MS: &str = "TOD_WHOLE_JOB_MS";
/// Producers and the worker use two sources when `number(SOURCES)` returns `Some(2)` and one source otherwise.
pub const SOURCES: &str = "TOD_WHOLE_SOURCES";
const A_FED: &str = "TOD_WHOLE_A_FED";
const TIMED: &str = "TOD_WHOLE_TIMED";
const RACES: &str = "TOD_WHOLE_RACES";
const CUTS: &str = "TOD_WHOLE_CUTS";
const LIMITS: &str = "TOD_WHOLE_LIMITS";
const FEED_EXE: &str = "TOD_WHOLE_FEED_EXE";
const CREATE_EXE: &str = "TOD_WHOLE_CREATE_EXE";
pub const STORES: &str = "stores";
pub const SPOOL: &str = "spool";
pub const DESTINATION_FILE: &str = "destination.jsonl";
pub const SITE_LOG: &str = "sites.log";
pub const PEER_LOG: &str = "peer.log";
pub const MODEL_LOG: &str = "model.log";
pub const INSTANCES: &str = "instances";
pub const JOBS: &str = "jobs";

/// `Model`: each run makes two model turns ahead of its effect. `Tool`: each task runs one tool, parks behind
/// the call's wait and takes its effect once the job's completion has settled that wait. `Agent`: the tool
/// plan with one model turn ahead of the tool call and one behind the job's log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plan {
    Effect,
    Wait,
    Model,
    Tool,
    Agent,
}

impl Plan {
    const fn name(self) -> &'static str {
        match self {
            Self::Effect => "effect",
            Self::Wait => "wait",
            Self::Model => "model",
            Self::Tool => "tool",
            Self::Agent => "agent",
        }
    }

    /// True for a plan whose runs make model turns.
    pub const fn models(self) -> bool {
        matches!(self, Self::Model | Self::Agent)
    }

    /// True for a plan whose tasks run a tool.
    pub const fn tools(self) -> bool {
        matches!(self, Self::Tool | Self::Agent)
    }
}

pub fn plan() -> Plan {
    match std::env::var(PLAN).as_deref() {
        Ok("wait") => Plan::Wait,
        Ok("model") => Plan::Model,
        Ok("tool") => Plan::Tool,
        Ok("agent") => Plan::Agent,
        _ => Plan::Effect,
    }
}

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

/// True for a plan whose task parks behind one wait that a completion from the spool settles.
pub fn waits() -> bool {
    plan() == Plan::Wait || plan().tools()
}

pub fn source() -> SourceId {
    if serve::chosen() {
        return tod::serve::setup::source();
    }
    SourceId::new("whole-source").expect("a source name")
}

pub fn sources() -> Vec<SourceId> {
    let second = SourceId::new("whole-source-b").expect("a source name");
    match number(SOURCES) {
        Some(2) => vec![source(), second],
        _ => vec![source()],
    }
}

/// Goals laid at root creation belong to the first source. When `TOD_WHOLE_A_FED` parses as a `usize` N, the
/// N lowest-numbered fed goals belong to the first source and each later fed goal to the last source.
/// Otherwise odd-numbered fed goals belong to the first source and even-numbered fed goals to the last.
pub fn source_of(goal: usize) -> SourceId {
    let mut all = sources();
    let laid = goals() - fed();
    let second = match number(A_FED) {
        Some(first) => goal > laid + first,
        None => goal > laid && (goal - laid).is_multiple_of(2),
    };
    if second {
        all.pop().expect("a source")
    } else {
        all.swap_remove(0)
    }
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
    plan: Plan,
    /// The cursor's `stale_after_ms`, and the time the peer sleeps behind its wake context.
    held: Option<(u64, u64)>,
    /// The scope's budget cap in billionths.
    cap: Option<u64>,
    /// The host's store answers `Unavailable`, with nothing committed, to its nth commit of a spend row alone.
    refuse_spend: Option<u64>,
    /// The peer runs its tool again where the job of its open call reads gone.
    retool: bool,
    /// The host wires the workspace's in-memory compute and sandbox adapters in place of the stand-ins on
    /// files.
    memory: bool,
    /// The time from a host's first sight of an accepted job to the job's completion.
    job_ms: Option<u64>,
    /// The sandbox stand-in answers each host's first submit `OutcomeUnknown` and accepts nothing.
    lose_submit: bool,
}

impl Shape {
    fn of_env() -> Self {
        Self {
            goals: goals(),
            plan: plan(),
            held: None,
            cap: number(CAP).map(|cap| cap as u64),
            refuse_spend: number(REFUSE_SPEND).map(|nth| nth as u64),
            retool: std::env::var_os(RETOOL).is_some(),
            memory: std::env::var(ADAPTERS).is_ok_and(|kind| kind == "memory"),
            job_ms: number(JOB_MS).map(|millis| millis as u64),
            lose_submit: std::env::var_os(LOSE_SUBMIT).is_some(),
        }
    }

    fn settled(self) -> Vec<String> {
        let n = self.goals;
        let parks = self.plan == Plan::Wait || self.plan.tools();
        let (events, waits) = if parks { (2 * n, n) } else { (n, 0) };
        let mut lines = vec![
            format!("tasks total={n} done={n} cancelled=0"),
            format!("events total={events} handled={events} bound={events}"),
            format!("operations total={n} confirmed={n} receipts={n}"),
            format!("waits total={waits} open=0"),
            "cursor failure=false".to_owned(),
            "spool drained=true unread=Ok(0)".to_owned(),
            format!("destination lines={n} unowned=0 whole=true"),
            "blobs event=true operation=true".to_owned(),
            "oracle state=[] end=[]".to_owned(),
        ];
        if self.plan.models() {
            lines.push("money rule=[]".to_owned());
        }
        if self.plan.tools() {
            lines.push("tool rule=[]".to_owned());
        }
        lines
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
    let other = match role {
        "feed" => std::env::var_os(FEED_EXE),
        "create" => std::env::var_os(CREATE_EXE),
        _ => None,
    };
    let exe = match other {
        Some(path) => PathBuf::from(path),
        None => std::env::current_exe().expect("the test binary's path"),
    };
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
        .env(PLAN, shape.plan.name())
        .env_remove(KILL_AT)
        .env_remove(KILL_NAME)
        .env_remove(hold::HOLD_AT)
        .env_remove(hold::HOLD_CURSOR)
        .env_remove(hold::HOLD_WAIT)
        .stdin(Stdio::null());
    match shape.cap {
        Some(cap) => command.env(CAP, cap.to_string()),
        None => command.env_remove(CAP),
    };
    match shape.refuse_spend {
        Some(nth) => command.env(REFUSE_SPEND, nth.to_string()),
        None => command.env_remove(REFUSE_SPEND),
    };
    if shape.retool {
        command.env(RETOOL, "1");
    } else {
        command.env_remove(RETOOL);
    }
    command.env(ADAPTERS, if shape.memory { "memory" } else { "file" });
    match shape.job_ms {
        Some(millis) => command.env(JOB_MS, millis.to_string()),
        None => command.env_remove(JOB_MS),
    };
    if shape.lose_submit {
        command.env(LOSE_SUBMIT, "1");
    } else {
        command.env_remove(LOSE_SUBMIT);
    }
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
    /// The host is killed at its first pass of a site of this name.
    Named(&'static str),
    After(Duration),
    /// The host stands still at the site while a second host settles the root, and then runs on.
    Stall(u64),
    /// The host pauses on its first visit to the named site until a second host exits.
    StallNamed(&'static str),
    /// The first host stalls at the numbered site while the second host runs. At the first host's next pass
    /// of the named site the driver kills the first host where the flag is true, and otherwise runs a third
    /// host and then resumes the first host.
    StallThen(u64, &'static str, bool),
    /// The host stands still at the site while `tod cancel` names the root's first task, and then runs on.
    Cancel(u64),
    /// The host stands still at the site while `tod pause` runs, and runs on; `tod resume` follows.
    Pause(u64),
    /// The host runs under a file size limit of this many bytes.
    Limit(u64),
    /// The host's writes past this many bytes fail until the driver lifts the limit after the delay.
    Starved(u64, Duration),
    /// The host's commit at this site runs under a hold of the store's write lock.
    Hold(u64),
    /// The host's idle cursor commit of this ordinal runs under a hold of the store's write lock.
    HoldCursor(u64),
    /// The host's commit at this site runs under a hold of `TOD_WHOLE_HOLD_MS` milliseconds, 35,000 where
    /// unset, which outlasts the task's lease of 30,000 ms. The host runs on once the commit has answered,
    /// and a second host starts on the root 1,000 ms into the hold.
    HoldBeside(u64),
}

#[derive(Debug)]
struct HostEnd {
    code: Option<i32>,
    signal: Option<i32>,
    took: Duration,
    at: Option<String>,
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
    let keeps = tag != "first" && std::env::var_os(replace::NAMED_FIRST).is_some();
    if tag == "later" || keeps {
        command.env_remove(replace::NAMED);
    }
    if tag != "later"
        && let Ok(earlier) = std::env::var(scan::LATER)
    {
        command.env(scan::EARLIER, earlier);
    }
    if tag == "first" && std::env::var_os(replace::EARLY_FIRST).is_some() {
        command.env(replace::MOVE, "early");
    }
    if tag == "0"
        && let Some(nap) = number(NAP_HOST_MS)
    {
        command.env(NAP_MS, nap.to_string());
    }
    if let Some(limit_ms) = limit_ms {
        command.env(LIMIT_MS, limit_ms.to_string());
    }
    let site = match cut {
        Cut::Site(site) | Cut::Stall(site) | Cut::Cancel(site) | Cut::Pause(site) => Some(*site),
        Cut::StallThen(site, ..) => Some(*site),
        Cut::None | Cut::Named(_) | Cut::After(_) | Cut::Limit(_) | Cut::Starved(..) => None,
        Cut::Hold(_) | Cut::HoldCursor(_) | Cut::HoldBeside(_) | Cut::StallNamed(_) => None,
    };
    if let Some(site) = site {
        command.env(KILL_AT, site.to_string());
    }
    match cut {
        Cut::Hold(site) => drop(command.env(hold::HOLD_AT, site.to_string())),
        Cut::HoldCursor(nth) => {
            command.env(hold::HOLD_CURSOR, nth.to_string());
            command.env(pace::STAY_MS, "8000");
        }
        Cut::HoldBeside(site) => {
            command.env(hold::HOLD_AT, site.to_string());
            if std::env::var_os(hold::HOLD_MS).is_none() {
                command.env(hold::HOLD_MS, "35000");
            }
            command.env(hold::HOLD_WAIT, "0");
        }
        _ => {}
    }
    if let Cut::Named(name) | Cut::StallNamed(name) | Cut::StallThen(_, name, _) = cut {
        command.env(KILL_NAME, name);
    }
    let stalls = matches!(cut, Cut::Stall(_) | Cut::StallNamed(_) | Cut::StallThen(..));
    if stalls || matches!(cut, Cut::Cancel(_) | Cut::Pause(_)) {
        command.stdin(Stdio::piped());
    }
    let started = Instant::now();
    let mut child = command.spawn().expect("the host starts");
    let out = child.stdout.take().expect("the host's output is piped");
    let announced = std::cell::RefCell::new(None);
    let mut reader = BufReader::new(out);
    let mut at_site = || {
        let mut line = String::new();
        while reader.read_line(&mut line).is_ok_and(|read| read > 0) {
            if line.starts_with("AT ") {
                *announced.borrow_mut() = Some(line.trim().to_owned());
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
        Cut::None | Cut::Limit(_) | Cut::Hold(_) | Cut::HoldCursor(_) => {}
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
        Cut::Site(_) | Cut::Named(_) => {
            if at_site() {
                child.kill().expect("the kill is sent");
            }
        }
        Cut::After(delay) => {
            std::thread::sleep(*delay);
            let _ = child.kill();
        }
        Cut::HoldBeside(_) => {
            std::thread::sleep(Duration::from_secs(1));
            let mut none = (None, Vec::new());
            beside.0 = Some(run_host(root, shape, &Cut::None, "second", &mut none));
        }
        Cut::Stall(_) | Cut::StallNamed(_) => {
            if at_site() {
                let mut none = (None, Vec::new());
                let beside_cut = match number(SECOND_KILL_MS) {
                    Some(millis) => Cut::After(Duration::from_millis(millis as u64)),
                    None => Cut::None,
                };
                beside.0 = Some(run_host(root, shape, &beside_cut, "second", &mut none));
                resume(&mut child);
            }
        }
        Cut::StallThen(_, _, kill) => {
            if at_site() {
                let mut none = (None, Vec::new());
                let second = run_host(root, shape, &Cut::None, "second", &mut none);
                let mut input = child.stdin.take().expect("the host's input is piped");
                let _ = input.write_all(b"\n");
                let _ = input.flush();
                let mut third = None;
                if at_site() {
                    if *kill {
                        child.kill().expect("the kill is sent");
                    } else {
                        third = Some(run_host(root, shape, &Cut::None, "third", &mut none));
                        let _ = input.write_all(b"\n");
                    }
                }
                beside.0 = match third {
                    Some(third) if second.code == Some(0) => Some(third),
                    _ => Some(second),
                };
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
                // A resume whose commit the store left unanswered is asked again, as its line tells.
                for _ in 0..5 {
                    let line = operator(root, "resume", None);
                    let resumed = line.contains("status Some(0)");
                    beside.1.push(line);
                    if resumed {
                        break;
                    }
                }
            }
        }
    }
    let status = child.wait().expect("the host is collected");
    HostEnd {
        code: status.code(),
        signal: status.signal(),
        took: started.elapsed(),
        at: announced.into_inner(),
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
        plan: Plan::Wait,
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

/// The scope's cap of 800,000 billionths holds three quotes of the plan's first turn, 229,000 each. Three
/// hosts in a row are killed at their first site ahead of the model's call, so the model answers no call. A
/// fourth host then runs with no cut for 75,000 ms.
fn a_scope_keeps_its_cap_after_killed_turns() {
    let run = new_run();
    let shape = Shape {
        plan: Plan::Model,
        cap: Some(800_000),
        ..Shape::of_env()
    };
    let root = scratch(&run, "holds", shape);
    let money = |root: &Path| {
        let lines = report(root, shape);
        let line = lines.iter().find(|line| line.starts_with("~ money"));
        line.cloned().unwrap_or_default()
    };
    for nth in 1..=3 {
        let cut = Cut::Named("model.call:before");
        let tag = format!("killed-{nth}");
        let killed = run_host(&root, shape, &cut, &tag, &mut (None, Vec::new()));
        println!("host {nth} {killed:?}");
        println!("  {}", money(&root));
        assert_eq!(killed.signal, Some(9), "host {nth} was killed at its site");
    }
    let none = &mut (None, Vec::new());
    let last = run_host_with(&root, shape, &Cut::None, "last", none, Some(75_000));
    println!("last host {last:?}");
    for line in report(&root, shape) {
        println!("  {line}");
    }
    for line in lines_of(&root.join(PEER_LOG)) {
        println!("  peer {line}");
    }
    assert_eq!(
        last.code,
        Some(0),
        "a host settles the root behind three killed turns that the model never answered"
    );
}

/// The host's store answers `Unavailable`, with nothing committed, to the settle of the first model turn. The
/// model answers both turns, and the host settles the root with no cut.
fn a_refused_settle_leaves_no_hold() {
    let run = new_run();
    let shape = Shape {
        plan: Plan::Model,
        refuse_spend: Some(2),
        ..Shape::of_env()
    };
    let root = scratch(&run, "settle", shape);
    let end = run_host(&root, shape, &Cut::None, "only", &mut (None, Vec::new()));
    let lines = report(&root, shape);
    println!("host {end:?}");
    for line in &lines {
        println!("  {line}");
    }
    for line in lines_of(&root.join("host-only.err")) {
        if line.contains("a commit of") || line.contains("ModelCall") {
            println!("  {line}");
        }
    }
    assert_eq!(end.code, Some(0), "the host settles the root");
    let money = lines.iter().find(|line| line.starts_with("~ money"));
    assert!(
        money.is_some_and(|line| line.contains(" holds=0 ")),
        "the spend row holds no reservation once every turn was answered and the root is settled"
    );
}

/// The host is killed between the commit of a tool call's wait and the submit of its job. A second host then
/// has 100,000 ms, or `TOD_WHOLE_LIMIT_MS`: the killed host's lease takes up to 30,000 ms of them, and the
/// lease that a park keeps takes up to 30,000 ms more.
fn a_killed_tool_call_reaches_the_sandbox() {
    let run = new_run();
    let shape = Shape {
        plan: Plan::Tool,
        ..Shape::of_env()
    };
    let root = scratch(&run, "call", shape);
    let cut = Cut::Named("sandbox.submit:before");
    let killed = run_host(&root, shape, &cut, "killed", &mut (None, Vec::new()));
    assert_eq!(killed.signal, Some(9), "the host was killed at its site");
    let none = &mut (None, Vec::new());
    let limit = number(LIMIT_MS).map_or(100_000, |millis| millis as u64);
    let second = run_host_with(&root, shape, &Cut::None, "second", none, Some(limit));
    println!("second host {second:?}");
    for line in report(&root, shape) {
        println!("  {line}");
    }
    for line in lines_of(&root.join(PEER_LOG)) {
        println!("  peer {line}");
    }
    assert_eq!(
        second.code,
        Some(0),
        "a second host settles the root whose tool call was stored and never submitted"
    );
}

/// A job lasts 3,000 ms. The first host is killed 1,500 ms after its start, with the task parked behind its
/// open call, and a second host has 60,000 ms. The case runs over the stand-ins on files, where the root
/// settles, and then over the workspace's in-memory compute and sandbox adapters.
fn a_restarted_host_serves_a_parked_tool_call() {
    let run = new_run();
    let over = |memory: bool, name: &str| {
        let shape = Shape {
            plan: Plan::Tool,
            memory,
            job_ms: Some(3_000),
            ..Shape::of_env()
        };
        let root = scratch(&run, name, shape);
        let cut = Cut::After(Duration::from_millis(1_500));
        let killed = run_host(&root, shape, &cut, "killed", &mut (None, Vec::new()));
        let none = &mut (None, Vec::new());
        let second = run_host_with(&root, shape, &Cut::None, "second", none, Some(60_000));
        println!("{name}: killed {killed:?}, second host {second:?}");
        for line in report(&root, shape) {
            println!("  {line}");
        }
        for line in lines_of(&root.join(PEER_LOG)) {
            println!("  peer {line}");
        }
        second.code
    };
    assert_eq!(over(false, "files"), Some(0), "the root settles over files");
    assert_eq!(
        over(true, "memory"),
        Some(0),
        "a second host settles the root whose task parked behind a call of the killed host"
    );
}

/// The sandbox stand-in answers the host's first submit `OutcomeUnknown` and accepts nothing. The run gets
/// its call's id and parks, and the host has 45,000 ms. No host is killed.
fn a_lost_submit_is_made_again() {
    let run = new_run();
    let shape = Shape {
        plan: Plan::Tool,
        lose_submit: true,
        ..Shape::of_env()
    };
    let root = scratch(&run, "lost", shape);
    let none = &mut (None, Vec::new());
    let end = run_host_with(&root, shape, &Cut::None, "only", none, Some(45_000));
    println!("host {end:?}");
    for line in report(&root, shape) {
        println!("  {line}");
    }
    for line in lines_of(&root.join(PEER_LOG)) {
        println!("  peer {line}");
    }
    assert_eq!(
        end.code,
        Some(0),
        "the host settles the root whose one submit answered an unknown outcome"
    );
}

/// The host log's line of its hold, the passes that name a refusal or an ended run, and the time it settled.
fn held_lines(log: &Path) -> Vec<String> {
    let told = |line: &String| {
        line.starts_with("host: hold ")
            || line.contains("refused: Some")
            || line.contains("Ended(")
            || line.contains("host: settled at")
            || line.contains("unsettled at the limit")
    };
    let lines = lines_of(log).into_iter().filter(told);
    lines.map(|line| line.replace("host: ", "")).collect()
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
    let killed = matches!(
        cut,
        Cut::Site(_) | Cut::Named(_) | Cut::After(_) | Cut::Limit(_)
    );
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
    if matches!(cut, Cut::Hold(_) | Cut::HoldCursor(_) | Cut::HoldBeside(_)) {
        beside.1.extend(held_lines(&root.join("host-first.err")));
    }
    if matches!(cut, Cut::HoldBeside(_)) {
        let second = held_lines(&root.join("host-second.err")).into_iter();
        beside
            .1
            .extend(second.map(|line| format!("second: {line}")));
    }
    let paths = |line: &&String| line.starts_with("~ money") || line.starts_with("~ tool");
    beside.1.extend(report.iter().filter(paths).cloned());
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
            "timed" | "limit" | "hold" | "hold-cursor" | "hold-beside" => {}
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
    if kinds.split(',').any(|kind| kind == "hold") {
        for (at, site) in sites.iter().enumerate() {
            if site.ends_with(" records.commit:before") {
                let ordinal = at as u64 + 1;
                let label = format!("hold {site}");
                cuts.push((format!("hold-{ordinal:03}"), label, Cut::Hold(ordinal)));
            }
        }
    }
    if kinds.split(',').any(|kind| kind == "hold-beside") {
        for (at, site) in sites.iter().enumerate() {
            if site.ends_with(" records.commit:before") {
                let ordinal = at as u64 + 1;
                let label = format!("hold-beside {site}");
                let name = format!("hold-beside-{ordinal:03}");
                cuts.push((name, label, Cut::HoldBeside(ordinal)));
            }
        }
    }
    if kinds.split(',').any(|kind| kind == "hold-cursor") {
        let label = "hold idle cursor commit 1".to_owned();
        cuts.push(("hold-cursor".to_owned(), label, Cut::HoldCursor(1)));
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
    if kinds.split(',').any(|kind| kind == "hold") {
        let costs = hold_costs(outcomes.iter().map(|(_, outcome)| outcome));
        println!(
            "hold costs: {} cuts refused a relay or ended a run or a pass early, {} left a reservation, {} \
             left a billed answer out of the trace",
            costs[0], costs[1], costs[2]
        );
        assert_eq!(
            costs, [0; 3],
            "a held commit costs its caller the wait alone"
        );
    }
}

/// The counts of cuts whose lines show a refused relay or a run or pass that ended other than `Finished` or
/// `Parked`, a money line with a reservation, and a money line whose trace holds less than the bill.
fn hold_costs<'a>(outcomes: impl Iterator<Item = &'a Outcome>) -> [usize; 3] {
    let field = |line: &str, name: &str| -> Option<u64> {
        let fields = line.split(' ').filter_map(|field| field.split_once('='));
        let mut named = fields.filter(|(key, _)| *key == name);
        named.next().and_then(|(_, value)| value.parse().ok())
    };
    let mut costs = [0; 3];
    for outcome in outcomes {
        let ended = |line: &String| {
            let early = line.contains("Ended(")
                && !line.contains("Ended(Finished)")
                && !line.contains("Ended(Parked)");
            early || line.contains("refused: Some")
        };
        let money = outcome
            .beside
            .iter()
            .find(|line| line.starts_with("~ money"));
        let reserved = money.is_some_and(|line| field(line, "holds") != Some(0));
        let untraced = money.is_some_and(|line| field(line, "bill") != field(line, "traced"));
        costs[0] += usize::from(outcome.beside.iter().any(ended));
        costs[1] += usize::from(reserved);
        costs[2] += usize::from(untraced);
    }
    costs
}

fn kill_sweep_matches_the_clean_run() {
    let kinds = std::env::var(CUTS).unwrap_or_else(|_| "kill,timed,stall".to_owned());
    sweep(Shape::of_env(), &kinds);
}

/// The hold of `TOD_WHOLE_HOLD_MS` milliseconds, 5,500 where unset, falls on each commit of the clean run in
/// turn, and on the first idle cursor commit of a host that stays 8,000 ms. The case fails where a cut ends
/// outside the clean run's state, and where a cut of the kind `hold` shows a cost beyond the wait. With
/// `TOD_WHOLE_ASK_AGAIN=<rounds>` each host's record store starts a commit again that many times after a
/// busy start. `TOD_WHOLE_CUTS=hold-beside` gives each commit a hold of 35,000 ms with a second host beside.
fn hold_sweep_matches_the_clean_run() {
    let kinds = std::env::var(CUTS).unwrap_or_else(|_| "hold,hold-cursor".to_owned());
    sweep(Shape::of_env(), &kinds);
}

fn replace_sweep_matches_the_clean_run() {
    replace::sweep(Shape::of_env());
}

fn an_appended_list_reads_by_its_rules() {
    list::reads_by_its_rules(&new_run());
}

fn an_appended_list_of_ten_thousand_entries_reads() {
    list::reads_many(&new_run());
}

fn a_handle_answers_behind_a_changed_directory() {
    retire::probe(&new_run());
}

fn a_reader_that_keeps_its_place_reads_as_the_whole_reader() {
    list::place_reads_as_whole(&new_run());
}

fn operator_sweep_ends_in_a_judged_state() {
    let kinds = std::env::var(CUTS).unwrap_or_else(|_| "cancel,pause".to_owned());
    sweep(Shape::of_env(), &kinds);
}

/// The count of hosts started together on one root, `TOD_WHOLE_RACERS`, 3 when unset.
fn racers() -> usize {
    number("TOD_WHOLE_RACERS").unwrap_or(3)
}

/// Each root takes `racers()` hosts started together, and every host runs until the root is settled.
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
                        let started: Vec<_> = (0..racers())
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
                    let paths = |line: &&String| {
                        line.starts_with("~ money")
                            || line.starts_with("~ tool")
                            || (replace::after().is_some() && line.starts_with("~ spools"))
                    };
                    for line in report(&root, shape).iter().filter(paths) {
                        println!("    {line}");
                    }
                }
            });
        }
    });
    let failed = failed.into_inner();
    println!(
        "races of {shape:?}: {roots} roots of {} hosts, {failed} differ, under {run:?}",
        racers()
    );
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

/// Each root takes `racers()` slots. A slot's first host is killed after a drawn delay of up to 3,000 ms, its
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
                        let slots: Vec<_> = (0..racers())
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
                    let paths = |line: &&String| line.starts_with("~ money") || line.starts_with("~ tool");
                    for line in report(&root, shape).iter().filter(paths) {
                        println!("    {line}");
                    }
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

const CASES: [Case; 29] = [
    ("soak_of_the_entry_settles", true, soak::soak),
    ("fed_root_settles", true, feed::fed_root_settles),
    (
        "lookup_cost_of_unacknowledged_deliveries",
        true,
        lookup::cost,
    ),
    (
        "entry_sweep_settles_each_root",
        true,
        entry::sweep,
    ),
    ("lock_beside_producers", true, many::lock_beside_producers),
    (
        "log_growth_under_a_stalled_reader",
        true,
        halt::log_growth_under_a_stalled_reader,
    ),
    (
        "hold_sweep_matches_the_clean_run",
        true,
        hold_sweep_matches_the_clean_run,
    ),
    (
        "operator_commands_under_a_held_lock",
        true,
        crowd::operator_commands_under_a_held_lock,
    ),
    ("clean_run_settles", false, clean_run_settles),
    ("hosts_load_one_store", true, crowd::hosts_load_one_store),
    (
        "operator_commands_beside_hosts",
        true,
        crowd::operator_commands_beside_hosts,
    ),
    (
        "a_lost_submit_is_made_again",
        true,
        a_lost_submit_is_made_again,
    ),
    (
        "a_restarted_host_serves_a_parked_tool_call",
        true,
        a_restarted_host_serves_a_parked_tool_call,
    ),
    (
        "a_refused_settle_leaves_no_hold",
        true,
        a_refused_settle_leaves_no_hold,
    ),
    (
        "a_killed_tool_call_reaches_the_sandbox",
        true,
        a_killed_tool_call_reaches_the_sandbox,
    ),
    (
        "a_scope_keeps_its_cap_after_killed_turns",
        true,
        a_scope_keeps_its_cap_after_killed_turns,
    ),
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
    (
        "replace_sweep_matches_the_clean_run",
        true,
        replace_sweep_matches_the_clean_run,
    ),
    (
        "an_appended_list_reads_by_its_rules",
        false,
        an_appended_list_reads_by_its_rules,
    ),
    (
        "an_appended_list_of_ten_thousand_entries_reads",
        true,
        an_appended_list_of_ten_thousand_entries_reads,
    ),
    (
        "a_handle_answers_behind_a_changed_directory",
        true,
        a_handle_answers_behind_a_changed_directory,
    ),
    (
        "a_reader_that_keeps_its_place_reads_as_the_whole_reader",
        false,
        a_reader_that_keeps_its_place_reads_as_the_whole_reader,
    ),
];

fn main() {
    if let Some(role) = std::env::var_os(ROLE) {
        let root = PathBuf::from(std::env::var_os(ROOT).expect("the role's root"));
        match role.to_str() {
            Some("peer") => peer::play(&root),
            Some("host") => std::process::exit(host::run(&root)),
            Some("entry") => std::process::exit(entry::serve(&root)),
            Some("entry-feed") => entry::feed(&root),
            Some("entry-report") => entry::report(&root)
                .iter()
                .for_each(|line| println!("{line}")),
            Some("soak-entry") => std::process::exit(soak::serve(&root)),
            Some("soak-answers") => println!("{}", soak::answers(&root).display()),
            Some("soak-feed") => soak::feed(&root),
            Some("soak-backup") => std::process::exit(copy::backup(&root)),
            Some("soak-check") => std::process::exit(copy::check(&root)),
            Some("soak-check-loop") => std::process::exit(copy::check_loop(&root)),
            Some("soak-backup-loop") => std::process::exit(copy::backup_loop(&root)),
            Some("soak-lock") => std::process::exit(copy::lock(&root)),
            Some("soak-word") => std::process::exit(word::word(&root)),
            Some("soak-post") => attack::feed(&root),
            Some("soak-attack") => attack::wave(&root),
            Some("soak-probe") => attack::probe(&root),
            Some("soak-ask") => attack::ask(&root),
            Some("soak-tell") => attack::tell(),
            Some("soak-judge") => attack::judge(&root)
                .iter()
                .for_each(|line| println!("{line}")),
            Some("soak-goals") => soak::goals(&root)
                .iter()
                .for_each(|line| println!("{line}")),
            Some("soak-report") => soak::report(&root)
                .iter()
                .for_each(|line| println!("{line}")),
            Some("create") => fixture::create(&root),
            Some("stand-rows") => fixture::stand_rows(&root),
            Some("repeat") => feed::repeats(&root),
            Some("feed") => fixture::feed(&root),
            Some("feed-times") => feed::times(&root)
                .iter()
                .for_each(|line| println!("{line}")),
            Some("pin") => halt::pin(&root),
            Some("spin") => many::spin(&root),
            Some("probe") => pace::probe(&root),
            Some("load") => pace::load(&root),
            Some("operator") => std::process::exit(hold::operator_role(&root)),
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
