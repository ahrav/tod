#![cfg(target_os = "linux")]

#[path = "../../tod-intake-spool/tests/support/kill.rs"]
mod kill;
#[path = "service/support.rs"]
mod support;

use std::os::unix::process::ExitStatusExt;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};

use tod::serve::health::Status;
use tod::serve::layout::Layout;
use tod::serve::run::{Stepped, Woke};
use tod::serve::stop::Stop;
use tod_core::ports::record_store::{Record, RecordKind};
use tod_core::records::PayloadRef;
use tod_kernel::{EndCause, PassKind};

use kill::Tally;
use support::{Case, START, StoreClock};

const TEST: &str = "child";
const TOKEN: &str = "@tod-kill ";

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
        Stop::Cleared | Stop::Appended => None,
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
    let layout = Layout::new(&root).expect("the case root resolves");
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
    let host = support::host(&clock, wait, stops);
    let (references, client) = support::given();
    let status = tod::serve::entry(
        support::line(),
        &root,
        host,
        references,
        &client,
        Default::default(),
    );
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
    support::entry(support::line(), case.root(), host)
}

fn started(case: &Case, role: &str) -> (support::Child, support::StandIn) {
    let exe = std::env::current_exe().expect("the test binary's path");
    let mut command = Command::new(exe);
    command
        .args([TEST, "--exact", "--nocapture", "--test-threads=1"])
        .env("TOD_KILL_ROLE", role)
        .env("TOD_KILL_DIR", case.root())
        .env("TOD_KILL_PARENT", std::process::id().to_string())
        .env("TOD_SEED", kill::seed().to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let stand_in = support::StandIn::serving(&support::keys());
    support::give(&mut command, &stand_in, &support::references());
    (support::Child::start(command, role), stand_in)
}

fn reports(out: &[u8]) -> Vec<String> {
    let out = String::from_utf8_lossy(out);
    let lines = out.lines().filter(|line| line.starts_with(TOKEN));
    lines.map(str::to_owned).collect()
}

fn killed_at(case: &Case, point: &str) {
    let (mut child, _stand_in) = started(case, &format!("kill {point}"));
    let report = format!("{TOKEN}at {point}");
    assert_eq!(child.line(support::OUT, TOKEN), report);
    let ran = child.kill();
    let signal = ran.status.signal();
    assert_eq!(signal, Some(9), "SIGKILL ended the child at {point}");
    assert_eq!(reports(&ran.stdout), [report], "one report by {point}");
}

fn recovered(case: &Case, clock: &StoreClock) {
    assert_eq!(support::status(&case.layout()), support::healthy());
    support::delivered(&case.layout(), clock, &["a"]);
    let records = support::open_records(&case.layout(), clock);
    for kind in [
        RecordKind::Operation,
        RecordKind::Wait,
        RecordKind::Spend,
        RecordKind::Subject,
        RecordKind::Link,
        RecordKind::Claim,
    ] {
        assert_eq!(support::rows(&records, kind).len(), 0, "{kind:?}");
    }
    let connections = support::rows(&records, RecordKind::Connection).len();
    assert_eq!(connections, 2, "the two admitted connections");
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

/// `Cut` holds the names under `var/tod` with the staging directory as `setup`, the names in the staging
/// directory or in `data`, the compartment file count, and `Some(scope row count)` when `records` exists
/// (`None` otherwise).
type Cut = (Vec<String>, Vec<String>, usize, Option<usize>);

fn cut(case: &Case, clock: &StoreClock) -> Cut {
    let tod = case.layout().tod().to_path_buf();
    let names = |dir: &std::path::Path| -> Vec<String> {
        let listed = support::listing(dir).into_iter();
        listed.map(|(name, _)| name).collect()
    };
    let (mut inner, mut compartments, mut scopes) = (Vec::new(), 0, None);
    let mut under = Vec::new();
    for name in names(&tod) {
        let built = name.starts_with("setup-") || name == "data";
        if built {
            let dir = tod.join(&name);
            inner = names(&dir);
            if inner.iter().any(|part| part == "blobs") {
                let files = names(&dir.join("blobs")).into_iter();
                compartments = files
                    .filter(|file| file.len() == 35 && file.ends_with(".db"))
                    .count();
            }
            if inner.iter().any(|part| part == "records") {
                let records =
                    tod_store_sqlite::SqliteStore::open(&dir.join("records"), clock.host());
                let records = records.expect("the cut's record store opens");
                scopes = Some(support::rows(&records, RecordKind::Scope).len());
            }
        }
        let staged = name.starts_with("setup-");
        under.push(if staged { "setup".to_owned() } else { name });
    }
    (under, inner, compartments, scopes)
}

fn cut_at(point: &str) -> Cut {
    let owned = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();
    let four = ["blobs", "records", "sink.jsonl", "spool"];
    let staged = ["health.json", "setup"];
    match point {
        "health written" => (owned(&["health.json.new"]), owned(&[]), 0, None),
        "starting" => (owned(&["health.json"]), owned(&[]), 0, None),
        "staging" => (owned(&staged), owned(&[]), 0, None),
        "sink" => (owned(&staged), owned(&["sink.jsonl"]), 0, None),
        "stores" => (owned(&staged), owned(&four[..3]), 0, Some(0)),
        "spool" => (owned(&staged), owned(&four), 0, Some(0)),
        "blob put" => (owned(&staged), owned(&four), 1, Some(0)),
        "registered" | "dropped" => (owned(&staged), owned(&four), 1, Some(1)),
        "renamed" => (owned(&["data", "health.json"]), owned(&four), 1, Some(1)),
        "healthy written" => {
            let under = ["client", "data", "health.json", "health.json.new"];
            (owned(&under), owned(&four), 1, Some(1))
        }
        other => panic!("{other} is no stop point of the set-up"),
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
    assert_eq!(support::entry(support::line(), case.root(), host), 0);
    let passed = passed
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    assert_eq!(passed, SETUP);
    case.finish();
}

#[test]
fn a_kill_at_each_stop_point_of_a_first_start_is_followed_by_a_start_that_settles() {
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
        assert_eq!(
            cut(&case, &clock),
            cut_at(point),
            "the state a kill at {point} leaves"
        );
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
        let records = support::open_records(&case.layout(), &clock);
        let (events, tasks) = (support::events(&records), support::tasks(&records));
        drop(records);
        if point == "appended" {
            assert_eq!((events.len(), tasks.len()), (0, 0), "{point}: no work yet");
        } else {
            let handled = events.iter().map(|event| event.status).collect::<Vec<_>>();
            let done = tasks.iter().map(|task| task.state).collect::<Vec<_>>();
            assert_eq!(
                (handled, done),
                (
                    vec![tod_core::records::EventStatus::Handled],
                    vec![tod_core::records::TaskState::Done]
                ),
                "{point}: the killed child's own finished work"
            );
        }
        assert_eq!(successor(&case, &clock, false), 0, "{point}");
        recovered(&case, &clock);
        case.finish();
    }
}

#[test]
fn the_word_check_passes_a_root_killed_at_a_claim_and_at_a_finished_pass() {
    for point in ["claimed", "finished"] {
        let case = Case::new("serve-kill-check");
        killed_at(&case, point);
        let data = case.layout().data().to_path_buf();
        let files = || {
            let mut files = Vec::new();
            support::files_under(&data, &mut files);
            files.sort();
            let read = |file: std::path::PathBuf| {
                let bytes = std::fs::read(&file).expect("a file of the killed root");
                (file, bytes)
            };
            files.into_iter().map(read).collect::<Vec<_>>()
        };
        let left = files();
        for part in ["records", "blobs"] {
            let logged = left.iter().any(|(file, bytes)| {
                let log = file.to_string_lossy().ends_with(".db-wal");
                log && file.starts_with(data.join(part)) && bytes.len() > 32
            });
            assert!(logged, "{point}: frames in a log of {part}");
        }
        let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
        command.arg("check").arg(&data).stdin(Stdio::null());
        let ran = support::ran(command, "check");
        let line = String::from_utf8_lossy(&ran.stdout);
        assert_eq!(ran.status.code(), Some(0), "{point}: {ran:?}");
        assert!(line.starts_with("check records=whole "), "{point}: {line}");
        let held = " lineless=0 shared=0 operations_unheld=0 traces_unheld=0 tasks_undecoded=0 pending_undecoded=0\n";
        assert!(line.ends_with(held), "{point}: {line}");
        assert!(files() == left, "{point}: the word moved a byte");
        let clock = StoreClock::at(START);
        let records = support::open_records(&case.layout(), &clock);
        let entries = support::rows(&records, RecordKind::TraceEntry);
        let names_bytes = |row: &Record| match row {
            Record::TraceEntry(entry) => matches!(entry.payload_ref, PayloadRef::Stored(_)),
            _ => false,
        };
        let some = entries.iter().any(names_bytes);
        assert!(some, "{point}: an entry of the run that names stored bytes");
        drop(records);
        case.finish();
    }
}

#[test]
fn behind_a_claim_the_successor_is_granted_once_the_store_clock_passes_the_dead_lease() {
    let case = Case::new("serve-kill-claim");
    killed_at(&case, "claimed");
    let clock = StoreClock::at(START + 1);
    let [dead] = support::tasks(&support::open_records(&case.layout(), &clock))
        .try_into()
        .expect("one task after the kill");
    let holder = dead.lease_holder.expect("the killed holder's lease");
    let expiry = dead
        .lease_expires_at
        .expect("the lease's expiry")
        .as_millis();
    assert!(clock.now() < expiry);
    assert_eq!(dead.grants_since_step, 1);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (log, layout, at) = (Arc::clone(&seen), case.layout(), clock.clone());
    let stops = support::stops(move |stop| {
        if let Stop::Stepped(stepped) = stop {
            let records = support::open_records(&layout, &at);
            let mut tasks = support::tasks(&records);
            assert_eq!(tasks.len(), 1, "{tasks:?}");
            let task = tasks.remove(0);
            let Stepped::Passed(pass) = stepped else {
                panic!("expected a worker pass, got {stepped:?}");
            };
            log.lock().unwrap_or_else(PoisonError::into_inner).push((
                at.now(),
                pass.did.clone(),
                task,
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
    assert_eq!(support::entry(support::line(), case.root(), host), 0);
    let seen = seen.lock().unwrap_or_else(PoisonError::into_inner).clone();
    let first = seen.first().expect("a pass inside the lease");
    assert_eq!(first, &(START + 1, PassKind::Idle, dead.clone()));
    let (time, kind, granted) = seen.get(1).expect("a pass after the clock advances");
    assert!(*time > expiry);
    assert_eq!(kind, &PassKind::Claimed);
    assert_eq!(granted.id, dead.id);
    assert_eq!(granted.grants_since_step, 2);
    assert!(
        granted.lease_holder.is_some_and(|next| next != holder),
        "a new holder: {seen:?}"
    );
    recovered(&case, &clock);
    case.finish();
}

#[test]
fn sigterm_ends_a_child_with_no_stop_handler_and_the_next_start_recovers() {
    let case = Case::new("serve-kill-term");
    let (mut child, _stand_in) = started(&case, "term");
    let line = child.line(support::OUT, TOKEN);
    assert_eq!(line, "@tod-kill at appended");
    assert_eq!(
        support::status(&case.layout()),
        support::healthy(),
        "the child's own line ahead of the signal"
    );
    assert!(child.signal(support::SIGTERM), "the signal is sent");
    child.close_input();
    let ran = child.ended();
    let status = ran.status;
    assert_eq!(status.signal(), Some(support::SIGTERM), "{status}");
    let out = String::from_utf8_lossy(&ran.stdout);
    let announced: Vec<&str> = out.lines().filter(|line| line.contains("serve")).collect();
    let address = announced.iter().find_map(|line| support::started(line));
    let address = address.expect("the start line's address");
    let whole = format!("test child ... {} {address}", tod::serve::STARTED);
    assert_eq!(announced, [whole.as_str()], "the child's start line: {out}");
    let clock = StoreClock::at(START);
    assert_eq!(successor(&case, &clock, false), 0);
    recovered(&case, &clock);
    case.finish();
}
