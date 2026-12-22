#![cfg(unix)]

use std::io::ErrorKind;
use std::process::Command;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use tod_host_os::signals::stopping;

const CASE: &str = "each_stop_signal_sets_the_flag_and_wakes_once_and_ends_no_process";
const CHILD: &str = "signals-child";
const HANG: Duration = Duration::from_secs(60);
const SIGNALS: [(i32, &str); 2] = [(15, "SIGTERM"), (2, "SIGINT")];

unsafe extern "C" {
    safe fn raise(signal: i32) -> i32;
}

fn child(signal: i32) {
    let (wake, woken) = mpsc::channel();
    let stopped = stopping(move || wake.send(()).expect("the case waits")).expect("the handler");
    assert!(!stopped(), "ahead of the signal");
    assert_eq!(raise(signal), 0, "the signal is sent");
    assert!(stopped(), "the handler set the flag");
    assert_eq!(woken.recv_timeout(HANG), Ok(()), "the wake");
    for (signal, name) in SIGNALS {
        assert_eq!(raise(signal), 0, "{name} is sent again");
    }
    assert!(stopped(), "the flag stands");
    assert_eq!(
        woken.recv_timeout(HANG),
        Err(RecvTimeoutError::Disconnected),
        "one wake for every signal of the process"
    );
    let again = stopping(|| {}).map(drop).map_err(|error| error.kind());
    assert_eq!(again, Err(ErrorKind::AlreadyExists), "a second call");
}

#[test]
fn each_stop_signal_sets_the_flag_and_wakes_once_and_ends_no_process() {
    let mut args = std::env::args().skip_while(|arg| arg != CHILD);
    if let Some(signal) = args.nth(1) {
        child(signal.parse().expect("a signal's number"));
        return;
    }
    for (signal, name) in SIGNALS {
        let ran = Command::new(std::env::current_exe().expect("the test binary"))
            .args(["--exact", CASE, "--nocapture", "--test-threads=1", CHILD])
            .arg(signal.to_string())
            .output()
            .expect("the child runs");
        assert_eq!(ran.status.code(), Some(0), "{name}: {ran:?}");
        let out = String::from_utf8_lossy(&ran.stdout);
        assert!(out.contains("1 passed"), "{name}: the child ran: {out}");
    }
}
