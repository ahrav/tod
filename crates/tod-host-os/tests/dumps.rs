#![cfg(target_os = "linux")]

use std::process::Command;

const CASE: &str = "forbid_ends_the_core_limit_and_the_dumpable_flag_of_the_process";
const CHILD: &str = "dumps-child";

fn policy() -> (libc::rlim_t, libc::rlim_t, i32) {
    let mut limit = libc::rlimit {
        rlim_cur: 7,
        rlim_max: 7,
    };
    // SAFETY: `limit` is valid for writing throughout the call.
    let read = unsafe { libc::getrlimit(libc::RLIMIT_CORE, &raw mut limit) };
    assert_eq!(read, 0, "the core limit reads");
    // SAFETY: With `PR_GET_DUMPABLE`, `libc::prctl` takes no further argument.
    let dumpable = unsafe { libc::prctl(libc::PR_GET_DUMPABLE) };
    (limit.rlim_cur, limit.rlim_max, dumpable)
}

fn limit(both: libc::rlim_t) {
    let limit = libc::rlimit {
        rlim_cur: both,
        rlim_max: both,
    };
    // SAFETY: `limit` is valid for reading throughout the call.
    let set = unsafe { libc::setrlimit(libc::RLIMIT_CORE, &raw const limit) };
    assert_eq!(set, 0, "the core limit is set");
}

fn ended() {
    let (_, hard, _) = policy();
    assert!(
        hard > 1,
        "the case needs a hard core limit above 1 byte: {hard}"
    );
    limit(hard);
    assert_eq!(policy(), (hard, hard, 1), "a process starts dumpable");
    tod_host_os::dumps::forbid().expect("the calls are answered");
    assert_eq!(policy(), (1, 1, 0));
    let limits = std::fs::read_to_string("/proc/self/limits").expect("the process's own limits");
    let core = limits.lines().find(|line| line.starts_with("Max core"));
    let core: Vec<&str> = core.expect("the core limit").split_whitespace().collect();
    assert_eq!(core[4..], ["1", "1", "bytes"]);
    let own = std::fs::read_dir("/proc/self/fd").expect("the process's own descriptors");
    assert!(own.count() >= 3, "the table reads");
    rerun("executed");
    tod_host_os::dumps::forbid().expect("a second call is answered");
    assert_eq!(policy(), (1, 1, 0), "a second call changes nothing");
}

fn rerun(role: &str) {
    let ran = Command::new(std::env::current_exe().expect("the test binary"))
        .args(["--exact", CASE, "--nocapture", "--test-threads=1", CHILD])
        .arg(role)
        .output()
        .expect("the child runs");
    assert_eq!(ran.status.code(), Some(0), "{role}: {ran:?}");
    let out = String::from_utf8_lossy(&ran.stdout);
    assert!(out.contains("1 passed"), "{role}: the child ran: {out}");
}

#[test]
fn forbid_ends_the_core_limit_and_the_dumpable_flag_of_the_process() {
    match std::env::args().skip_while(|arg| arg != CHILD).nth(1) {
        None => ["ended", "at zero"].into_iter().for_each(rerun),
        Some(role) if role == "ended" => ended(),
        Some(role) if role == "executed" => {
            assert_eq!(policy(), (1, 1, 1), "the limits are inherited");
        }
        Some(_) => {
            limit(0);
            tod_host_os::dumps::forbid().expect("a hard limit of 0 is answered");
            assert_eq!(policy(), (0, 0, 0), "a hard limit of 0 stands");
        }
    }
}
