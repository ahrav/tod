#[cfg(feature = "host-os")]
pub mod account;
#[cfg(feature = "host-os")]
pub mod across;
pub mod agent;
pub mod args;
#[cfg(all(feature = "host-os", feature = "listener-https"))]
pub mod endpoints;
pub mod health;
pub mod host;
#[cfg(feature = "agent")]
pub mod launch;
pub mod layout;
pub mod peer;
#[cfg_attr(
    not(all(feature = "host-os", feature = "listener-https")),
    allow(
        dead_code,
        reason = "`wire` and `served` alone compare the stored projects"
    )
)]
pub mod projects;
pub mod replace;
pub mod run;
pub mod setup;
pub mod spend;
pub mod status;
pub mod stop;
#[cfg(feature = "host-os")]
pub mod wire;

use std::sync::Arc;

#[cfg(all(feature = "host-os", feature = "listener-https"))]
use std::{
    ffi::OsString,
    fmt::Display,
    io::Write,
    net::SocketAddr,
    os::fd::AsFd,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    sync::mpsc,
    time::Duration,
};

#[cfg(feature = "host-os")]
use tod_store_sqlite::HostClock;

use self::stop::Stop;
#[cfg(all(feature = "host-os", feature = "listener-https"))]
use self::{
    agent::Names,
    endpoints::{Endpoints, Sink},
    health::{HealthFile, Reason, Refusal, Status},
    run::{Board, Faults, GateCounts, Stepper},
};
#[cfg(feature = "host-os")]
use self::{
    host::HostFns,
    run::{StopAsked, Wait, Wake},
};

pub type Stops = Arc<dyn Fn(Stop<'_>) + Send + Sync>;

#[cfg(feature = "host-os")]
pub struct Host {
    pub store_clock: HostClock,
    pub wait: Wait,
    pub wake: Wake,
    pub stop_asked: StopAsked,
    pub stops: Stops,
    pub on_launch: agent::OnLaunch,
    pub fns: HostFns,
    #[cfg(feature = "listener-https")]
    pub read_deadline: std::time::Duration,
    #[cfg(feature = "listener-https")]
    pub read_wait: tod_reference_reader::Wait,
}

#[cfg(all(feature = "host-os", feature = "listener-https"))]
impl Host {
    pub fn system() -> std::io::Result<Self> {
        let (wait, wake) = run::waking();
        let wake_at_stop = wake.clone();
        Ok(Self {
            store_clock: Arc::new(tod_store_sqlite::system_clock),
            wait,
            wake,
            stop_asked: Arc::new(tod_host_os::signals::on_stop(move || wake_at_stop())?),
            stops: Arc::new(|_| {}),
            on_launch: Arc::new(|launch| launch),
            fns: HostFns::system(),
            read_deadline: READ_DEADLINE,
            read_wait: Box::new(tod_reference_reader::Ended::within),
        })
    }
}

/// The deadline of each read of a referenced value.
#[cfg(all(feature = "host-os", feature = "listener-https"))]
pub const READ_DEADLINE: Duration = Duration::from_secs(5);

#[cfg(all(feature = "host-os", feature = "listener-https"))]
pub const CLIENT_PROGRAM: &str = "/usr/bin/aws";

#[cfg(all(feature = "host-os", feature = "listener-https"))]
pub struct References {
    pub key: Option<String>,
    pub chain: Option<String>,
    pub anchor: Option<String>,
}

#[cfg(all(feature = "host-os", feature = "listener-https"))]
pub struct Reads {
    pub references: References,
    pub client: PathBuf,
    pub deadline: Duration,
    pub wait: tod_reference_reader::Wait,
}

#[cfg(all(feature = "host-os", feature = "listener-https"))]
pub const STARTED: &str = "tod serve: started on";

#[cfg(all(feature = "host-os", feature = "listener-https"))]
fn announce(address: SocketAddr) -> std::io::Result<Announcer> {
    let (go, released) = mpsc::channel();
    let (held, holds) = mpsc::channel();
    let (flushed, receipt) = mpsc::channel();
    let line = move || {
        if released.recv().is_err() {
            return;
        }
        let mut out = std::io::stdout().lock();
        let _ = held.send(());
        if writeln!(out, "{STARTED} {address}")
            .and_then(|()| out.flush())
            .is_ok()
        {
            let _ = flushed.send(());
        }
    };
    std::thread::Builder::new().spawn(line)?;
    Ok(Announcer { go, holds, receipt })
}

#[cfg(all(feature = "host-os", feature = "listener-https"))]
struct Announcer {
    go: mpsc::Sender<()>,
    holds: mpsc::Receiver<()>,
    receipt: mpsc::Receiver<()>,
}

#[cfg(all(feature = "host-os", feature = "listener-https"))]
impl Announcer {
    fn release(self) -> mpsc::Receiver<()> {
        let _ = self.go.send(());
        let _ = self.holds.recv_timeout(run::IDLE);
        self.receipt
    }
}

#[cfg(all(feature = "host-os", feature = "listener-https"))]
fn listener_down(health: &mut HealthFile, address: SocketAddr, found: impl Display) -> u8 {
    down(health, Refusal::new(Reason::Listener, address, found))
}

#[cfg(all(feature = "host-os", feature = "listener-https"))]
fn down(health: &mut HealthFile, refusal: Refusal) -> u8 {
    let _ = health.write(Status::Unhealthy(refusal.reason()));
    said(refusal)
}

#[cfg(all(feature = "host-os", feature = "listener-https"))]
fn said(line: impl Display) -> u8 {
    said_by(line, std::time::Instant::now() + run::IDLE);
    1
}

/// `said_by` returns `true` once the whole line is written. It returns `false` when a write fails or `until` passes first.
#[cfg(all(feature = "host-os", feature = "listener-https"))]
fn said_by(line: impl Display, until: std::time::Instant) -> bool {
    if std::time::Instant::now() >= until {
        return false;
    }
    let line = format!("tod serve: {line}\n");
    let descriptor = std::io::stderr()
        .as_fd()
        .try_clone_to_owned()
        .map(std::fs::File::from)
        .map(Arc::new);
    let retry = || {
        let left = until.saturating_duration_since(std::time::Instant::now());
        if !left.is_zero() {
            std::thread::sleep(left.min(Duration::from_millis(10)));
        }
        std::time::Instant::now() < until
    };
    #[cfg(target_os = "linux")]
    let mut regular = None;
    #[cfg(target_os = "linux")]
    {
        use std::os::{
            fd::AsRawFd,
            unix::fs::{FileTypeExt, OpenOptionsExt},
        };
        if let Ok(mut file) = descriptor.as_deref()
            && let Ok(meta) = file.metadata()
        {
            let kind = meta.file_type();
            if kind.is_file() {
                regular = descriptor
                    .as_ref()
                    .ok()
                    .map(|file| (Arc::clone(file), line.clone()));
            }
            let mut pipe = None;
            if kind.is_fifo()
                && let Some(flag) = tod_host_os::nowait::open_flag()
                && file.write(&[]).is_ok()
            {
                pipe = std::fs::OpenOptions::new()
                    .write(true)
                    .custom_flags(flag)
                    .open(format!("/proc/self/fd/{}", file.as_raw_fd()))
                    .ok();
            }
            if pipe.is_some() || kind.is_socket() {
                let mut bytes = line.as_bytes();
                while !bytes.is_empty() {
                    let put = match pipe.as_mut() {
                        Some(pipe) => pipe.write(bytes),
                        None => tod_host_os::nowait::send(file.as_fd(), bytes),
                    };
                    match put {
                        Ok(0) => break,
                        Ok(n) => bytes = &bytes[n..],
                        Err(e)
                            if e.kind() == std::io::ErrorKind::Interrupted
                                && std::time::Instant::now() < until =>
                        {
                            continue;
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && retry() => continue,
                        Err(_) => break,
                    }
                }
                return bytes.is_empty();
            }
        }
    }
    static WRITING: AtomicBool = AtomicBool::new(false);
    while WRITING
        .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
        .is_err()
    {
        if !retry() {
            return false;
        }
    }
    let (written, acknowledged) = mpsc::channel();
    let writer = move || {
        let put = match descriptor {
            Ok(mut file) => file.write_all(line.as_bytes()),
            Err(_) => std::io::stderr().write_all(line.as_bytes()),
        };
        WRITING.store(false, Ordering::Release);
        let _ = written.send(put.is_ok());
    };
    if std::thread::Builder::new().spawn(writer).is_ok() {
        let left = until.saturating_duration_since(std::time::Instant::now());
        acknowledged.recv_timeout(left) == Ok(true)
    } else {
        WRITING.store(false, Ordering::Release);
        #[cfg(target_os = "linux")]
        if let Some((mut file, line)) = regular
            && host::file_limit() == Some(host::UNLIMITED)
        {
            return file.write_all(line.as_bytes()).is_ok();
        }
        false
    }
}

#[cfg(all(feature = "host-os", feature = "listener-https"))]
fn usage() -> u8 {
    let _ = writeln!(std::io::stderr(), "{}", args::USAGE);
    2
}

#[cfg(all(feature = "host-os", feature = "listener-https"))]
fn rooted(entry: impl Display, found: impl Display) -> String {
    format!("root: {entry}: {found}")
}

/// `entry` runs the service over `root` on the calling thread and returns the process's exit status.
///
/// If `args::parse` fails, `entry` attempts to write `args::USAGE` to stderr and returns 2 before accessing
/// `root`. If `wire::wire` returns `None`, `entry` returns 1. If `Stepper::for_projects` fails, `entry` returns the
/// status of `run::unhealthy`. `entry` writes `healthy` to the health file for a wired listener and `unhealthy` with
/// the reason `gate` for an unwired one; if that write fails, `entry` returns 1. If listener startup or the
/// spawn of the writer thread fails, `entry` attempts to record `Status::Unhealthy(Reason::Listener)`, stops the
/// listener's workers, and returns 1. If `projects::gain_locked` fails for a nonempty list, `entry` passes `down` a `Refusal` of
/// `Reason::Stores` and returns the status of `down`.
/// When `args.projects` is nonempty and `Stepper::list_projects` fails, `entry` passes the error to `down` via
/// `wire::at_records` and returns the status from `down`.
/// The steps of `run::run` can begin before the thread that `announce` spawns completes the `STARTED` write.
/// When the loop returns 0, `entry` waits up to 100 ms for the writer's confirmation that it flushed the line
/// and returns 1 if the confirmation is absent; otherwise `entry` returns the status of `run::run`.
#[cfg(all(feature = "host-os", feature = "listener-https"))]
#[must_use]
pub fn entry(
    words: Vec<OsString>,
    root: &Path,
    host: Host,
    references: References,
    client: &Path,
    agent: Names,
) -> u8 {
    let Ok(args) = args::parse(words) else {
        return usage();
    };
    configured(agent).map_or_else(said, |configured| {
        served(args, root, host, references, client, configured)
    })
}

#[cfg(all(feature = "host-os", feature = "listener-https"))]
type Configured = (
    Option<agent::Agent>,
    Option<agent::Ruled>,
    Vec<projects::Project>,
);

#[cfg(all(feature = "host-os", feature = "listener-https"))]
fn configured(names: Names) -> Result<Configured, String> {
    let [_, _, _, _, _, _, _, _, _, named, _, _] = &names;
    let named = named.clone();
    let rule = agent::ruled(&names)?;
    let agent = match rule {
        Some(_) => None,
        None => agent::judged(names)?,
    };
    let ruled = rule.as_ref().map(|(cap, _)| *cap);
    let Some(cap) = agent.as_ref().map(|agent| agent.cap).or(ruled) else {
        return Ok((None, None, Vec::new()));
    };
    let projects = projects::judged(named.as_deref(), cap)?;
    Ok((agent, rule, projects))
}

#[cfg(all(feature = "host-os", feature = "listener-https"))]
fn served(
    mut args: args::Args,
    root: &Path,
    host: Host,
    references: References,
    client: &Path,
    (agent, rule, projects): Configured,
) -> u8 {
    args.agent = agent.map(|agent| (agent, host.on_launch));
    args.rule = rule;
    args.projects = projects;
    let reads = Reads {
        references,
        client: std::path::absolute(client).unwrap_or_else(|_| client.to_path_buf()),
        deadline: host.read_deadline,
        wait: host.read_wait,
    };
    let Some(wired) = wire::wire(&args, root, &host.store_clock, &host.stops, reads, host.fns)
    else {
        return 1;
    };
    let (faults, mut health) = (Faults::of(&wired.opened, &wired.producer), wired.health);
    health.stage();
    let mut ports = wire::service_ports(&wired.opened, &wired.fixed, wired.clock, wired.entropy);
    let mut runner: Arc<dyn tod_core::ports::runner::Runner> = wired.fixed.runner;
    let jobs = wired.agent.as_ref().and_then(|made| made.jobs.clone());
    #[cfg(feature = "agent")]
    if let Some(jobs) = &jobs {
        (ports.sandbox, ports.compute) = (jobs.clone(), jobs.clone());
    }
    let policy = wired.agent.map(|made| {
        (ports.model_access, runner) = (made.model_access, made.runner);
        (made.on_ready)(host.wake.clone());
        (made.policy, Some(made.room))
    });
    let sources = || args.projects.iter().map(projects::Project::source);
    let triage = wired.layout.triage_cap.map(|_| sources().collect());
    let mut stepper = match Stepper::for_projects(ports.clone(), runner, policy, triage) {
        Ok(stepper) => stepper,
        Err(error) => {
            let records = wired.layout.data().join(crate::stores::RECORDS);
            let found = format!("the worker was not built: {error}");
            let status = run::unhealthy(&mut health);
            said(Refusal::new(run::FAULTED, records.display(), found));
            return status;
        }
    };
    stepper.jobs = jobs;
    let named = !args.projects.is_empty();
    if named && let Err(found) = stepper.list_projects() {
        return down(&mut health, wire::at_records(wired.layout.data(), found));
    }
    let settled = if wired.listener.wired() {
        Status::Healthy
    } else {
        Status::Unhealthy(Reason::Gate)
    };
    let refusals = wired.listener.refusals();
    let refused: run::Refused = Box::new(move || {
        let read = refusals.read();
        GateCounts {
            direct: read.direct,
            verified: read.verified,
        }
    });
    let board = Board::new(&stepper, &health, wired.opened.spool.clone(), refused);
    let (clock, entropy) = (ports.clock.clone(), ports.entropy.clone());
    let settled_flag = Arc::new(AtomicBool::new(false));
    let endpoints = Endpoints {
        producer: wired.producer,
        spool: wired.opened.spool.clone(),
        wake: host.wake,
        stops: host.stops.clone(),
        shown: board.shown.clone(),
        ports,
        root: root.to_path_buf(),
        sink: Sink::new(&wired.layout, &wired.opened),
        settled: settled_flag.clone(),
    };
    let handler = endpoints::handler_for(endpoints, wired.projects);
    let address = wired.listener.address();
    let serving = match wired.listener.serve(handler) {
        Ok(serving) => serving,
        Err(error) => return listener_down(&mut health, address, format!("{error:?}")),
    };
    let announcer = match announce(address) {
        Ok(announcer) => announcer,
        Err(error) => return listener_down(&mut health, address, error),
    };
    let records = &*wired.opened.records;
    let mut roster_changed = false;
    if named {
        match projects::gain_roster_locked(records, (&*clock, &*entropy), &args.projects) {
            Ok(roster) => {
                roster_changed = roster != stepper.stored;
                stepper.stored = roster;
            }
            Err(found) => return down(&mut health, wire::at_records(wired.layout.data(), found)),
        }
    }
    if let Err(error) = health.write(settled) {
        return said(rooted(wired.layout.health().display(), error));
    }
    if roster_changed {
        board.post(&stepper, &health);
        settled_flag.store(true, Ordering::Release);
    } else {
        settled_flag.store(true, Ordering::Release);
        board.post(&stepper, &health);
    }
    let receipt = announcer.release();
    let status = run::run(
        stepper,
        &faults,
        host.wait,
        &host.stop_asked,
        &host.stops,
        &mut health,
        &board,
    );
    if status != 0 {
        if let Some(refusal) = faults.named(wired.layout.data()) {
            said(refusal);
        }
        return status;
    }
    let status = if receipt.recv_timeout(Duration::from_millis(100)).is_err() {
        let found = "the start line was not written inside 100 ms";
        said(rooted("standard output", found))
    } else {
        status
    };
    drop(serving);
    if let Some(refusal) = faults.named(wired.layout.data()) {
        let status = run::unhealthy(&mut health);
        said(refusal);
        return status;
    }
    status
}

/// `start` runs the service over `root` and returns the process's exit status.
///
/// If `args::parse` fails, `start` returns 2 before it calls `forbid`. If `forbid` or `Host::system` fails, `start`
/// returns 1 before it accesses `root`. Otherwise it returns the status of `served`. `start` undoes neither the
/// changes of `forbid` nor the signal handlers of `Host::system` when it returns.
/// `Host::system` registers the stop signals only after `configured` accepts `agent`.
///
/// `values` holds `TOD_TLS_KEY`, `TOD_TLS_CERT`, and `TOD_FRONT_CERT`, in that order. `None` denotes an unset
/// reference. `start` replaces each invalid UTF-8 sequence of a value with U+FFFD.
#[cfg(all(feature = "host-os", feature = "listener-https"))]
#[must_use]
pub fn start(words: Vec<OsString>, root: &Path, values: [Option<OsString>; 3], agent: Names) -> u8 {
    start_under(tod_host_os::dumps::forbid, words, root, values, agent)
}

#[cfg(all(feature = "host-os", feature = "listener-https"))]
fn start_under(
    forbid: fn() -> std::io::Result<()>,
    words: Vec<OsString>,
    root: &Path,
    values: [Option<OsString>; 3],
    agent: Names,
) -> u8 {
    let Ok(args) = args::parse(words) else {
        return usage();
    };
    if let Err(error) = forbid() {
        return said(rooted("the core dumps", error));
    }
    let configured = match configured(agent) {
        Ok(configured) => configured,
        Err(line) => return said(line),
    };
    let host = match Host::system() {
        Ok(host) => host,
        Err(error) => return said(rooted("the stop signals", error)),
    };
    let named = |value: Option<OsString>| value.map(|value| value.to_string_lossy().into_owned());
    let [key, chain, anchor] = values.map(named);
    let references = References { key, chain, anchor };
    let client = Path::new(CLIENT_PROGRAM);
    served(args, root, host, references, client, configured)
}

#[cfg(all(test, feature = "host-os", feature = "listener-https"))]
mod tests {
    use std::ffi::OsString;
    use std::process::Command;

    use super::{STARTED, args, start_under};
    use crate::stores::Scratch;

    #[test]
    fn a_line_at_its_deadline_starts_no_write() {
        assert!(!super::said_by("a line", std::time::Instant::now()));
    }

    const CASE: &str = "serve::tests::a_start_whose_core_dumps_cannot_be_ended_ends_at_status_1_and_touches_no_path";
    const CHILD: &str = "core-dumps-child";
    const LINE: [&str; 8] = [
        "--mode",
        "shadow",
        "--port",
        "0",
        "--destination",
        "private",
        "--region",
        "test-1",
    ];

    #[test]
    fn a_start_whose_core_dumps_cannot_be_ended_ends_at_status_1_and_touches_no_path() {
        let mut role = std::env::args_os().skip_while(|arg| arg != CHILD).skip(1);
        if let Some(root) = role.next() {
            let refused = || Err(std::io::Error::other("the case's own refusal"));
            let words: Vec<OsString> = role.collect();
            let (tls, agent) = Default::default();
            let status = start_under(refused, words, root.as_ref(), tls, agent);
            std::process::exit(i32::from(status));
        }
        let binary = std::env::current_exe().expect("the test binary");
        let within = binary.parent().expect("the test binary's directory");
        let refused = "tod serve: root: the core dumps: the case's own refusal\n".to_owned();
        let usage = format!("{}\n", args::USAGE);
        for (words, status, line) in [(&LINE[..], 1, refused), (&LINE[2..], 2, usage)] {
            let case = Scratch::new(within, "serve-core-dumps").expect("a new directory");
            let ran = Command::new(&binary)
                .args([
                    "--exact",
                    CASE,
                    "--nocapture",
                    "--test-threads=1",
                    "--",
                    CHILD,
                ])
                .arg(case.path())
                .args(words)
                .output()
                .expect("the child runs");
            assert_eq!(ran.status.code(), Some(status), "{ran:?}");
            assert_eq!(String::from_utf8_lossy(&ran.stderr), line);
            let out = String::from_utf8_lossy(&ran.stdout);
            assert!(!out.contains(STARTED), "no start line: {out}");
            let mut left = std::fs::read_dir(case.path()).expect("the root");
            assert!(left.next().is_none(), "no path is touched");
            let named = [case.path().to_path_buf()];
            case.remove(&[], &named).expect("the root is removed");
        }
    }
}
