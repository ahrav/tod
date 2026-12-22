#![cfg(target_os = "linux")]

use std::process::Command;

const CASE: &str = "forbid_ends_the_core_limit_and_the_dumpable_flag_of_the_process";
const CHILD: &str = "dumps-child";

fn limit() -> libc::rlimit {
    let mut limit = libc::rlimit {
        rlim_cur: 1,
        rlim_max: 1,
    };
    // SAFETY: `limit` is valid for writing throughout the call.
    let read = unsafe { libc::getrlimit(libc::RLIMIT_CORE, &raw mut limit) };
    assert_eq!(read, 0, "the core limit reads");
    limit
}

fn dumpable() -> i32 {
    // SAFETY: With `PR_GET_DUMPABLE`, `libc::prctl` takes no further argument.
    unsafe { libc::prctl(libc::PR_GET_DUMPABLE) }
}

fn child() {
    let held = limit();
    let open = libc::rlimit {
        rlim_cur: held.rlim_max,
        rlim_max: held.rlim_max,
    };
    // SAFETY: `open` is valid for reading throughout the call.
    let opened = unsafe { libc::setrlimit(libc::RLIMIT_CORE, &raw const open) };
    assert_eq!(opened, 0, "the soft limit rises to the hard one");
    assert_eq!(dumpable(), 1, "a process starts dumpable");
    tod_host_os::dumps::forbid().expect("the calls are answered");
    assert_eq!((limit().rlim_cur, limit().rlim_max), (0, 0));
    assert_eq!(dumpable(), 0);
    let limits = std::fs::read_to_string("/proc/self/limits").expect("the process's own limits");
    let core = limits.lines().find(|line| line.starts_with("Max core"));
    let core: Vec<&str> = core.expect("the core limit").split_whitespace().collect();
    assert_eq!(core[4..], ["0", "0", "bytes"]);
    let own = std::fs::read_dir("/proc/self/fd").expect("the process's own descriptors");
    assert!(own.count() >= 3, "the table reads");
    tod_host_os::dumps::forbid().expect("a second call changes nothing");
}

#[test]
fn forbid_ends_the_core_limit_and_the_dumpable_flag_of_the_process() {
    if std::env::args().any(|arg| arg == CHILD) {
        return child();
    }
    let ran = Command::new(std::env::current_exe().expect("the test binary"))
        .args(["--exact", CASE, "--nocapture", "--test-threads=1", CHILD])
        .output()
        .expect("the child runs");
    assert_eq!(ran.status.code(), Some(0), "{ran:?}");
    let out = String::from_utf8_lossy(&ran.stdout);
    assert!(out.contains("1 passed"), "the child ran: {out}");
}
