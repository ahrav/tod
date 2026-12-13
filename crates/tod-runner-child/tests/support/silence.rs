//! `check` runs each other case alone and compares its normalized stdout with the control case's.

use std::process::{Command, Output, Stdio};
use std::thread;

const CONTROL: &str = "TOD_RUNNER_CHILD_SILENT_CONTROL";
const FLAGS: [&str; 3] = ["--exact", "--nocapture", "--test-threads=1"];

pub fn check(this: &str) {
    if std::env::var_os(CONTROL).is_some() {
        return;
    }
    let exe = std::env::current_exe().expect("the test binary's path");
    let listed = Command::new(&exe)
        .args(["--list", "--format", "terse"])
        .stdin(Stdio::null())
        .output()
        .expect("the test binary lists its cases");
    let listed = String::from_utf8(listed.stdout).expect("the list of cases is text");
    let cases: Vec<&str> = listed
        .lines()
        .filter_map(|line| line.strip_suffix(": test"))
        .collect();
    assert!(
        cases.contains(&this),
        "the test binary lists this case as {this}: {cases:?}"
    );
    let silent = normal(&alone(&exe, this, true), this);
    thread::scope(|scope| {
        for case in cases.into_iter().filter(|case| *case != this) {
            let (exe, silent) = (&exe, &silent);
            scope.spawn(move || {
                let run = alone(exe, case, false);
                let written = normal(&run, case);
                assert!(
                    written == *silent,
                    "the case {case} and its child processes leave on standard output the harness's text alone, as a case that returns at once: {written:?} against {silent:?}\n{}",
                    String::from_utf8_lossy(&run.stderr)
                );
            });
        }
    });
}

fn alone(exe: &std::path::Path, case: &str, control: bool) -> Output {
    let mut command = Command::new(exe);
    command
        .arg(case)
        .args(FLAGS)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if control {
        command.env(CONTROL, "1");
    }
    let run = command.output().expect("the case starts alone");
    assert!(
        run.status.success(),
        "the case {case} passes alone: {}\n{}",
        run.status,
        String::from_utf8_lossy(&run.stderr)
    );
    run
}

fn normal(run: &Output, case: &str) -> String {
    let text = String::from_utf8_lossy(&run.stdout).replace(case, "<case>");
    match text.split_once("finished in ") {
        Some((head, tail)) => {
            let rest = tail.split_once('s').map_or("", |(_, rest)| rest);
            format!("{head}finished in <time>s{rest}")
        }
        None => text,
    }
}
