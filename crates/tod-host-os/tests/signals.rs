#![cfg(unix)]

use std::io::ErrorKind;
use std::process::Command;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::Duration;

use tod_host_os::signals::on_stop;

const CASE: &str = "each_stop_signal_sets_the_flag_and_wakes_once_and_ends_no_process";
const CHILD: &str = "signals-child";
const HANG: Duration = Duration::from_secs(60);
const SIGNALS: [(i32, &str); 2] = [(15, "SIGTERM"), (2, "SIGINT")];

unsafe extern "C" {
    safe fn raise(signal: i32) -> i32;
}

fn action(signal: i32) -> (bool, Vec<i32>) {
    // SAFETY: Each field of `libc::sigaction` is an integer, a signal set or an optional function pointer, and all
    // bits zero is a valid value of each.
    let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
    // SAFETY: `libc::sigaction` accepts a null pointer for the new action, and `action` is valid for writing.
    let read = unsafe { libc::sigaction(signal, std::ptr::null(), &raw mut action) };
    assert_eq!(read, 0, "the registered action reads");
    let named = libc::SA_RESTART
        | libc::SA_SIGINFO
        | libc::SA_NODEFER
        | libc::SA_RESETHAND
        | libc::SA_ONSTACK
        | libc::SA_NOCLDSTOP
        | libc::SA_NOCLDWAIT;
    let masked = (1..=128).filter(|held| {
        // SAFETY: `action.sa_mask` is initialized, and `action` outlives each `libc::sigismember` call.
        unsafe { libc::sigismember(&raw const action.sa_mask, *held) == 1 }
    });
    (
        action.sa_flags & named == libc::SA_RESTART,
        masked.collect(),
    )
}

fn guard() -> mpsc::Sender<()> {
    let (running, ended) = mpsc::channel::<()>();
    std::thread::spawn(move || {
        if ended.recv_timeout(3 * HANG) == Err(RecvTimeoutError::Timeout) {
            std::process::exit(1);
        }
    });
    running
}

fn set_up() -> (fn() -> bool, Receiver<()>) {
    let (wake, woken) = mpsc::channel();
    let stopped = on_stop(move || wake.send(()).expect("the case waits")).expect("the handler");
    assert!(!stopped(), "ahead of the signal");
    (stopped, woken)
}

fn child(signal: i32) {
    let _running = guard();
    let (stopped, woken) = set_up();
    for (signal, name) in SIGNALS {
        assert_eq!(
            action(signal),
            (true, vec![]),
            "SA_RESTART alone and an empty mask: {name}"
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

fn role() -> Option<String> {
    std::env::args().skip_while(|arg| arg != CHILD).nth(1)
}

fn reran(case: &str, role: &str) {
    let ran = Command::new(std::env::current_exe().expect("the test binary"))
        .args(["--exact", case, "--nocapture", "--test-threads=1", CHILD])
        .arg(role)
        .output()
        .expect("the child runs");
    assert_eq!(ran.status.code(), Some(0), "{role}: {ran:?}");
    let out = String::from_utf8_lossy(&ran.stdout);
    assert!(out.contains("1 passed"), "{role}: the child ran: {out}");
}

#[test]
fn each_stop_signal_sets_the_flag_and_wakes_once_and_ends_no_process() {
    if let Some(signal) = role() {
        child(signal.parse().expect("a signal's number"));
        return;
    }
    for (signal, _) in SIGNALS {
        reran(CASE, &signal.to_string());
    }
}

#[cfg(target_os = "linux")]
mod the_pipe {
    use super::*;
    use std::collections::BTreeSet;
    use std::fs::{self, File};
    use std::io::{Read, Write};
    use std::os::unix::fs::OpenOptionsExt;
    use std::path::{Path, PathBuf};

    fn pipes() -> BTreeSet<PathBuf> {
        let table = fs::read_dir("/proc/self/fd").expect("the descriptor table");
        let paths = table.map(|entry| entry.expect("an entry").path());
        paths
            .filter(|path| {
                let target = fs::read_link(path);
                target.is_ok_and(|target| target.to_string_lossy().starts_with("pipe:"))
            })
            .collect()
    }

    fn mode(end: &Path) -> i32 {
        let info = end.to_string_lossy().replace("/fd/", "/fdinfo/");
        let info = fs::read_to_string(info).expect("the descriptor's flags");
        let flags = info.lines().find_map(|line| line.strip_prefix("flags:"));
        let flags = flags.and_then(|flags| i32::from_str_radix(flags.trim(), 8).ok());
        flags.expect("the flags") & libc::O_ACCMODE
    }

    fn ends(before: &BTreeSet<PathBuf>) -> [PathBuf; 2] {
        let now = pipes();
        let made = now.difference(before).map(|end| (mode(end), end.clone()));
        let made: BTreeSet<(i32, PathBuf)> = made.collect();
        let mut ends = made.iter();
        match [ends.next(), ends.next(), ends.next()] {
            [
                Some((libc::O_RDONLY, read)),
                Some((libc::O_WRONLY, write)),
                None,
            ] => [read.clone(), write.clone()],
            _ => panic!("one read end and one write end, each by its access mode: {made:?}"),
        }
    }

    #[test]
    fn a_later_signal_writes_no_byte() {
        const CASE: &str = "the_pipe::a_later_signal_writes_no_byte";
        if role().is_none() {
            return reran(CASE, "bytes");
        }
        let (_running, before) = (guard(), pipes());
        let (_, woken) = set_up();
        let [read, _] = ends(&before);
        let mut kept = File::options();
        let kept = kept.read(true).custom_flags(libc::O_NONBLOCK).open(read);
        let mut kept = kept.expect("the read end opens again");
        assert_eq!(raise(SIGNALS[0].0), 0, "the signal is sent");
        assert_eq!(woken.recv_timeout(HANG), Ok(()), "the thread took the byte");
        for (signal, name) in SIGNALS {
            assert_eq!(raise(signal), 0, "{name} is sent again");
        }
        let left = kept.read(&mut [0; 8]).map_err(|error| error.kind());
        assert_eq!(left, Err(ErrorKind::WouldBlock), "the pipe is empty");
    }

    #[test]
    fn a_write_that_fails_in_the_handler_leaves_the_thread_s_errno() {
        const CASE: &str = "the_pipe::a_write_that_fails_in_the_handler_leaves_the_thread_s_errno";
        if role().is_none() {
            return reran(CASE, "errno");
        }
        let (_running, before) = (guard(), pipes());
        let (stopped, woken) = set_up();
        let [read, write] = ends(&before);
        let taken = File::options().write(true).open(&write);
        let mut taken = taken.expect("the write end opens again");
        taken.write_all(&[0]).expect("the thread's byte");
        assert_eq!(woken.recv_timeout(HANG), Ok(()), "the thread took the byte");
        while pipes().contains(&read) {
            std::thread::yield_now();
        }
        let refused = taken.write(&[0]).map_err(|error| error.kind());
        assert_eq!(refused, Err(ErrorKind::BrokenPipe), "no reader is left");
        // SAFETY: `libc::__errno_location` returns a pointer to the calling thread's `errno`, valid for the thread's
        // life.
        let errno = unsafe { libc::__errno_location() };
        // SAFETY: `errno` points to the `errno` of this thread.
        unsafe { errno.write(libc::E2BIG) };
        let sent = raise(SIGNALS[0].0);
        // SAFETY: `errno` points to the `errno` of this thread, on which `raise` ran the handler.
        let left = unsafe { errno.read() };
        assert_eq!(sent, 0, "the signal is sent");
        assert_eq!(left, libc::E2BIG, "the handler keeps errno");
        assert!(stopped(), "the handler set the flag");
    }
}
