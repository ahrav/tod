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
pub(crate) fn launch(role: &str, grace: Duration) -> Launch {
    Launch::new("/bin/sh")
        .arg("-c")
        .arg("exec \"$0\" --exact roles::play 3>&1 1>&2")
        .arg(std::env::current_exe().expect("the test binary's path"))
        .env(ROLE, role)
        .grace(grace)
        .expect("a grace inside the bound")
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
