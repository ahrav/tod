#![cfg(unix)]

use std::io::ErrorKind;
use std::process::Command;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use tod_host_os::signals::on_stop;

const CASE: &str = "each_stop_signal_sets_the_flag_and_wakes_once_and_ends_no_process";
const CHILD: &str = "signals-child";
const HANG: Duration = Duration::from_secs(60);
const SIGNALS: [(i32, &str); 2] = [(15, "SIGTERM"), (2, "SIGINT")];

unsafe extern "C" {
    safe fn raise(signal: i32) -> i32;
}

fn action(signal: i32) -> (bool, [i32; 2]) {
    let mut action = std::mem::MaybeUninit::<libc::sigaction>::uninit();
    // SAFETY: `libc::sigaction` accepts a null pointer for the new action, and `action` has room for one
    // `libc::sigaction` value.
    let read = unsafe { libc::sigaction(signal, std::ptr::null(), action.as_mut_ptr()) };
    assert_eq!(read, 0, "the registered action reads");
    // SAFETY: `libc::sigaction` returned 0, so it wrote the current action to `action`.
    let action = unsafe { action.assume_init() };
    // SAFETY: `libc::sigaction` initialized `action.sa_mask`, and `action` outlives each `libc::sigismember` call.
    let masked = SIGNALS.map(|(held, _)| unsafe { libc::sigismember(&action.sa_mask, held) });
    (action.sa_flags & libc::SA_RESTART != 0, masked)
}

fn child(signal: i32) {
    let (_running, ended) = mpsc::channel::<()>();
    std::thread::spawn(move || {
        if ended.recv_timeout(3 * HANG) == Err(RecvTimeoutError::Timeout) {
            std::process::exit(1);
        }
    });
    let (wake, woken) = mpsc::channel();
    let stopped = on_stop(move || wake.send(()).expect("the case waits")).expect("the handler");
    assert!(!stopped(), "ahead of the signal");
    for (signal, name) in SIGNALS {
        assert_eq!(
            action(signal),
            (true, [0, 0]),
            "SA_RESTART and an empty mask: {name}"
        );
    }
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
    let again = on_stop(|| {}).map(drop).map_err(|error| error.kind());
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
