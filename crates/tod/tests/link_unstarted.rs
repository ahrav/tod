#![cfg(all(
    target_os = "linux",
    feature = "intake-spool",
    feature = "host-os",
    feature = "destination-file",
    feature = "listener-https"
))]

use std::fs::File;

use tod::cli::Link;
use tod::link::run::{Unstarted, run};

#[test]
fn the_test_variable_is_judged_ahead_of_every_act_that_takes_a_descriptor() {
    let link = Link {
        session: "session".into(),
        place: "place".into(),
        pairs: Vec::new(),
        program: "/bin/true".into(),
        words: Vec::new(),
    };
    let null = File::open("/dev/null").expect("the null device");
    let more = std::iter::from_fn(|| null.try_clone().ok());
    let held: Vec<File> = more.take(1 << 20).collect();
    let unstarted = run(link, false).expect_err("no session starts");
    drop(held);
    assert_eq!(unstarted, Unstarted::OutsideTest);
}
