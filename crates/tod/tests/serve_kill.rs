#![cfg(target_os = "linux")]

#[path = "../../tod-intake-spool/tests/support/kill.rs"]
mod kill;
#[path = "service/support.rs"]
mod support;

use std::io::{BufRead, BufReader};
use std::os::unix::process::ExitStatusExt;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, PoisonError};

use tod::serve::health::Status;
use tod::serve::layout::Layout;
use tod::serve::run::{Stepped, Woke};
use tod::serve::stop::Stop;
use tod_core::ports::record_store::RecordKind;
use tod_kernel::{EndCause, PassKind};

use kill::{Child, Tally};
use support::{Case, START, StoreClock};

const TEST: &str = "child";

const SETUP: [&str; 11] = [
    "health written",
    "starting",
    "staging",
    "sink",
    "stores",
    "spool",
    "blob put",
    "registered",
    "dropped",
    "renamed",
    "healthy written",
];

fn point(stop: &Stop<'_>) -> Option<&'static str> {
    match stop {
        Stop::Staging(_) => Some("staging"),
        Stop::Sink => Some("sink"),
        Stop::Stores => Some("stores"),
        Stop::Spool => Some("spool"),
        Stop::BlobPut => Some("blob put"),
        Stop::Registered => Some("registered"),
        Stop::Dropped(_) => Some("dropped"),
        Stop::Renamed => Some("renamed"),
        Stop::Cleared => None,
        Stop::Written(Status::Starting) => Some("health written"),
        Stop::Written(Status::Healthy) => Some("healthy written"),
        Stop::Written(Status::Unhealthy(_)) => None,
        Stop::Starting => Some("starting"),
        Stop::Stepped(Stepped::Passed(pass)) => match pass.did {
            PassKind::Claimed => Some("claimed"),
            PassKind::Ended(EndCause::Finished) => Some("finished"),
            PassKind::Idle
            | PassKind::Started
            | PassKind::Quiet
            | PassKind::Relayed(_)
            | PassKind::Ended(_) => None,
        },
        Stop::Stepped(Stepped::Paused(_) | Stepped::Unread) => None,
    }
}

/// The role `kill <point>` reports `at <point>` at that stop point and blocks there; the role `term` blocks
/// after its first wait appends one arrival and reports `at appended`.
#[test]
fn child() {
    let Some(role) = kill::role() else {
        return;
    };
    let root = kill::dir();
    let target = role.strip_prefix("kill ").unwrap_or("appended").to_owned();
    let wanted = target.clone();
    let stops = support::stops(move |stop| {
        if point(&stop) == Some(wanted.as_str()) {
            kill::report(&format!("at {wanted}"));
            kill::block();
        }
    });
    let layout = Layout::new(&root);
    let mut appended = false;
    let wait = Box::new(move |_| {
        assert!(!appended, "the child waited again before its point");
        appended = true;
        support::append(&layout, &["a"]);
        if target == "appended" {
            kill::report("at appended");
            kill::block();
        }
        Woke::Again
    });
    let clock = StoreClock::at(START);
    let status = tod::serve::entry(support::line(), &root, support::host(&clock, wait, stops));
    panic!("the child's entry returned {status} before its point");
}

/// A start through the entry that passes to idle; where `append` holds, its first wait appends one arrival.
fn successor(case: &Case, clock: &StoreClock, append: bool) -> u8 {
    let layout = case.layout();
    let mut appended = !append;
    let wait = Box::new(move |_| {
        if appended {
            return Woke::Done;
        }
        appended = true;
        support::append(&layout, &["a"]);
        Woke::Again
    });
    let host = support::host(clock, wait, support::no_stops());
    tod::serve::entry(support::line(), case.root(), host)
}

fn killed_at(case: &Case, point: &str) {
    let child = Child::spawn(TEST, &format!("kill {point}"), kill::seed(), case.root());
    assert_eq!(child.line(point), format!("at {point}"));
    child.kill(point);
}

fn recovered(case: &Case, clock: &StoreClock) {
    assert_eq!(support::status(&case.layout()).0, "healthy");
    support::delivered(&case.layout(), clock, &["a"]);
    let records = support::open_records(&case.layout(), clock);
    for kind in [RecordKind::Operation, RecordKind::Wait, RecordKind::Spend] {
        assert_eq!(support::rows(&records, kind).len(), 0, "{kind:?}");
    }
    drop(records);
    let sink = case.layout().data().join(tod::serve::layout::SINK);
    assert_eq!(
        std::fs::read(sink).expect("the sink reads"),
        b"",
        "the sink holds no line"
    );
}

fn left(case: &Case) -> Option<String> {
    match std::fs::symlink_metadata(case.layout().health()) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        _ => Some(support::status(&case.layout()).0),
    }
}

#[test]
fn a_first_start_passes_each_planned_stop_point_of_the_set_up_in_order() {
    let case = Case::new("serve-kill-census");
    let passed = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&passed);
    let stops = support::stops(move |stop| {
        if let (Some(name), false) = (point(&stop), matches!(stop, Stop::Stepped(_))) {
            seen.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(name);
        }
    });
    let clock = StoreClock::at(START);
    let host = support::host(&clock, support::done_at_first_wait(), stops);
    assert_eq!(tod::serve::entry(support::line(), case.root(), host), 0);
    let passed = passed
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    assert_eq!(passed, SETUP);
    case.finish();
}

#[test]
fn a_kill_at_each_stop_point_of_a_first_start_is_followed_by_a_start_that_reads_healthy() {
    let mut tally = Tally {
        planned: SETUP.len(),
        ..Tally::default()
    };
    for point in SETUP {
        let case = Case::new("serve-kill-setup");
        killed_at(&case, point);
        tally.reached += 1;
        tally.killed += 1;
        let expected = match point {
            "health written" => None,
            _ => Some("starting".to_owned()),
        };
        assert_eq!(left(&case), expected, "the file a kill at {point} leaves");
        let clock = StoreClock::at(START);
        assert_eq!(successor(&case, &clock, true), 0, "{point}");
        recovered(&case, &clock);
        tally.checked += 1;
        case.finish();
    }
    tally.close();
}

#[test]
fn a_kill_behind_the_append_and_behind_the_finishing_pass_recovers() {
    for point in ["appended", "finished"] {
        let case = Case::new("serve-kill-loop");
        killed_at(&case, point);
        let clock = StoreClock::at(START);
        assert_eq!(successor(&case, &clock, false), 0, "{point}");
        recovered(&case, &clock);
        case.finish();
    }
}

#[test]
fn behind_a_claim_the_successor_is_granted_once_the_store_clock_passes_the_dead_lease() {
    let case = Case::new("serve-kill-claim");
    killed_at(&case, "claimed");
    let clock = StoreClock::at(START + 1);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (log, layout, at) = (Arc::clone(&seen), case.layout(), clock.clone());
    let stops = support::stops(move |stop| {
        if let Stop::Stepped(stepped) = stop {
            let records = support::open_records(&layout, &at);
            let mut tasks = support::tasks(&records);
            assert_eq!(tasks.len(), 1, "{tasks:?}");
            let task = tasks.remove(0);
            let claimed = matches!(stepped, Stepped::Passed(pass) if pass.did == PassKind::Claimed);
            let idle = support::idle(stepped);
            log.lock().unwrap_or_else(PoisonError::into_inner).push((
                idle,
                claimed,
                task.grants_since_step,
                task.lease_holder,
            ));
        }
    });
    let advanced = clock.clone();
    let mut moved = false;
    let wait = Box::new(move |_| {
        if moved {
            return Woke::Done;
        }
        moved = true;
        advanced.advance(tod_core::verbs::LEASE_TERM_MS + 1);
        Woke::Again
    });
    let host = support::host(&clock, wait, stops);
    assert_eq!(tod::serve::entry(support::line(), case.root(), host), 0);
    let seen = seen.lock().unwrap_or_else(PoisonError::into_inner).clone();
    let (idle, claimed, count, holder) = seen[0];
    assert!(
        idle && !claimed && count == 1,
        "an idle pass inside the lease: {seen:?}"
    );
    let holder = holder.expect("the killed holder's lease");
    let granted = seen
        .iter()
        .find(|(_, claimed, ..)| *claimed)
        .expect("the successor's claim");
    assert_eq!(granted.2, 2, "{seen:?}");
    assert!(
        granted.3.is_some_and(|next| next != holder),
        "a new holder: {seen:?}"
    );
    recovered(&case, &clock);
    case.finish();
}

struct Term {
    process: std::process::Child,
    reaped: bool,
}

impl Term {
    fn status(&mut self, ended: &Receiver<()>) -> ExitStatus {
        if let Err(std::sync::mpsc::RecvTimeoutError::Timeout) =
            ended.recv_timeout(support::DEADLINE)
        {
            panic!("the child's pipe ended in time");
        }
        let status = self.process.wait().expect("the child is reaped");
        self.reaped = true;
        status
    }
}

impl Drop for Term {
    fn drop(&mut self) {
        if !self.reaped {
            let _ = self.process.kill();
            let _ = self.process.wait();
        }
    }
}

#[test]
fn the_stop_signal_ends_the_child_by_its_default_action_and_the_next_start_recovers() {
    let case = Case::new("serve-kill-term");
    let exe = std::env::current_exe().expect("the test binary's path");
    let mut process = Command::new(exe)
        .args([TEST, "--exact", "--nocapture", "--test-threads=1"])
        .env("TOD_KILL_ROLE", "term")
        .env("TOD_KILL_DIR", case.root())
        .env("TOD_KILL_PARENT", std::process::id().to_string())
        .env("TOD_SEED", "0")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("start a child");
    let (stdin, out) = (process.stdin.take(), process.stdout.take());
    let pid = process.id();
    let mut term = Term {
        process,
        reaped: false,
    };
    let (send, lines) = std::sync::mpsc::channel();
    let (eof, ended) = std::sync::mpsc::channel::<()>();
    let reader = std::thread::spawn(move || {
        let mut lines = BufReader::new(out.expect("the child's pipe"))
            .lines()
            .map(|line| line.expect("a line"));
        let _ = send.send(lines.find(|line| line.starts_with("@tod-kill ")));
        lines.for_each(drop);
        drop(eof);
    });
    let line = lines
        .recv_timeout(kill::DEADLINE)
        .expect("the child's line in time");
    assert_eq!(line.as_deref(), Some("@tod-kill at appended"));
    assert!(support::signal(pid, support::SIGTERM), "the signal is sent");
    drop(stdin);
    let status = term.status(&ended);
    reader.join().expect("the pipe's reader ends");
    assert_eq!(status.signal(), Some(support::SIGTERM), "{status}");
    let clock = StoreClock::at(START);
    assert_eq!(successor(&case, &clock, false), 0);
    recovered(&case, &clock);
    case.finish();
}
