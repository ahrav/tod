#![cfg(all(
    target_os = "linux",
    feature = "intake-spool",
    feature = "host-os",
    feature = "destination-file",
    feature = "listener-https",
    not(feature = "agent")
))]

#[path = "service/support.rs"]
mod support;

use std::process::Command;

use support::{Case, LINE};

#[test]
fn a_build_without_the_feature_refuses_a_start_that_names_the_agent() {
    let case = Case::new("agent-absent");
    let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
    command.arg("serve").args(LINE).current_dir(case.root());
    let mut names = tod::serve::agent::Names::default();
    names[8] = Some("7".into());
    support::name(&mut command, &names);
    let ran = support::ran_with(command, "tod", "");
    let line = "tod serve: agent: the feature agent: absent from this build\n";
    assert_eq!(String::from_utf8_lossy(&ran.stderr), line);
    assert_eq!(ran.status.code(), Some(1), "{ran:?}");
    assert_eq!(support::listing(case.root()), [], "no path is made");
    case.finish();
}
