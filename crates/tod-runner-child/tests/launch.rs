#[path = "support/peer.rs"]
mod peer;

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{Write, pipe};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStringExt;
use std::process::{Command, Output, Stdio};

use tod_core::ports::runner::{RunEnd, RunPoll, Submitted};
use tod_core::run::{RunReply, RunRequest};
use tod_runner_child::{Launch, wire};

use peer::{GRACE, Host, Part, Report, run_id};

const DIRECT: &str = "a_launch_runs_its_program_with_no_shell";
const QUIET: &str = "the_adapter_writes_nothing_on_its_hosts_output";
const HOST_DONE: i32 = 7;
const WITNESS: &str = "TOD_RUNNER_CHILD_WITNESS";
const NO_CASE_LINE: &str = "--quiet";
/// `SHELL_WORDS` tests whether `Launch` preserves argument boundaries and passes shell metacharacters literally.
const SHELL_WORDS: [&str; 3] = [
    "",
    "two words",
    "$(true); `true` | true > /dev/null & echo '\"*?\"' \\",
];

fn roles(role: &str, _seed: u64) -> Part {
    match role {
        "direct" => Part::Host(Box::new(direct)),
        "quiet-host" => Part::Host(Box::new(quiet_host)),
        "silent" => Part::Host(Box::new(|| std::process::exit(HOST_DONE))),
        "two-requests" => Part::Peer(Box::new(|peer| {
            peer.report();
            peer.checked();
            match peer.reply() {
                Some(RunReply::Stepped) => peer.checked(),
                Some(other) => panic!("reply 2 is the accepted Stepped: {other:?}"),
                None => (),
            }
            peer.drain();
        })),
        other => panic!("no role is named {other}"),
    }
}

/// The role writes its report to the pipe named by `WITNESS` to keep the report separate from the harness's
/// standard output.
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
    args.push(OsString::from(NO_CASE_LINE));
    args.extend(SHELL_WORDS.map(OsString::from));
    let launch = args
        .iter()
        .fold(Launch::new(&exe), |launch, arg| launch.arg(arg))
        .env(peer::ROLE, "direct")
        .env(WITNESS, &path)
        .grace(GRACE)
        .expect("the case's grace is inside the bound");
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

fn quiet_host() {
    let host = Host::new(peer::launch(QUIET, "two-requests", 0, GRACE));
    let run = run_id(1);
    let report = host.started(run);
    host.checked(run, 2);
    assert_eq!(
        host.answer(run, 2, RunReply::Stepped),
        Ok(()),
        "answer 2 is accepted"
    );
    host.checked(run, 3);
    assert_eq!(host.stop(run), Ok(()), "stop on a live run is Ok");
    assert!(peer::gone(report.pid), "the peer's id is gone from /proc");
    assert_eq!(
        host.poll(run),
        Ok(RunPoll::Ended(RunEnd::Stopped)),
        "the run ends as Stopped"
    );
    let live = run_id(2);
    let second = host.started(live);
    host.checked(live, 2);
    peer::guarded("the host's drop", move || drop(host));
    assert!(
        peer::gone(second.pid),
        "the drop ends the live run and reaps its peer"
    );
    std::process::exit(HOST_DONE);
}

fn role_run(role: &str) -> Output {
    let output = Command::new(std::env::current_exe().expect("the test binary's path"))
        .arg(QUIET)
        .args(peer::FLAGS)
        .env(peer::ROLE, role)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("the role starts");
    assert_eq!(
        output.status.code(),
        Some(HOST_DONE),
        "the {role} role runs to its end: {}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

#[test]
fn the_adapter_writes_nothing_on_its_hosts_output() {
    peer::play(roles);
    let control = role_run("silent");
    let host = role_run("quiet-host");
    assert!(
        host.stdout == control.stdout,
        "the host role's standard output holds the harness's own text alone, as that of the silent role, which exits at once: {:?} against {:?}",
        String::from_utf8_lossy(&host.stdout),
        String::from_utf8_lossy(&control.stdout)
    );
}

#[test]
fn the_cases_write_nothing_on_standard_output() {
    peer::silent("the_cases_write_nothing_on_standard_output");
}

#[test]
fn a_descriptor_gone_at_its_link_read_is_left_out_of_the_scan() {
    let read = |kind: std::io::ErrorKind| Err(std::io::Error::from(kind));
    let target = std::path::PathBuf::from("pipe:[41]");
    assert_eq!(
        peer::listed(7, Ok(target)),
        Some((7, b"pipe:[41]".to_vec())),
        "a link that reads is listed with its target's bytes"
    );
    assert_eq!(
        peer::listed(7, read(std::io::ErrorKind::NotFound)),
        None,
        "a descriptor closed between the listing and its link read counts as closed"
    );
    let denied =
        std::panic::catch_unwind(|| peer::listed(7, read(std::io::ErrorKind::PermissionDenied)));
    assert!(
        denied.is_err(),
        "a link read that fails with another error fails the scan"
    );
}
