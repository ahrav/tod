//! Unit tests start each child role by rerunning `roles::play` in the test binary.

use std::path::Path;
use std::thread;
use std::time::Duration;

use crate::child::Launch;

const ROLE: &str = "TOD_RUNNER_CHILD_ROLE";
const WATCHED: &str = "TOD_RUNNER_CHILD_WATCHED";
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

/// The child exits once no process stands under `pid`.
pub(crate) fn watching(pid: u32, grace: Duration) -> Launch {
    launch("watch", grace).env(WATCHED, pid.to_string())
}

#[test]
fn play() {
    let Some(role) = std::env::var_os(ROLE) else {
        return;
    };
    let watched = std::env::var(WATCHED).ok();
    for _ in 0..LIFE {
        match (role.to_str(), &watched) {
            (Some("sleep"), _) => {}
            (Some("watch"), Some(pid)) => {
                let entry = format!("/proc/{pid}");
                if !Path::new(&entry)
                    .try_exists()
                    .expect("the lookup in /proc succeeds")
                {
                    break;
                }
            }
            other => panic!("no role is named {other:?}"),
        }
        thread::sleep(PACE);
    }
    std::process::exit(0);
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

pub(crate) fn gone(pid: u32) -> bool {
    !Path::new(&format!("/proc/{pid}"))
        .try_exists()
        .expect("the lookup in /proc succeeds")
}

/// Polling ends when `pid` disappears or after `BOUND` paced waits.
#[track_caller]
pub(crate) fn await_gone(pid: u32, what: &str) {
    for _ in 0..BOUND {
        if gone(pid) {
            return;
        }
        thread::sleep(PACE);
    }
    panic!("{what}: a process stands under {pid} behind {BOUND} paces");
}
