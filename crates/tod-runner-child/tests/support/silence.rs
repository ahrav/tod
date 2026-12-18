//! `check` runs each other case alone and compares its normalized stdout with the control case's.

use std::io::{self, Read};
use std::process::{Command, Output, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

const CONTROL: &str = "TOD_RUNNER_CHILD_SILENT_CONTROL";
const FLAGS: [&str; 3] = ["--exact", "--nocapture", "--test-threads=1"];
const PACE: Duration = Duration::from_millis(1);
const HANG_GUARD: Duration = Duration::from_secs(20);
/// `LIFE` status reads at `PACE` span ten hang guards.
pub const LIFE: u32 = 200_000;
/// `drain` keeps the first `CAPTURE` bytes of a pipe, reads a longer pipe to its end and sends an error for it.
pub const CAPTURE: u64 = 1 << 20;

pub fn check(this: &str) {
    if std::env::var_os(CONTROL).is_some() {
        return;
    }
    let exe = std::env::current_exe().expect("the test binary's path");
    let mut list = Command::new(&exe);
    list.args(["--list", "--format", "terse"]);
    let listed = bounded(&mut list, LIFE)
        .unwrap_or_else(|_| panic!("the test binary lists its cases in {LIFE} paces"));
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

/// `bounded` runs `command` with stdin at EOF and a thread draining each output pipe. It returns `Ok` when
/// one of `paces` status reads at `PACE` finds the run ended. Otherwise it kills the run, collects it and returns
/// `Err` with the child's exit status and the drained output.
/// Either result requires both pipes to reach EOF before the hang guard expires, with successful reads and at
/// most `CAPTURE` bytes per pipe. A failed capture panics.
pub fn bounded(command: &mut Command, paces: u32) -> Result<Output, Output> {
    let mut run = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the run starts");
    let stdout = drain(run.stdout.take().expect("the run's output is piped"));
    let stderr = drain(run.stderr.take().expect("the run's error output is piped"));
    let mut ended = None;
    for _ in 0..paces {
        ended = run.try_wait().expect("the run's status reads");
        if ended.is_some() {
            break;
        }
        thread::sleep(PACE);
    }
    let status = ended.unwrap_or_else(|| {
        run.kill().expect("the stalled run is killed");
        run.wait().expect("the killed run is collected")
    });
    let output = Output {
        status,
        stdout: drained(stdout),
        stderr: drained(stderr),
    };
    if ended.is_some() {
        Ok(output)
    } else {
        Err(output)
    }
}

pub fn drain(mut pipe: impl Read + Send + 'static) -> mpsc::Receiver<io::Result<Vec<u8>>> {
    let (done, drained) = mpsc::channel();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let read = pipe
            .by_ref()
            .take(CAPTURE)
            .read_to_end(&mut bytes)
            .and_then(|_| io::copy(&mut pipe, &mut io::sink()))
            .and_then(|past| match past {
                0 => Ok(bytes),
                _ => Err(io::Error::other(format!(
                    "the run's pipe held {} bytes, past the capture bound of {CAPTURE}",
                    CAPTURE + past
                ))),
            });
        let _ = done.send(read);
    });
    drained
}

pub fn drained(pipe: mpsc::Receiver<io::Result<Vec<u8>>>) -> Vec<u8> {
    pipe.recv_timeout(HANG_GUARD)
        .expect("the run's pipe closes inside the hang guard")
        .expect("the run's pipe reads to its end")
}

fn alone(exe: &std::path::Path, case: &str, control: bool) -> Output {
    let mut command = Command::new(exe);
    command.arg(case).args(FLAGS);
    if control {
        command.env(CONTROL, "1");
    }
    let run = bounded(&mut command, LIFE).unwrap_or_else(|stalled| {
        panic!(
            "the case {case} ends alone in {LIFE} paces; it was killed and collected: {}\n{}",
            stalled.status,
            String::from_utf8_lossy(&stalled.stderr)
        )
    });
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
