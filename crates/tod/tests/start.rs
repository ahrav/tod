//! The binary builds the child-process runner through `descriptors::child_runner`, which reads the descriptor
//! table first. The case starts this test binary again under a shell whose redirection opens one descriptor
//! with close-on-exec clear, so the started process holds it, and the routine there refuses with the
//! descriptor's number: once for descriptor 3, the lowest above 2, and once for descriptor 7. The control
//! starts it with every such descriptor closed, and the routine builds the runner.
#![cfg(target_os = "linux")]

use std::process::Command;

use tod::descriptors::{self, Refusal};

#[path = "link/agent.rs"]
#[allow(dead_code, reason = "no program of this target withholds a body")]
mod agent;
#[path = "start/bodies.rs"]
mod bodies;
#[path = "start/bundles.rs"]
mod bundles;
#[path = "start/calls.rs"]
mod calls;
#[path = "start/configuration.rs"]
mod configuration;
#[path = "start/configured.rs"]
mod configured;
#[path = "start/crossing.rs"]
mod crossing;
#[path = "start/deliveries.rs"]
mod deliveries;
#[path = "start/door.rs"]
mod door;
#[path = "start/held_run.rs"]
mod held_run;
#[path = "start/intake_paths.rs"]
mod intake_paths;
#[path = "start/launch.rs"]
mod launch;
#[path = "start/names.rs"]
mod names;
#[path = "../../tod-runner-child/tests/support/peer.rs"]
mod peer;
#[path = "start/peer_loop.rs"]
mod peer_loop;
#[path = "start/projects.rs"]
mod projects;
#[path = "start/refused_root.rs"]
mod refused_root;
#[path = "start/replay.rs"]
mod replay;
#[path = "start/room.rs"]
mod room;
#[path = "start/root.rs"]
mod root;
#[path = "start/session_unit.rs"]
mod session_unit;
#[path = "service/support.rs"]
mod support;
#[path = "start/triage_arm.rs"]
mod triage_arm;
#[path = "start/wired.rs"]
mod wired;
#[path = "../../tod-runner-child/tests/support/world.rs"]
#[allow(dead_code, reason = "a session takes a part of the world alone")]
mod world;

const PART: &str = "part";

#[test]
fn part() {
    agent::play();
    peer::play(wired::part);
}

const ROLE: &str = "TOD_START_ROLE";

/// Run in the started process alone: the routine's answer as the exit status, 0 for a built runner, the
/// descriptor's number for the refusal of a descriptor from 3 to 9 and 1 for any other answer.
#[test]
fn role() {
    if std::env::var_os(ROLE).is_none() {
        return;
    }
    let launch = tod_runner_child::Launch::new("/bin/true");
    let code = match descriptors::child_runner(launch) {
        Ok(_) => 0,
        Err(Refusal::Inherited(fd @ 3..=9)) => i32::try_from(fd).unwrap_or(1),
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
    for open in [3_u32, 7] {
        let others = closing(&mut held.iter().filter(|fd| **fd != open));
        assert_eq!(
            started(shell, &format!("{open}</dev/null{others}")),
            i32::try_from(open).expect("a low descriptor number"),
            "the routine refuses descriptor {open}, the harness holding {held:?}"
        );
    }
    assert_eq!(
        started(shell, &closing(&mut held.iter())),
        0,
        "with no such descriptor the routine builds the runner, the harness holding {held:?}"
    );
}
