//! The binary builds the child-process runner through `descriptors::child_runner`, which reads the descriptor
//! table first. The case starts this test binary again under a shell whose redirection opens descriptor 7 with
//! close-on-exec clear, so the started process holds it, and the routine there refuses with the descriptor's
//! number. The control starts it with every such descriptor closed, and the routine builds the runner.
#![cfg(target_os = "linux")]

use std::process::Command;

use tod::descriptors::{self, Refusal};

const ROLE: &str = "TOD_START_ROLE";

/// Run in the started process alone: the routine's answer as the exit status, 0 for a built runner, 7 for the
/// refusal of descriptor 7 and 1 for any other answer.
#[test]
fn role() {
    if std::env::var_os(ROLE).is_none() {
        return;
    }
    let launch = tod_runner_child::Launch::new("/bin/true");
    let code = match descriptors::child_runner(launch) {
        Ok(_) => 0,
        Err(Refusal::Inherited(7)) => 7,
        Err(_) => 1,
    };
    std::process::exit(code);
}

/// Starts the role under `<shell> -c "exec <binary> <opens> --exact role"`, with `opens` the shell's redirections.
fn started(shell: &str, opens: &str) -> i32 {
    let exe = std::env::current_exe().expect("the test binary's path");
    let line = format!("exec \"$0\" --exact role {opens}");
    let status = Command::new(shell)
        .args(["-c", &line])
        .arg(exe)
        .env(ROLE, "start")
        .status()
        .expect("the shell runs");
    status.code().expect("the role exits")
}

#[test]
fn a_descriptor_open_across_exec_refuses_the_runner() {
    let held = descriptors::inherited().expect("the descriptor table reads");
    let shell = if held.iter().all(|fd| *fd <= 9) {
        "/bin/sh"
    } else {
        "/bin/bash"
    };
    let closing = |fds: &mut dyn Iterator<Item = &u32>| -> String {
        fds.map(|fd| format!(" {fd}<&-")).collect()
    };
    let others = closing(&mut held.iter().filter(|fd| **fd != 7));
    assert_eq!(
        started(shell, &format!("7</dev/null{others}")),
        7,
        "the routine refuses descriptor 7, the harness holding {held:?}"
    );
    assert_eq!(
        started(shell, &closing(&mut held.iter())),
        0,
        "with no such descriptor the routine builds the runner, the harness holding {held:?}"
    );
}
