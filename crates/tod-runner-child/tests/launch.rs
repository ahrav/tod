#[path = "support/peer.rs"]
mod peer;

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{Write, pipe};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStringExt;

use tod_core::ports::runner::Submitted;
use tod_core::run::RunRequest;
use tod_runner_child::{Launch, wire};

use peer::{GRACE, Host, Part, Report, run_id};

const DIRECT: &str = "a_launch_runs_its_program_with_no_shell";
const WITNESS: &str = "TOD_RUNNER_CHILD_WITNESS";
/// `SHELL_WORDS` tests whether `Launch` preserves argument boundaries and passes shell metacharacters literally.
const SHELL_WORDS: [&str; 3] = [
    "",
    "two words",
    "$(true); `true` | true > /dev/null & echo '\"*?\"' \\",
];

fn roles(role: &str, _seed: u64) -> Part {
    match role {
        "direct" => Part::Host(Box::new(direct)),
        other => panic!("no role is named {other}"),
    }
}

/// The harness's start line on standard output reaches the adapter's pipe ahead of this role, so the role writes
/// its report to the witness pipe named by `WITNESS`.
fn direct() {
    let path = std::env::var_os(WITNESS).expect("the launch names the witness pipe");
    let report = Report::now(peer::descriptors());
    let frame = wire::request_frame(&RunRequest::ModelCall(report.encode()))
        .expect("a report fits one frame");
    File::options()
        .write(true)
        .open(path)
        .and_then(|mut witness| witness.write_all(&frame))
        .expect("the report reaches the witness pipe");
}

#[test]
fn a_launch_runs_its_program_with_no_shell() {
    peer::play(roles);
    let (mut witness, writer) = pipe().expect("a witness pipe");
    let path = format!("/proc/{}/fd/{}", std::process::id(), writer.as_raw_fd());
    let exe = std::env::current_exe().expect("the test binary's path");
    let mut args = vec![OsString::from(DIRECT)];
    args.extend(peer::FLAGS.map(OsString::from));
    args.extend(SHELL_WORDS.map(OsString::from));
    let launch = args
        .iter()
        .fold(Launch::new(&exe), |launch, arg| launch.arg(arg))
        .env(peer::ROLE, "direct")
        .env(WITNESS, &path)
        .grace(GRACE);
    let host = Host::new(launch);
    let run = run_id(1);
    assert_eq!(host.submit(run), Ok(Submitted::New), "a fresh id is new");
    let read = peer::guarded("the witness read", move || wire::read_request(&mut witness));
    let report = match read {
        Ok(Some(RunRequest::ModelCall(bytes))) => Report::decode(&bytes),
        other => panic!("the child writes its report to the witness pipe: {other:?}"),
    };
    drop(writer);
    let mut expected = vec![exe.into_os_string().into_vec()];
    expected.extend(args.into_iter().map(OsString::into_vec));
    assert_eq!(
        report.args, expected,
        "the child's arguments are the program and the launch's arguments, byte for byte"
    );
    assert_eq!(
        report.parent,
        fs::read("/proc/self/cmdline").expect("the test process's command line reads"),
        "the child's parent is the test process itself"
    );
    let env: BTreeSet<(Vec<u8>, Vec<u8>)> = report.env.into_iter().collect();
    let pairs = BTreeSet::from([
        (peer::ROLE.as_bytes().to_vec(), b"direct".to_vec()),
        (WITNESS.as_bytes().to_vec(), path.into_bytes()),
    ]);
    assert_eq!(
        env, pairs,
        "the child's environment is the launch's two pairs alone"
    );
    assert_eq!(host.stop(run), Ok(()), "stop on the run is Ok");
    assert!(peer::gone(report.pid), "the child's id is gone from /proc");
}
