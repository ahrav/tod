#![cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    not(any(
        target_arch = "mips64",
        target_arch = "mips64r6",
        target_arch = "sparc64"
    )),
    feature = "intake-spool",
    feature = "host-os",
    feature = "destination-file",
    feature = "listener-https"
))]

use std::fs::File;

use tod::cli::Link;
use tod::link::run::{Unstarted, run};

const DESCRIPTORS: i32 = 7;

// SAFETY: On the 64-bit Linux targets of this file's `cfg`, `rlimit` is two `u64` values, the current limit ahead of
// the maximum, and resource 7 is the limit of open descriptors. Each reference is valid for its call, `getrlimit`
// writes through the exclusive one, and `setrlimit` reads through the shared one.
unsafe extern "C" {
    safe fn getrlimit(resource: i32, limit: &mut [u64; 2]) -> i32;
    safe fn setrlimit(resource: i32, limit: &[u64; 2]) -> i32;
}

#[test]
fn a_live_link_whose_first_read_fails_ends_by_the_process_table_ahead_of_prompt_bind_and_program() {
    let link = Link {
        session: "session".into(),
        place: "place".into(),
        port: None,
        limit: None,
        pairs: Vec::new(),
        program: "/bin/true".into(),
        words: Vec::new(),
    };
    let null = File::open("/dev/null").expect("the null device");
    let mut limit = [0; 2];
    assert_eq!(getrlimit(DESCRIPTORS, &mut limit), 0, "the limit reads");
    let lowered = setrlimit(DESCRIPTORS, &[limit[0].min(256), limit[1]]);
    let more = std::iter::from_fn(|| null.try_clone().ok());
    let held: Vec<File> = more.take(256).collect();
    let full = null.try_clone().is_err();
    let unstarted = run(link, false);
    drop(held);
    let restored = setrlimit(DESCRIPTORS, &limit);
    assert_eq!((lowered, restored), (0, 0), "the limit is set and restored");
    assert!(full, "the descriptor table is full");
    let unstarted = unstarted.expect_err("no session starts");
    assert_eq!(unstarted, Unstarted::Processes);
}
