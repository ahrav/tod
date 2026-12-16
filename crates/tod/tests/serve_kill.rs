#![cfg(target_os = "linux")]

#[path = "../../tod-intake-spool/tests/support/kill.rs"]
mod kill;
#[path = "service/support.rs"]
mod support;

use std::io::{BufRead, BufReader};
use std::os::unix::process::ExitStatusExt;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};

use tod::serve::health::{Reason, Status};
use tod::serve::run::{Stepped, Woke};
use tod::serve::stop::Stop;
use tod_core::records::{Task, WorkerId};
use tod_kernel::{EndCause, PassKind};

use kill::{Child, Tally};
use support::{Case, START, StoreClock};

const TEST: &str = "child";

const SETUP: [&str; 11] = [
    "staging",
    "sink",
    "stores",
    "spool",
    "blob put",
    "registered",
    "dropped",
    "renamed",
    "health written",
    "starting",
    "gate written",
];

fn point(stop: &Stop<'_>) -> Option<&'static str> {
    Some(match stop {
        Stop::Staging(_) => "staging",
        Stop::Sink => "sink",
        Stop::Stores => "stores",
        Stop::Spool => "spool",
        Stop::BlobPut => "blob put",
        Stop::Registered => "registered",
        Stop::Dropped(_) => "dropped",
        Stop::Renamed => "renamed",
        Stop::Written(Status::Starting) => "health written",
        Stop::Written(Status::Unhealthy(Reason::Gate)) => "gate written",
        Stop::Starting => "starting",
        Stop::Stepped(Stepped::Passed(pass)) if pass.did == PassKind::Claimed => "claimed",
        Stop::Stepped(Stepped::Passed(pass)) if pass.did == PassKind::Ended(EndCause::Finished) => {
            "finished"
        }
        _ => return None,
    })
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
    let layout = support::Case::at(root.clone()).layout();
    let wait = Box::new(move |_| {
        support::append(&layout, &["a"]);
        if target == "appended" {
            kill::report("at appended");
            kill::block();
        }
        Woke::Again
    });
    let clock = StoreClock::at(START);
    let host = support::host(&clock, wait, stops);
    let status = tod::serve::entry(support::line(), &root, host, support::read_tls());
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
    tod::serve::entry(support::line(), case.root(), host, support::tls())
}

fn killed_at(case: &Case, point: &str) {
    let mut child = Child::spawn(TEST, &format!("kill {point}"), kill::seed(), case.root());
    child.feed(support::keys().text().as_bytes());
    assert_eq!(child.line(point), format!("at {point}"));
    child.kill(point);
}

fn recovered(case: &Case, clock: &StoreClock) {
    let gate = serde_json::Value::String("gate".to_owned());
    assert_eq!(
        support::status(&case.layout()),
        ("unhealthy".to_owned(), gate)
    );
    let records = support::open_records(&case.layout(), clock);
    support::ended(&records, 1);
    drop(records);
}

#[test]
fn a_kill_at_each_stop_point_of_a_first_start_is_followed_by_a_start_that_settles() {
    let mut tally = Tally::default();
    for point in SETUP {
        tally.planned += 1;
        let case = Case::new("serve-kill-setup");
        killed_at(&case, point);
        tally.reached += 1;
        tally.killed += 1;
        let left = std::fs::read_to_string(&case.layout().health).ok();
        let read = left.as_deref().map(|_| support::status(&case.layout()).0);
        let expected = match point {
            "health written" => None,
            _ => Some("starting".to_owned()),
        };
        assert_eq!(read, expected, "the file a kill at {point} leaves");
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

fn task(case: &Case, clock: &StoreClock) -> Task {
    let records = support::open_records(&case.layout(), clock);
    let mut tasks = support::tasks(&records);
    assert_eq!(tasks.len(), 1, "{tasks:?}");
    tasks.remove(0)
}

#[test]
fn behind_a_claim_the_successor_is_granted_once_the_store_clock_passes_the_dead_lease() {
    let case = Case::new("serve-kill-claim");
    killed_at(&case, "claimed");
    let clock = StoreClock::at(START + 1);
    let first = task(&case, &clock);
    let holder: WorkerId = first.lease_holder.expect("the killed holder's lease");
    assert_eq!(first.grants_since_step, 1);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (log, layout, at) = (Arc::clone(&seen), case.layout(), clock.clone());
    let stops = support::stops(move |stop| {
        if let Stop::Stepped(stepped) = stop {
            let records = support::open_records(&layout, &at);
            let task = support::tasks(&records).remove(0);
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
    assert_eq!(
        tod::serve::entry(support::line(), case.root(), host, support::tls()),
        0
    );
    let seen = seen.lock().unwrap_or_else(PoisonError::into_inner).clone();
    assert_eq!(
        seen[0],
        (true, false, 1, Some(holder)),
        "an idle pass inside the lease: {seen:?}"
    );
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

unsafe extern "C" {
    /// POSIX `kill`: sends `signal` to the process `pid`.
    safe fn kill(pid: i32, signal: i32) -> i32;
}

const SIGTERM: i32 = 15;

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
    let keys = support::keys().text();
    let stdin = process.stdin.as_mut().expect("the child's input");
    std::io::Write::write_all(stdin, keys.as_bytes()).expect("the child's key and chain");
    let out = process.stdout.take().expect("the child's pipe");
    let (send, lines) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || {
        let mut lines = BufReader::new(out)
            .lines()
            .map(|line| line.expect("a line"));
        let _ = send.send(lines.find(|line| line.starts_with("@tod-kill ")));
        lines.for_each(drop);
    });
    let line = lines
        .recv_timeout(kill::DEADLINE)
        .expect("the child's line in time");
    assert_eq!(line.as_deref(), Some("@tod-kill at appended"));
    let pid = i32::try_from(process.id()).expect("a process id");
    assert_eq!(kill(pid, SIGTERM), 0, "the signal is sent");
    drop(process.stdin.take());
    let status = process.wait().expect("the child ends");
    reader.join().expect("the pipe's reader ends");
    assert_eq!(status.signal(), Some(SIGTERM), "{status}");
    let clock = StoreClock::at(START);
    assert_eq!(successor(&case, &clock, false), 0);
    recovered(&case, &clock);
    case.finish();
}
