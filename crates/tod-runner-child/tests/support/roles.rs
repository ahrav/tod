//! Unit tests start each child role by rerunning `roles::play` in the test binary.

use std::fs::File;
use std::io::{self, PipeReader, PipeWriter, Read, Write};
use std::os::fd::AsRawFd;
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use tod_core::run::RunRequest;

use crate::child::Launch;
use crate::wire;

#[path = "identity.rs"]
mod identity;

pub(crate) use identity::{Identity, start_time};

const ROLE: &str = "TOD_RUNNER_CHILD_ROLE";
const WATCHED: &str = "TOD_RUNNER_CHILD_WATCHED";
const WATCHED_START: &str = "TOD_RUNNER_CHILD_WATCHED_START";
const GATE: &str = "TOD_RUNNER_CHILD_GATE";
const WITNESS: &str = "TOD_RUNNER_CHILD_WITNESS";
/// The iteration limit lets a child exit even if its test fails to clean it up.
const LIFE: u32 = 30_000;
const PACE: Duration = Duration::from_millis(1);

/// `exec` keeps the shell's process id for the role, keeps the run's output pipe open as descriptor 3 and sends
/// the harness's standard output to standard error.
fn launch(role: &str, grace: Duration) -> Launch {
    Launch::new("/bin/sh")
        .arg("-c")
        .arg("exec \"$0\" --exact roles::play 3>&1 1>&2")
        .arg(std::env::current_exe().expect("the test binary's path"))
        .env(ROLE, role)
        .grace(grace)
        .expect("a grace inside the bound")
}

/// The child keeps running after its input closes.
pub(crate) fn lingering(grace: Duration) -> Launch {
    launch("sleep", grace)
}

/// `player` builds a command to run only `roles::play` in this test binary. When `stalls` is true, the command
/// assigns the child the `sleep` role.
pub(crate) fn player(stalls: bool) -> Command {
    let mut player = Command::new(std::env::current_exe().expect("the test binary's path"));
    player.args(["--exact", "roles::play"]).env_remove(ROLE);
    if stalls {
        player.env(ROLE, "sleep");
    }
    player
}

/// The child exits once `watched` is gone.
pub(crate) fn watching(watched: Identity, grace: Duration) -> Launch {
    launch("watch", grace)
        .env(WATCHED, watched.pid().to_string())
        .env(WATCHED_START, watched.started().to_string())
}

fn watched() -> Option<Identity> {
    let pid = std::env::var(WATCHED).ok()?.parse().ok()?;
    let started = std::env::var(WATCHED_START).ok()?.parse().ok()?;
    Some(Identity::at(pid, started))
}

/// The path that names this process's descriptor `end` to a child.
fn path(end: &impl AsRawFd) -> String {
    format!("/proc/{}/fd/{}", std::process::id(), end.as_raw_fd())
}

/// The request that the `relay` and `ask` roles send.
pub(crate) fn request() -> RunRequest {
    RunRequest::ModelCall(vec![7])
}

/// The child sends `request()`. If `gate` is supplied, the child proceeds when a one-byte read returns. It then
/// copies stdin to `witness` and exits at EOF.
pub(crate) fn relaying(gate: Option<&PipeReader>, witness: &PipeWriter, grace: Duration) -> Launch {
    let launch = launch("relay", grace).env(WITNESS, path(witness));
    match gate {
        Some(gate) => launch.env(GATE, path(gate)),
        None => launch,
    }
}

/// The child sends `request()` before draining stdin, then attempts a second send when `io::copy` returns.
pub(crate) fn asking(witness: &PipeWriter, grace: Duration) -> Launch {
    launch("ask", grace).env(WITNESS, path(witness))
}

pub(crate) const ASKED: &[u8] = b"asked";
pub(crate) const DRAINED: &[u8] = b"the child read its input's end";
pub(crate) const WATCH_CODE: i32 = 7;
/// `WATCH_EXPIRED` means every `watched.gone()` check returned false before the `watch` role exited.
pub(crate) const WATCH_EXPIRED: i32 = 8;

fn send_request() -> io::Result<()> {
    let frame = wire::request_frame(&request()).expect("the request fits one frame");
    File::options()
        .write(true)
        .open("/dev/fd/3")
        .and_then(|mut out| out.write_all(&frame))
}

fn witness() -> File {
    let path = std::env::var_os(WITNESS).expect("the launch names the witness pipe");
    File::options()
        .write(true)
        .open(path)
        .expect("the witness pipe opens")
}

fn relay() {
    let mut witness = witness();
    let gate = std::env::var_os(GATE).map(|gate| File::open(gate).expect("the gate opens"));
    send_request().expect("the request reaches the run's output pipe");
    if let Some(mut gate) = gate {
        let _ = gate.read(&mut [0]);
    }
    io::copy(&mut io::stdin(), &mut witness).expect("the input reaches the witness pipe");
    witness
        .write_all(DRAINED)
        .expect("the host holds the witness pipe");
    std::process::exit(0);
}

fn ask() {
    let mut witness = witness();
    send_request().expect("the request reaches the run's output pipe");
    let _ = io::copy(&mut io::stdin(), &mut io::sink());
    let _ = send_request();
    witness
        .write_all(ASKED)
        .expect("the host holds the witness pipe");
}

#[test]
fn play() {
    let Some(role) = std::env::var_os(ROLE) else {
        return;
    };
    match role.to_str() {
        Some("relay") => relay(),
        Some("ask") => ask(),
        _ => {}
    }
    let watched = watched();
    for _ in 0..LIFE {
        match (role.to_str(), &watched) {
            (Some("sleep" | "ask"), _) => {}
            (Some("watch"), Some(watched)) => {
                if watched.gone() {
                    std::process::exit(WATCH_CODE);
                }
            }
            other => panic!("no role is named {other:?}"),
        }
        thread::sleep(PACE);
    }
    std::process::exit(if role == "watch" { WATCH_EXPIRED } else { 0 });
}

pub(crate) const HANG_GUARD: Duration = Duration::from_secs(20);
/// `BOUND` paced waits span `HANG_GUARD`.
pub(crate) const BOUND: u32 = 20_000;

pub(crate) fn guarded<T: Send + 'static>(
    what: &str,
    call: impl FnOnce() -> T + Send + 'static,
) -> T {
    let (done, result) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let _ = done.send(call());
    });
    result
        .recv_timeout(HANG_GUARD)
        .unwrap_or_else(|error| panic!("{what} returns inside the hang guard: {error}"))
}

struct HeldClock(u32);

impl Drop for HeldClock {
    fn drop(&mut self) {
        crate::child::set_clock(self.0, None);
    }
}

/// `call` must begin an end attempt for child `pid`. The child's clock holds the instant of the entry until
/// `grace_end` returns the attempt's grace end, and holds that grace end until `call` returns.
#[track_caller]
pub(crate) fn at_grace_end<T: Send + 'static>(
    pid: u32,
    grace_end: impl Fn() -> Option<Instant>,
    call: impl FnOnce() -> T + Send + 'static,
) -> T {
    let clock = HeldClock(pid);
    crate::child::set_clock(pid, Some(Instant::now()));
    let (done, result) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let _ = done.send(call());
    });
    let mut paces = 0;
    let grace_end = loop {
        if let Some(grace_end) = grace_end() {
            break grace_end;
        }
        paces += 1;
        assert!(paces < BOUND, "the call begins an end attempt");
        thread::sleep(PACE);
    };
    crate::child::set_clock(pid, Some(grace_end));
    let result = result
        .recv_timeout(HANG_GUARD)
        .unwrap_or_else(|error| panic!("the call returns inside the hang guard: {error}"));
    drop(clock);
    result
}

pub(crate) fn gone(pid: u32) -> bool {
    !std::path::Path::new(&format!("/proc/{pid}"))
        .try_exists()
        .expect("the lookup in /proc succeeds")
}

/// State `Z` in `/proc/<pid>/stat` identifies an exited process that awaits reaping.
pub(crate) fn exited(pid: u32) -> bool {
    std::fs::read(format!("/proc/{pid}/stat")).is_ok_and(|stat| {
        let close = stat.iter().rposition(|byte| *byte == b')');
        close.is_some_and(|close| stat[close + 1..].starts_with(b" Z"))
    })
}

#[track_caller]
pub(crate) fn await_gone(own: Identity, what: &str) {
    for _ in 0..BOUND {
        if own.gone() {
            return;
        }
        thread::sleep(PACE);
    }
    let pid = own.pid();
    panic!("{what}: the process stands under {pid} behind {BOUND} paces");
}
