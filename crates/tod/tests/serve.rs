//! These tests exercise `tod::serve::entry` with real adapters. Each case controls the store clock, the wait and
//! the stop points.

#[path = "service/parent_arms.rs"]
mod parent_arms;
mod service;
#[path = "service/support.rs"]
mod support;
#[path = "service/unheld.rs"]
mod unheld;

use std::ffi::OsString;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use tod::serve::health::Status;
use tod::serve::run::{Stepped, Woke};
use tod::serve::stop::Stop;
use tod_kernel::{EndCause, PassKind};

use support::{Case, LINE, Log, START, Seen, StoreClock};

/// The keys that the child role `fed` appends at its first waits, one group a wait.
const FED: [&[&str]; 4] = [&["a", "b", "c"], &["d", "e", "f"], &["g", "h", "i"], &["j"]];

fn start(case: &Case) -> u8 {
    let clock = StoreClock::at(START);
    let host = support::host(&clock, support::done_at_first_wait(), support::no_stops());
    support::entry(support::line(), case.root(), host)
}

#[test]
fn a_rejected_agent_leaves_the_stop_signals_available() {
    let case = Case::new("serve-rejected-agent");
    let mut names = tod::serve::agent::Names::default();
    names[0] = Some(OsString::from("relative"));
    let status = tod::serve::start(support::line(), case.root(), Default::default(), names);
    assert_eq!(status, 1);
    assert!(!case.layout().tod().exists());
    tod::serve::Host::system().expect("the stop signals remain available after rejection");
    case.finish();
}

fn stderr(ran: &support::Ran) -> String {
    String::from_utf8_lossy(&ran.stderr).into_owned()
}

fn user(case: &Case) -> u32 {
    let found = std::fs::symlink_metadata(case.root()).expect("the case's directory");
    std::os::unix::fs::MetadataExt::uid(&found)
}

fn claimed(stepped: &Stepped) -> bool {
    matches!(stepped, Stepped::Passed(pass) if pass.did == PassKind::Claimed)
}

fn finished(stepped: &Stepped) -> bool {
    matches!(stepped, Stepped::Passed(pass) if pass.did == PassKind::Ended(EndCause::Finished))
}

/// `support::spawn` launches `child` to run `tod::serve::entry` in the child's working directory with the
/// parent's arguments. The process exits with the entry's status.
#[test]
fn child() {
    let Some((role, words)) = support::role() else {
        return;
    };
    let dir = std::env::current_dir().expect("the child's working directory");
    let clock = StoreClock::at(START);
    let layout = tod::serve::layout::Layout::new(&dir).expect("the case root resolves");
    let mut wait = support::done_at_first_wait();
    if role == "file" {
        let main = layout
            .data()
            .join("records")
            .join(tod_store_sqlite::FILE_NAME);
        let file = std::fs::File::open(main).expect("the record store's file opens");
        println!("\n@opened");
        held();
        drop(file);
        std::process::exit(0);
    }
    #[cfg(target_os = "linux")]
    let role = match role.strip_suffix(" shared") {
        Some(alone) => {
            support::fill(std::io::stdout());
            alone.to_owned()
        }
        None => role,
    };
    let (role, locked) = match role.strip_suffix(" locked") {
        Some(alone) => (alone.to_owned(), true),
        None => (role, false),
    };
    #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
    let mut store_clock: Option<tod_store_sqlite::HostClock> = None;
    let (root, stops) = match role.as_str() {
        "panic" => (
            dir.clone(),
            support::stops(|stop| {
                if let Stop::Stepped(_) = stop {
                    panic!("a planted panic at the loop's stop point");
                }
            }),
        ),
        "relative" => {
            let elsewhere = dir.join("elsewhere");
            let stops = support::stops(move |stop| {
                if let Stop::Starting = stop {
                    std::env::set_current_dir(&elsewhere).expect("the working directory moves");
                }
            });
            (std::path::PathBuf::from("."), stops)
        }
        "empty" => (std::path::PathBuf::new(), support::no_stops()),
        "gone" => {
            let gone = dir.join("gone");
            std::fs::create_dir(&gone).expect("a working directory");
            std::env::set_current_dir(&gone).expect("the working directory moves");
            std::fs::remove_dir(&gone).expect("the working directory is removed");
            (std::path::PathBuf::from("."), support::no_stops())
        }
        #[cfg(target_os = "linux")]
        "order" => {
            let (tod, random) = (
                layout.tod().to_path_buf(),
                Path::new(tod_host_os::RANDOM_DEVICE),
            );
            let seen = move || {
                let table = std::fs::read_dir("/proc/self/fd").expect("the descriptor table");
                let targets = table
                    .filter_map(|entry| std::fs::read_link(entry.expect("an entry").path()).ok());
                let open = targets.filter(|target| target == random).count();
                let names: Vec<String> = support::listing(&tod)
                    .into_iter()
                    .map(|(name, _)| name)
                    .collect();
                format!("{open} {}", names.join(","))
            };
            let stepped = std::sync::atomic::AtomicBool::new(false);
            let stops = support::stops(move |stop| match stop {
                Stop::Starting => println!("@starting {}", seen()),
                Stop::Stepped(_) if !stepped.swap(true, std::sync::atomic::Ordering::SeqCst) => {
                    println!("@stepped {}", seen());
                }
                _ => {}
            });
            (dir.clone(), stops)
        }
        "ready" | "hold published" => {
            let read = layout.clone();
            let hold = role == "hold published";
            let stepped = std::sync::atomic::AtomicBool::new(false);
            let stops = support::stops(move |stop| match stop {
                Stop::Written(status) => println!("@written {}", status.word()),
                Stop::Starting if hold => {
                    println!("@published");
                    held();
                }
                Stop::Stepped(_) if !stepped.swap(true, std::sync::atomic::Ordering::SeqCst) => {
                    println!("@stepped {}", support::status(&read).0);
                }
                _ => {}
            });
            (dir.clone(), stops)
        }
        "unpublished" => {
            let live = layout.health().to_path_buf();
            let stops = support::stops(move |stop| match stop {
                Stop::Written(status) => {
                    println!("@written {}", status.word());
                    if status == Status::Healthy {
                        std::fs::remove_file(&live).expect("the live file is removed");
                        std::fs::create_dir(&live).expect("a directory at the live name");
                    }
                }
                Stop::Stepped(_) => println!("@stepped"),
                _ => {}
            });
            (dir.clone(), stops)
        }
        #[cfg(target_os = "linux")]
        "stalled" => {
            eprintln!("@filled {}", support::fill(std::io::stdout()));
            let mut waits = 0;
            wait = Box::new(move |_| {
                waits += 1;
                if waits == 1 {
                    support::append(&layout, &["a"]);
                    return Woke::Again;
                }
                eprintln!("@waited {waits}");
                held();
                Woke::Done
            });
            (dir.clone(), support::no_stops())
        }
        "unread" => {
            let mut waits = 0;
            wait = Box::new(move |_| {
                waits += 1;
                if waits < 8 { Woke::Again } else { Woke::Done }
            });
            (dir.clone(), support::no_stops())
        }
        "fault" => {
            let mut waits = 0;
            wait = Box::new(move |_| {
                waits += 1;
                if waits > 1 {
                    return Woke::Done;
                }
                let file = layout
                    .data()
                    .join("records")
                    .join(tod_store_sqlite::FILE_NAME);
                let connection =
                    rusqlite::Connection::open(file).expect("a connection of the case");
                connection
                    .execute("DELETE FROM meta", [])
                    .expect("the meta row is deleted");
                Woke::Again
            });
            (dir.clone(), support::no_stops())
        }
        #[cfg(target_os = "linux")]
        "fault full" => {
            let mut kept = Vec::new();
            let armed = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let cleared = Arc::clone(&armed);
            wait = Box::new(move |_| {
                if !kept.is_empty() {
                    return Woke::Done;
                }
                let file = layout
                    .data()
                    .join("records")
                    .join(tod_store_sqlite::FILE_NAME);
                let connection =
                    rusqlite::Connection::open(file).expect("a connection of the case");
                connection
                    .execute("DELETE FROM meta", [])
                    .expect("the meta row is deleted");
                kept.push((connection, filled(tod_listener_https::WORKERS)));
                armed.store(true, std::sync::atomic::Ordering::SeqCst);
                Woke::Again
            });
            let stops = support::stops(move |stop| {
                if let Stop::Cleared = stop
                    && cleared.load(std::sync::atomic::Ordering::SeqCst)
                {
                    println!("\n@cleared full={}", full());
                }
            });
            (dir.clone(), stops)
        }
        #[cfg(target_os = "linux")]
        "fault behind a full settle" | "full ahead of the bind" => {
            let serving = usize::from(role == "fault behind a full settle");
            let held = Mutex::new((0_u8, None, Vec::new()));
            let stops = support::stops(move |stop| {
                let mut held = held.lock().unwrap_or_else(PoisonError::into_inner);
                match stop {
                    Stop::Cleared => {
                        held.0 += 1;
                        if held.0 == 2 {
                            let file = layout
                                .data()
                                .join("records")
                                .join(tod_store_sqlite::FILE_NAME);
                            let connection =
                                rusqlite::Connection::open(file).expect("a connection of the case");
                            connection
                                .execute("DELETE FROM meta", [])
                                .expect("the meta row is deleted");
                            held.1 = Some(connection);
                            held.2 = filled(serving * tod_listener_https::WORKERS);
                        }
                        if held.0 >= 2 {
                            println!("\n@cleared full={}", full());
                        }
                    }
                    Stop::Written(_) if held.0 >= 2 => {
                        let fill = AT_FILL.get().expect("a fill").cast_signed();
                        println!("\n@written free={}", linkless().cast_signed() - fill);
                    }
                    _ => {}
                }
            });
            (dir.clone(), stops)
        }
        #[cfg(target_os = "linux")]
        "full at bind" => {
            let full_table = Arc::new(Mutex::new(None));
            let freed = Arc::clone(&full_table);
            let read = clock.host();
            let stops = support::stops(move |stop| {
                let mut held = freed.lock().unwrap_or_else(PoisonError::into_inner);
                let filled = held.as_ref().map(Vec::is_empty);
                match stop {
                    Stop::Cleared if filled == Some(false) => {
                        println!("\n@cleared full={}", full())
                    }
                    Stop::Written(Status::Healthy) => {
                        let count = held.as_mut().map_or(0, |held| std::mem::take(held).len());
                        println!("\n@freed {count}");
                    }
                    Stop::Stepped(_) if filled == Some(true) => {
                        let full = linkless() <= tod_listener_https::WORKERS;
                        println!("\n@stepped full={full}")
                    }
                    _ => {}
                }
            });
            store_clock = Some(Arc::new(move || {
                let mut held = full_table.lock().unwrap_or_else(PoisonError::into_inner);
                if held.is_none() && !support::listeners().is_empty() {
                    *held = Some(filled(0));
                }
                drop(held);
                read()
            }));
            (dir.clone(), stops)
        }
        #[cfg(all(
            target_os = "linux",
            target_pointer_width = "64",
            not(any(
                target_arch = "mips64",
                target_arch = "mips64r6",
                target_arch = "sparc64"
            ))
        ))]
        "limited at the clear" => {
            unsafe extern "C" {
                // On these targets a limit is two 64-bit values, and the limit of open descriptors is resource 7.
                safe fn getrlimit(resource: i32, limit: &mut [u64; 2]) -> i32;
                safe fn setrlimit(resource: i32, limit: &[u64; 2]) -> i32;
            }
            let mut limit = [0_u64; 2];
            assert_eq!(getrlimit(7, &mut limit), 0, "the limit reads");
            let next = std::fs::canonicalize(&dir).expect("the case root");
            let next = next.join("var/tod/health.json.next");
            let sampled = Arc::new(Mutex::new(None));
            let sample = Arc::clone(&sampled);
            let read = clock.host();
            store_clock = Some(Arc::new(move || {
                let mut sample = sample.lock().unwrap_or_else(PoisonError::into_inner);
                if sample.is_none() && !support::listeners().is_empty() {
                    *sample = Some(support::watch::descriptors_under(&next).len());
                }
                drop(sample);
                read()
            }));
            let cleared = std::sync::atomic::AtomicUsize::new(0);
            let lowered = std::sync::atomic::AtomicBool::new(false);
            let stops = support::stops(move |stop| match stop {
                Stop::Cleared if cleared.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 1 => {
                    let set = setrlimit(7, &[0, limit[1]]) == 0;
                    lowered.store(set, std::sync::atomic::Ordering::SeqCst);
                    // If `setrlimit` succeeds, the zero soft limit blocks `open` even when a descriptor number is free.
                    let refused = std::fs::File::open("/dev/null").is_err();
                    println!("\n@cleared full={refused}");
                }
                Stop::Written(status) if cleared.load(std::sync::atomic::Ordering::SeqCst) == 2 => {
                    let set = setrlimit(7, &limit) == 0;
                    let restored = set && lowered.load(std::sync::atomic::Ordering::SeqCst);
                    println!("\n@written {} restored={restored}", status.word());
                    let staged = *sampled.lock().unwrap_or_else(PoisonError::into_inner);
                    assert_eq!(
                        staged,
                        Some(1),
                        "the staged file at the first read behind the bind"
                    );
                }
                _ => {}
            });
            (dir.clone(), stops)
        }
        "stacks" => {
            println!("@fit {}", fitting());
            let stepped = std::sync::atomic::AtomicBool::new(false);
            let stops = support::stops(move |stop| match stop {
                Stop::Written(status) => {
                    let reason = match status {
                        Status::Unhealthy(reason) => reason.word(),
                        Status::Starting | Status::Healthy => "none",
                    };
                    println!("@written {} {reason}", status.word());
                }
                Stop::Stepped(_) if !stepped.swap(true, std::sync::atomic::Ordering::SeqCst) => {
                    println!("@stepped");
                }
                _ => {}
            });
            (dir.clone(), stops)
        }
        #[cfg(target_os = "linux")]
        "bound" | "bound 1" | "bound 2" | "bound 3" => {
            println!("@held {}", support::listeners().len());
            let stepped = std::sync::atomic::AtomicBool::new(false);
            let stops = support::stops(move |stop| match stop {
                Stop::Written(status) => {
                    let reason = match status {
                        Status::Unhealthy(reason) => reason.word(),
                        Status::Starting | Status::Healthy => "none",
                    };
                    let held = support::listeners().len();
                    println!("@written {} {reason} {held}", status.word());
                }
                Stop::Stepped(_) if !stepped.swap(true, std::sync::atomic::Ordering::SeqCst) => {
                    println!("@stepped {}", support::listeners().len());
                }
                _ => {}
            });
            (dir.clone(), stops)
        }
        "up" => {
            wait = Box::new(|_| {
                let mut rest = Vec::new();
                let _ = std::io::Read::read_to_end(&mut std::io::stdin(), &mut rest);
                Woke::Done
            });
            (dir.clone(), support::no_stops())
        }
        "blob fault" => {
            let at = clock.clone();
            let mut armed = false;
            wait = Box::new(move |_| {
                if armed {
                    return Woke::Done;
                }
                assert_eq!(support::status(&layout), support::healthy());
                let records = support::open_records(&layout, &at);
                let scope = support::registered(&records);
                let file = layout.data().join("blobs").join(format!("{scope}.db"));
                let connection = rusqlite::Connection::open(file).expect("the compartment opens");
                connection.execute_batch(
                    "CREATE TRIGGER refuse_put BEFORE INSERT ON blob BEGIN SELECT RAISE(ABORT, 'refused test put'); END;",
                ).expect("the next blob write is refused inside its transaction");
                support::append(&layout, &["fault"]);
                armed = true;
                eprintln!("@blob write armed");
                Woke::Again
            });
            (dir.clone(), support::no_stops())
        }
        // The harness leaves its line `test child ... ` open on standard output, so each line of a hold
        // role opens with a line end.
        "hold" => {
            wait = Box::new(|_| {
                println!("\n@waiting");
                held();
                Woke::Done
            });
            (dir.clone(), support::no_stops())
        }
        "fed" => {
            let log = layout.data().join("spool").join("spool.db-wal");
            let mut waits = 0;
            wait = Box::new(move |_| {
                waits += 1;
                if waits == FED.len() {
                    let found = std::fs::metadata(&log).expect("the spool's log");
                    println!("\n@cut {}", found.len());
                }
                if let Some(ids) = FED.get(waits - 1) {
                    support::append(&layout, ids);
                }
                if waits < 10 {
                    return Woke::Again;
                }
                println!("\n@waiting");
                held();
                Woke::Done
            });
            (dir.clone(), support::no_stops())
        }
        "hold staging" | "hold renamed" | "hold written" => {
            let at = role["hold ".len()..].to_owned();
            let stops = support::stops(move |stop| {
                let point = match stop {
                    Stop::Staging(_) => "staging",
                    Stop::Renamed => "renamed",
                    Stop::Written(Status::Starting) => "written",
                    _ => return,
                };
                if point == at {
                    println!("\n@held {point}");
                    held();
                }
            });
            (dir.clone(), stops)
        }
        "blocked 1" | "blocked 2" => {
            let at: usize = role["blocked ".len()..]
                .parse()
                .expect("a clearing's count");
            let cleared = std::sync::atomic::AtomicUsize::new(0);
            let new = layout.health_new().to_path_buf();
            let stops = support::stops(move |stop| {
                let count = || cleared.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                if let Stop::Cleared = stop
                    && count() == at
                {
                    std::fs::write(&new, "x").expect("a file at the temporary name");
                }
            });
            (dir.clone(), stops)
        }
        _ => (dir.clone(), support::no_stops()),
    };
    let (references, client) = support::given();
    let mut host = support::host(&clock, wait, stops);
    if let Some(store_clock) = store_clock {
        host.store_clock = store_clock;
    }
    if role == "held" {
        host.read_deadline = std::time::Duration::MAX;
    }
    #[cfg(target_os = "linux")]
    if let Some(late) = role.strip_prefix("bound") {
        let late: usize = late.trim().parse().unwrap_or(0);
        let calls = std::sync::atomic::AtomicUsize::new(0);
        host.read_wait = Box::new(move |ended: &tod_reference_reader::Ended, _| {
            println!("@read {}", support::listeners().len());
            let call = calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            call != late && support::read_within(ended, support::DEADLINE)
        });
    }
    let _held_until_exit = locked.then(|| std::io::stderr().lock());
    #[cfg(target_os = "linux")]
    let stderr_handles = || {
        let target = std::fs::read_link("/proc/self/fd/2").unwrap();
        std::fs::read_dir("/proc/self/fd")
            .unwrap()
            .flatten()
            .filter(|entry| std::fs::read_link(entry.path()).ok().as_ref() == Some(&target))
            .count()
    };
    #[cfg(target_os = "linux")]
    let before = (role == "bind").then(stderr_handles);
    #[cfg(target_os = "linux")]
    let _full = (role == "no user").then(|| filled(0));
    let status = tod::serve::entry(words, &root, host, references, &client, Default::default());
    #[cfg(target_os = "linux")]
    if before.is_some_and(|before| stderr_handles() != before) {
        std::process::exit(77);
    }
    if role == "stacks" {
        println!("@released {}", fitting());
    }
    std::process::exit(i32::from(status));
}

/// `held` returns once the parent closes the child's standard input.
fn held() {
    std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink())
        .expect("the parent closes its input");
}

#[cfg(target_os = "linux")]
const TABLE: usize = 256;
#[cfg(target_os = "linux")]
static AT_FILL: std::sync::OnceLock<usize> = std::sync::OnceLock::new();

#[cfg(target_os = "linux")]
fn filled(workers: usize) -> Vec<std::fs::File> {
    let mut full = Vec::new();
    for _ in workers..linkless() {
        full.push(std::fs::File::open("/dev/null").expect("a number beside the workers"));
    }
    assert!(!full.is_empty(), "the table took a descriptor");
    let start = std::time::Instant::now();
    while std::fs::File::open("/dev/null").is_ok() {
        let count = linkless();
        let inside = start.elapsed() < support::DEADLINE / 2;
        assert!(inside, "an open passed: {count} linkless, {workers} wanted");
    }
    assert_eq!(linkless(), workers, "linkless numbers at the fill");
    AT_FILL.set(workers).expect("one fill in each child");
    full
}

#[cfg(target_os = "linux")]
fn linkless() -> usize {
    let gone = |number: &usize| std::fs::read_link(format!("/proc/self/fd/{number}")).is_err();
    (0..TABLE).filter(gone).count()
}

#[cfg(target_os = "linux")]
fn full() -> bool {
    linkless() <= *AT_FILL.get().expect("a fill")
}

/// `capped` limits `command` to 256 open descriptors so `filled` reaches exhaustion within that bound.
#[cfg(target_os = "linux")]
fn capped(command: &std::process::Command) -> std::process::Command {
    let mut limited = std::process::Command::new("sh");
    limited
        .args(["-c", &format!("ulimit -n {TABLE} && exec \"$0\" \"$@\"")])
        .arg(command.get_program())
        .args(command.get_args());
    for (name, value) in command.get_envs() {
        match value {
            Some(value) => limited.env(name, value),
            None => limited.env_remove(name),
        };
    }
    if let Some(dir) = command.get_current_dir() {
        limited.current_dir(dir);
    }
    limited
}

const CHILD: &str = "child";

/// The parent test uses this mark to confirm that `guarded` passed the `fifo mode` permission checks.
#[cfg(target_os = "linux")]
const FIFO_MODE_CHECKED: &str = "fifo mode checked";

/// `fitting` counts how many threads fit at once, up to eight workers and one announcer.
fn fitting() -> usize {
    let hold = Arc::new(Mutex::new(()));
    let held = hold.lock().unwrap_or_else(PoisonError::into_inner);
    let mut probes = Vec::new();
    while probes.len() < 9 {
        let hold = Arc::clone(&hold);
        let Ok(probe) = std::thread::Builder::new().spawn(move || drop(hold.lock())) else {
            break;
        };
        probes.push(probe);
    }
    drop(held);
    let fit = probes.len();
    for probe in probes {
        probe.join().expect("a probe ends");
    }
    fit
}

/// `flood out` writes `support::CAPTURE + 1` bytes to stdout; `flood err` writes the same number to stderr.
#[test]
fn guarded() {
    use std::io::Write;
    let Some((role, _)) = support::role() else {
        return;
    };
    #[cfg(target_os = "linux")]
    if role == "fifo mode" {
        use std::os::unix::fs::PermissionsExt;
        unsafe extern "C" {
            // Linux mode_t is unsigned int. The mask applies only to this child.
            safe fn umask(mask: u32) -> u32;
        }
        let mut stand_in = support::StandIn::new();
        for (mask, name) in [(0, "ordinary"), (0o777, "restricted")] {
            umask(mask);
            stand_in.hold(name);
            let mode = std::fs::metadata(stand_in.pipe(name)).expect("FIFO metadata");
            assert_eq!(mode.permissions().mode() & 0o777, 0o600, "mask {mask:o}");
        }
        let mut probe = std::process::Command::new(stand_in.program())
            .arg("absent")
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        assert!(!probe.wait().unwrap().success());
        let order = std::fs::metadata(stand_in.root().join("order")).unwrap();
        assert_eq!(order.permissions().mode() & 0o777, 0o600);
        println!("@{FIFO_MODE_CHECKED}");
        return;
    }
    let bytes = match role.split_once(' ') {
        Some(("pour", _)) => 4 * support::CAPTURE,
        _ => support::CAPTURE + 1,
    };
    let flood = vec![b'x'; bytes];
    let (mut out, mut err) = (std::io::stdout(), std::io::stderr());
    match role.as_str() {
        "flood out" | "pour out" => out.write_all(&flood).and_then(|()| out.flush()),
        "flood err" | "pour err" => err.write_all(&flood),
        _ => Ok(()),
    }
    .expect("the stream takes the flood");
    if role == "park" {
        eprintln!("@park");
    }
    held();
}

mod sv_02_args_refused_line {
    use super::*;

    const REQUIRED: [&str; 8] = [
        "--mode",
        "shadow",
        "--port",
        "1",
        "--destination",
        "private",
        "--region",
        "r",
    ];

    fn with(swap: &[(&str, &str)], extra: &[&str]) -> Vec<String> {
        let mut line: Vec<String> = REQUIRED.iter().map(|word| (*word).to_owned()).collect();
        for (option, value) in swap {
            let at = line
                .iter()
                .position(|word| word == option)
                .expect("an option");
            line[at + 1] = (*value).to_owned();
        }
        line.extend(extra.iter().map(|word| (*word).to_owned()));
        line
    }

    fn refused_lines() -> Vec<Vec<String>> {
        let long = "r".repeat(33);
        let mut lines = vec![
            Vec::new(),
            vec!["--mode".to_owned()],
            vec!["--mode".to_owned(), "shadow".to_owned()],
            REQUIRED[..6]
                .iter()
                .map(|word| (*word).to_owned())
                .collect(),
            REQUIRED[2..]
                .iter()
                .map(|word| (*word).to_owned())
                .collect(),
            [&REQUIRED[..2], &REQUIRED[4..]]
                .concat()
                .iter()
                .map(|word| (*word).to_owned())
                .collect(),
            [&REQUIRED[..4], &REQUIRED[6..]]
                .concat()
                .iter()
                .map(|word| (*word).to_owned())
                .collect(),
            [&["serve"], &REQUIRED[..]]
                .concat()
                .iter()
                .map(|word| (*word).to_owned())
                .collect(),
        ];
        let swaps: [(&str, &str); 17] = [
            ("--mode", "live"),
            ("--mode", "Shadow"),
            ("--destination", "publish"),
            ("--destination", "test"),
            ("--destination", "public"),
            ("--port", "65536"),
            ("--port", "-1"),
            ("--port", "+1"),
            ("--port", ""),
            ("--port", "0x10"),
            ("--region", ""),
            ("--region", "-r"),
            ("--region", "Region"),
            ("--region", "r_1"),
            ("--region", &long),
            ("--region", "r "),
            ("--mode", "shadow "),
        ];
        lines.extend(swaps.iter().map(|swap| with(&[*swap], &[])));
        for extra in [
            &["--bind", "8.8.8.8"][..],
            &["--bind", "0.0.0.0"],
            &["--bind", "::1"],
            &["--bind", "169.254.0.1"],
            &["--bind", "localhost"],
            &["--region", "r"],
            &["--port", "2"],
            &["--mode", "shadow"],
            &["--destination", "private"],
            &["--bind", "127.0.0.1", "--bind", "127.0.0.1"],
            &["--secret", "a", "--secret", "b"],
            &["--host", "127.0.0.1"],
            &["--secret"],
            &["--verbose", "1"],
        ] {
            lines.push(with(&[], extra));
        }
        lines.push(vec!["--mode=shadow".to_owned()]);
        lines
    }

    #[test]
    fn each_refused_line_ends_at_status_2_before_any_path_is_touched() {
        for line in refused_lines() {
            let case = Case::new("serve-refused");
            let words: Vec<&str> = line.iter().map(String::as_str).collect();
            let output = support::spawn("child", CHILD, case.root(), &words);
            assert_eq!(output.status.code(), Some(2), "{line:?}");
            let err = String::from_utf8(output.stderr).expect("UTF-8");
            assert_eq!(err, format!("{}\n", tod::serve::args::USAGE), "{line:?}");
            let out = String::from_utf8(output.stdout).expect("UTF-8");
            assert!(!out.contains(tod::serve::STARTED), "{line:?}: {out}");
            let listed: Vec<_> = std::fs::read_dir(case.root()).expect("a listing").collect();
            assert!(listed.is_empty(), "{line:?}: {listed:?}");
            case.finish();
        }
    }

    #[test]
    fn the_deployment_line_parses_with_a_secret_named_empty_and_absent() {
        let line = || LINE.iter().map(|word| (*word).to_owned());
        let named = line().chain(["--secret".to_owned(), "name".to_owned()]);
        let empty = line().chain(["--secret".to_owned(), String::new()]);
        for words in [line().collect::<Vec<_>>(), named.collect(), empty.collect()] {
            let parsed = tod::serve::args::parse(words.iter().map(OsString::from));
            let parsed = parsed.unwrap_or_else(|_| panic!("{words:?} parses"));
            let name = parsed.secret().map(tod::serve::args::Reference::name);
            assert_eq!(name, words.get(LINE.len() + 1).map(String::as_str));
        }
        let reordered = [
            "--region",
            "r",
            "--destination",
            "private",
            "--port",
            "8",
            "--mode",
            "shadow",
        ];
        let parsed = tod::serve::args::parse(support::words(&reordered)).expect("any order parses");
        assert_eq!(
            parsed.bind(),
            std::net::Ipv4Addr::LOCALHOST,
            "the bind defaults to loopback"
        );
        assert_eq!((parsed.port(), parsed.region().as_str()), (8, "r"));
        let admitted = [
            std::net::Ipv4Addr::new(10, 0, 0, 1),
            std::net::Ipv4Addr::new(172, 16, 0, 1),
            std::net::Ipv4Addr::new(192, 168, 1, 1),
            std::net::Ipv4Addr::new(127, 0, 0, 2),
        ];
        for bind in admitted.map(|address| address.to_string()) {
            let words = [&reordered[..], &["--bind", bind.as_str()]].concat();
            let parsed = tod::serve::args::parse(support::words(&words)).expect("a private bind");
            assert_eq!(parsed.bind().to_string(), bind);
        }
        let widest = format!("a{}", "-1".repeat(15) + "z");
        assert_eq!(widest.len(), 32);
        let words = [&reordered[2..], &["--region", widest.as_str()]].concat();
        let parsed = tod::serve::args::parse(support::words(&words)).expect("a region of 32 bytes");
        assert_eq!(parsed.region().as_str(), widest);
        let mut words = support::words(&reordered);
        words[1] = std::os::unix::ffi::OsStringExt::from_vec(vec![0xff]);
        assert!(
            tod::serve::args::parse(words).is_err(),
            "a word that is not UTF-8"
        );
    }

    #[test]
    fn a_secret_given_as_a_marker_reaches_no_file_and_no_stream() {
        const MARKER: &str = "marker-5f0c1d2e-secret-reference";
        let case = Case::new("serve-secret");
        let words: Vec<&str> = LINE.iter().copied().chain(["--secret", MARKER]).collect();
        let output = support::spawn("child", CHILD, case.root(), &words);
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        let out = String::from_utf8_lossy(&output.stdout);
        let started: Vec<&str> = out
            .lines()
            .filter(|line| line.contains(tod::serve::STARTED))
            .collect();
        assert_eq!(started.len(), 1, "the start line, once: {out}");
        assert_eq!(out.matches(tod::serve::STARTED).count(), 1, "{out}");
        let address = support::started(started[0]).expect("the start line's address");
        let line = format!("{} {address}\n", tod::serve::STARTED);
        assert_eq!(out.matches(&line).count(), 1, "the line's exact end: {out}");
        let announced: Vec<&str> = out.lines().filter(|line| line.contains("serve")).collect();
        let whole = format!("test child ... {} {address}", tod::serve::STARTED);
        assert_eq!(announced, [whole.as_str()], "the start line alone: {out}");
        let streams = [output.stdout, output.stderr].concat();
        let found = |bytes: &[u8]| {
            bytes
                .windows(MARKER.len())
                .any(|window| window == MARKER.as_bytes())
        };
        assert!(!found(&streams), "the streams hold the marker");
        let mut files = Vec::new();
        support::files_under(case.root(), &mut files);
        assert!(files.len() > 5, "the start wrote its files: {files:?}");
        for file in files {
            let bytes = std::fs::read(&file).expect("the file reads");
            assert!(!found(&bytes), "{} holds the marker", file.display());
        }
        case.finish();
    }

    /// Strips each `#[cfg(test)]` module from `text` by counting its braces.
    fn outside_tests(text: &str) -> String {
        let mut kept = String::new();
        let mut lines = text.lines().peekable();
        while let Some(line) = lines.next() {
            let inline = lines
                .peek()
                .is_some_and(|next| next.trim_start().starts_with("mod ") && next.contains('{'));
            if line.trim() != "#[cfg(test)]" || !inline {
                kept.push_str(line);
                kept.push('\n');
                continue;
            }
            let mut depth = 0_i64;
            let mut opened = false;
            for inner in lines.by_ref() {
                depth += inner.matches('{').count() as i64 - inner.matches('}').count() as i64;
                opened |= inner.contains('{');
                if opened && depth <= 0 {
                    break;
                }
            }
        }
        kept
    }

    pub(super) fn sources(dir: &Path, found: &mut Vec<(String, String)>) {
        for entry in std::fs::read_dir(dir).expect("a listing") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                sources(&path, found);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                let text = std::fs::read_to_string(&path).expect("a source file");
                found.push((path.display().to_string(), text));
            }
        }
    }

    /// `READS` pairs each permitted environment read outside test modules with its required file.
    const READS: [(&str, &str); 18] = [
        ("src/main.rs", "load::parent(std::env::var_os(\"TMPDIR\"))"),
        ("src/main.rs", "std::env::var_os(\"TOD_FRONT_FOR\")"),
        ("src/main.rs", "std::env::var_os(\"TOD_FRONT\")"),
        ("src/main.rs", "std::env::var_os(\"TOD_FRONT_REGION\")"),
        (
            "src/main.rs",
            "std::env::var_os(\"TOD_SESSION_TEST_NO_UNIT\")",
        ),
        ("src/main.rs", "std::env::var_os(\"TOD_TLS_KEY\")"),
        ("src/main.rs", "std::env::var_os(\"TOD_TLS_CERT\")"),
        ("src/main.rs", "std::env::var_os(\"TOD_FRONT_CERT\")"),
        ("src/main.rs", "std::env::var_os(\"TOD_AGENT\")"),
        ("src/main.rs", "std::env::var_os(\"TOD_AGENT_ENV\")"),
        ("src/main.rs", "std::env::var_os(\"TOD_UNIT_WRAP\")"),
        ("src/main.rs", "std::env::var_os(\"TOD_MODEL\")"),
        ("src/main.rs", "std::env::var_os(\"TOD_SPEND_CAP\")"),
        ("src/main.rs", "std::env::var_os(\"TOD_MODEL_REGIONS\")"),
        ("src/main.rs", "std::env::var_os(\"TOD_REGION_UNITS\")"),
        ("src/main.rs", "std::env::var_os(\"TOD_PRICE_IN\")"),
        ("src/main.rs", "std::env::var_os(\"TOD_PRICE_OUT\")"),
        ("src/main.rs", "std::env::var_os(\"TOD_PROJECTS\")"),
    ];

    fn two_arms(text: &str) -> bool {
        crate::parent_arms::two_arms(&outside_tests(text))
    }

    /// `judged` reports non-test lines where a monitored pattern remains after removing file-specific `READS`
    /// matches, and the count of each entry's matches in its file.
    fn judged(found: &[(String, String)]) -> (Vec<String>, Vec<usize>) {
        let (mut reads, mut counts) = (Vec::new(), vec![0; READS.len()]);
        for (path, text) in found {
            for (at, line) in outside_tests(text).lines().enumerate() {
                let mut rest = line.to_owned();
                for (count, (file, read)) in counts.iter_mut().zip(READS) {
                    if *path == format!("{}/{file}", env!("CARGO_MANIFEST_DIR")) {
                        *count += rest.matches(read).count();
                        rest = rest.replace(read, "");
                    }
                }
                let calls = [
                    "env::var",
                    "use std::env",
                    "env::temp_dir",
                    "env::home_dir",
                    "env::{",
                    "env as ",
                ];
                if calls.iter().any(|call| rest.contains(call)) {
                    reads.push(format!("{path}:{at}: {line}"));
                }
            }
        }
        (reads, counts)
    }

    #[test]
    fn the_sources_read_the_environment_by_the_closed_list_alone() {
        let mut found = Vec::new();
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
        sources(&manifest.join("src"), &mut found);
        let reader = manifest.join("../tod-reference-reader/src");
        sources(&reader, &mut found);
        assert!(
            found
                .iter()
                .any(|(path, _)| path.ends_with("serve/args.rs"))
        );
        assert!(
            found
                .iter()
                .any(|(path, _)| path.ends_with("tod-reference-reader/src/lib.rs")),
            "the reader's sources stand in the scan"
        );
        let (reads, counts) = judged(&found);
        assert_eq!(reads, Vec::<String>::new());
        assert_eq!(
            counts,
            [1; READS.len()],
            "each read of the list stands once in its file"
        );
        let read = READS[0].1;
        let at = |file: &str| format!("{}/{file}", env!("CARGO_MANIFEST_DIR"));
        let main = found.iter().find(|(path, _)| *path == at("src/main.rs"));
        let main = &main.expect("src/main.rs is read").1;
        assert!(
            two_arms(main),
            "parent() serves the load and drill arms alone"
        );
        let third = format!("{main}\nfn other() {{\n    let _ = status(&parent());\n}}\n");
        assert!(!two_arms(&third), "a third caller of parent() is refused");
        let swapped = main.replace("drill::world::run(", "operator::run(");
        crate::parent_arms::check_relocations(main, two_arms);
        assert!(
            !two_arms(&swapped),
            "a caller outside the drill arm is refused"
        );
        let reflowed = main.replace(
            "&parent(), Recovery",
            "&parent(),\n                Recovery",
        );
        assert!(
            two_arms(&reflowed),
            "a reflowed call still stands in its arm"
        );
        let entry = "fn main() -> ExitCode {";
        let refused = [
            main.replace(entry, &format!("{entry}\n    let early = parent();")),
            format!("{main}\nfn other() {{\n    let _ = parent;\n}}\n"),
            main.replace("&parent());", "&parent()).max(parent());"),
        ];
        for planted in &refused {
            assert_ne!(planted, main);
            assert!(!two_arms(planted), "{planted}");
        }
        let planted = [
            (
                at("src/main.rs"),
                format!("fn main() {{ {read}; }}\nfn g() {{ {read}; }}\n"),
            ),
            (
                at("src/serve/args.rs"),
                format!("fn parse() {{ {read}; }}\n"),
            ),
            (
                at("src/load.rs"),
                "fn h() { f(std::env::home_dir()); }\n".to_owned(),
            ),
            (
                at("src/serve/src/main.rs"),
                format!("fn main() {{ {read}; }}\n"),
            ),
            (
                at("src/serve/stop.rs"),
                "use std::{env as e};\nuse std::env::{var_os as get};\n".to_owned(),
            ),
            (
                at("src/main.rs"),
                "fn main() { let tmp = std::env::var_os(\"TMPDIR\"); }\n".to_owned(),
            ),
        ];
        let planted: Vec<(String, String)> = planted.into_iter().collect();
        let (reads, counts) = judged(&planted);
        let files: Vec<&str> = reads
            .iter()
            .map(|read| read.split(':').next().unwrap_or(read))
            .collect();
        let expected = [
            "src/serve/args.rs",
            "src/load.rs",
            "src/serve/src/main.rs",
            "src/serve/stop.rs",
            "src/serve/stop.rs",
            "src/main.rs",
        ];
        assert_eq!(files, expected.map(at), "{reads:?}");
        assert_eq!(
            counts,
            [2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            "a second read in its file counts"
        );
        let planted = "fn f() {}\n#[cfg(test)]\nmod tests {\n    fn g() { std::env::var(\"X\"); }\n}\nfn h() { std::env::var_os(\"Y\"); }\n";
        let kept = outside_tests(planted);
        assert!(!kept.contains("\"X\"") && kept.contains("\"Y\""), "{kept}");
        let planted = "#[cfg(test)]\nmod tests;\nfn h() { var_os(\"Y\"); }\nuse std::{env::{args_os, var_os}, fs};\n";
        let kept = outside_tests(planted);
        assert!(kept.contains("\"Y\"") && kept.contains("env::{"), "{kept}");
    }

    fn secret_reads(text: &str) -> Vec<&str> {
        let calls = [".secret()", "::secret"];
        let read = |line: &&str| calls.iter().any(|call| line.contains(call));
        text.lines().filter(read).collect()
    }

    #[test]
    fn the_sources_read_the_secret_nowhere() {
        let mut found = Vec::new();
        sources(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut found,
        );
        let args = found
            .iter()
            .find(|(path, _)| path.ends_with("serve/args.rs"));
        let (_, args) = args.expect("the parse's source");
        assert!(
            args.contains("pub const fn secret(&self)"),
            "the accessor the search counts the calls of"
        );
        let mut reads = Vec::new();
        for (path, text) in &found {
            let text = outside_tests(text);
            reads.extend(
                secret_reads(&text)
                    .into_iter()
                    .map(|line| format!("{path}: {line}")),
            );
        }
        assert_eq!(reads, Vec::<String>::new());
        let planted = "fn f(args: &Args) { read(args.secret()); }\n#[cfg(test)]\nmod tests {\n    fn g(args: &Args) { args.secret(); }\n}\nfn h(args: &Args) { Args::secret(args); }\n";
        let kept = outside_tests(planted);
        assert_eq!(secret_reads(&kept).len(), 2, "{kept}");
        let valued = "fn f(args: Option<&Args>) { let _ = args.and_then(Args::secret); }\nfn g() { let read = Args::secret; }\n";
        assert_eq!(secret_reads(valued).len(), 2, "{valued}");
    }
}

mod sv_05_setup_acts_by_what_it_finds {
    use super::*;
    use std::os::unix::fs::DirBuilderExt;
    use tod::serve::layout::{CLIENT, DATA, HEALTH, SINK, SPOOL};

    fn leftovers(case: &Case, count: usize) -> Vec<(String, u64)> {
        let tod = case.layout().tod().to_path_buf();
        support::private_dirs(&tod);
        for at in 0..count {
            std::fs::create_dir(tod.join(format!("setup-{at:032x}"))).expect("a leftover");
        }
        support::listing(&tod)
    }

    pub(super) fn names(listing: &[(String, u64)]) -> Vec<&str> {
        listing.iter().map(|(name, _)| name.as_str()).collect()
    }

    #[test]
    fn no_data_builds_data_beside_the_health_file() {
        let case = Case::new("serve-setup-none");
        assert_eq!(start(&case), 0);
        let listing = support::listing(case.layout().tod());
        assert_eq!(names(&listing), [CLIENT, DATA, HEALTH]);
        let data = support::listing(case.layout().data());
        assert_eq!(names(&data), ["blobs", "records", SINK, SPOOL]);
        assert_eq!(support::status(&case.layout()), support::healthy());
        case.finish();
    }

    #[test]
    fn a_start_beside_a_stale_staged_health_file_and_no_data_builds_and_settles_healthy() {
        let case = Case::new("serve-setup-staged");
        let layout = case.layout();
        support::private_dirs(layout.tod());
        let next = layout.tod().join("health.json.next");
        std::fs::write(next, "a stale staged line\n").expect("a stale staged file");
        assert_eq!(start(&case), 0, "the staged name and no data");
        let listing = support::listing(layout.tod());
        assert_eq!(names(&listing), [CLIENT, DATA, HEALTH]);
        let health = std::fs::read_to_string(layout.health()).expect("the health file");
        assert!(!health.contains("stale"), "{health}");
        assert_eq!(support::status(&layout), support::healthy());
        case.finish();
    }

    #[test]
    fn leftovers_stay_and_a_build_beside_them_settles() {
        for count in [1, 7] {
            let case = Case::new("serve-setup-leftovers");
            let before = leftovers(&case, count);
            std::fs::write(case.layout().health_new(), "a stale line\n")
                .expect("a stale temporary file");
            assert_eq!(start(&case), 0, "{count} leftovers");
            let after = support::listing(case.layout().tod());
            let kept: Vec<_> = after
                .iter()
                .filter(|(name, _)| name.starts_with("setup-") && name.len() == 38)
                .cloned()
                .collect();
            assert_eq!(kept, before, "each leftover keeps its inode");
            assert_eq!(after.len(), count + 3, "{after:?}");
            assert_eq!(support::status(&case.layout()), support::healthy());
            case.finish();
        }
        for count in [1, 7] {
            let case = Case::new("serve-setup-leftovers-home");
            let before = leftovers(&case, count);
            support::private_dirs(case.layout().client());
            std::fs::write(case.layout().health_new(), "a stale line\n")
                .expect("a stale temporary file");
            assert_eq!(start(&case), 0, "{count} leftovers beside a standing home");
            let after = support::listing(case.layout().tod());
            let kept: Vec<_> = after
                .iter()
                .filter(|(name, _)| name.starts_with("setup-") && name.len() == 38)
                .cloned()
                .collect();
            assert_eq!(kept, before, "each leftover keeps its inode");
            assert_eq!(after.len(), count + 3, "{after:?}");
            assert_eq!(support::status(&case.layout()), support::healthy());
            case.finish();
        }
    }

    #[test]
    fn eight_leftovers_end_the_start_unhealthy_with_stores() {
        let case = Case::new("serve-setup-eight");
        let before = leftovers(&case, 8);
        let (stops, written) = support::written();
        let clock = StoreClock::at(START);
        let host = support::host(&clock, support::done_at_first_wait(), stops);
        assert_eq!(support::entry(support::line(), case.root(), host), 1);
        assert_eq!(support::words_of(&written), ["starting", "unhealthy"]);
        let after = support::listing(case.layout().tod());
        let health = after
            .iter()
            .position(|(name, _)| name == HEALTH)
            .expect("the health file");
        let mut rest = after.clone();
        rest.remove(health);
        assert_eq!(rest, before, "no data and no new leftover");
        let (status, reason) = support::status(&case.layout());
        assert_eq!(
            (status.as_str(), reason.as_str()),
            ("unhealthy", Some("stores"))
        );
        case.finish();

        let case = Case::new("serve-setup-eight-home");
        let before = leftovers(&case, 8);
        support::private_dirs(case.layout().client());
        let (stops, written) = support::written();
        let clock = StoreClock::at(START);
        let host = support::host(&clock, support::done_at_first_wait(), stops);
        assert_eq!(support::entry(support::line(), case.root(), host), 1);
        assert_eq!(support::words_of(&written), ["starting", "unhealthy"]);
        let after = support::listing(case.layout().tod());
        let health = after
            .iter()
            .position(|(name, _)| name == HEALTH)
            .expect("the health file");
        let mut rest = after.clone();
        rest.remove(health);
        let client = rest.iter().position(|(name, _)| name == "client");
        rest.remove(client.expect("the client's home"));
        assert_eq!(rest, before, "no data and no new leftover");
        let (status, reason) = support::status(&case.layout());
        assert_eq!(
            (status.as_str(), reason.as_str()),
            ("unhealthy", Some("stores"))
        );
        case.finish();
    }

    #[test]
    fn eight_leftovers_are_named_with_their_count() {
        let case = Case::new("serve-setup-eight-named");
        leftovers(&case, 8);
        let layout = case.layout();
        let started = support::spawn("child", CHILD, case.root(), &LINE);
        assert_eq!(started.status.code(), Some(1), "{started:?}");
        let tod = layout.tod().display();
        let named = format!("{tod}: 8 entries beside data, at the bound of 8");
        assert_eq!(stderr(&started), format!("tod serve: stores: {named}\n"));
        assert_eq!(support::status(&layout), support::unhealthy("stores"));
        let status = || {
            let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_tod"));
            command.arg("status").arg(layout.data());
            support::ran(command, "status")
        };
        let ran = status();
        assert_eq!(ran.status.code(), Some(1), "{ran:?}");
        assert!(ran.stdout.is_empty(), "{ran:?}");
        let line = format!("tod status: the stores did not open: {named}\n");
        assert_eq!(stderr(&ran), line);
        let ninth = layout.tod().join(format!("setup-{:032x}", 8));
        std::fs::create_dir(&ninth).expect("a ninth leftover");
        let nine = format!("{tod}: 9 entries beside data, at the bound of 8");
        let again = support::spawn("child", CHILD, case.root(), &LINE);
        assert_eq!(again.status.code(), Some(1), "{again:?}");
        assert_eq!(stderr(&again), format!("tod serve: stores: {nine}\n"));
        let line = format!("tod status: the stores did not open: {nine}\n");
        assert_eq!(stderr(&status()), line, "nine leftovers");
        std::fs::remove_dir(&ninth).expect("the ninth leftover is removed");
        let fixed = |word: &str, path: &Path, task: &[&str], cause: &str| {
            let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_tod"));
            command.arg(word).arg(path).args(task);
            let ran = support::ran(command, word);
            let row = format!("{word} {}", path.display());
            assert_eq!(ran.status.code(), Some(1), "{row}: {ran:?}");
            assert!(ran.stdout.is_empty(), "{row}: {ran:?}");
            let line = format!("tod {word}: the stores did not open: {cause}\n");
            assert_eq!(stderr(&ran), line, "{row}");
        };
        fixed("pause", layout.data(), &[], "the root: entity not found");
        fixed("resume", layout.data(), &[], "the root: entity not found");
        fixed(
            "cancel",
            layout.data(),
            &["0123456789abcdef0123456789abcdef"],
            "the root: entity not found",
        );
        fixed(
            "status",
            &layout.tod().join("elsewhere"),
            &[],
            "the root: entity not found",
        );
        std::os::unix::fs::symlink("absent", layout.data()).expect("a dangling data link");
        fixed(
            "status",
            &layout.data().join(""),
            &[],
            "the root: entity not found",
        );
        std::fs::remove_file(layout.data()).expect("the dangling link is removed");
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(layout.data())
            .expect("an empty data directory");
        fixed(
            "status",
            layout.data(),
            &[],
            "the blob store's adapter refused the store: NotDirectory",
        );
        std::fs::remove_dir(layout.data()).expect("the empty data directory is removed");
        std::fs::remove_dir(layout.tod().join(format!("setup-{:032x}", 7)))
            .expect("a leftover is removed");
        let ran = status();
        assert_eq!(ran.status.code(), Some(1), "{ran:?}");
        assert!(ran.stdout.is_empty(), "{ran:?}");
        assert_eq!(
            stderr(&ran),
            "tod status: the stores did not open: the root: entity not found\n"
        );
        case.finish();
    }

    #[test]
    fn the_leftovers_clause_is_printed_in_each_spelling_of_the_data_directory() {
        let case = Case::new("serve-setup-spelled");
        leftovers(&case, 8);
        let layout = case.layout();
        let link = case.root().join("root-link");
        std::os::unix::fs::symlink(case.root(), &link).expect("a link to the root");
        let tod = layout.tod().display().to_string();
        let named = format!("{tod}: 8 entries beside data, at the bound of 8");
        let line = format!("tod status: the stores did not open: {named}\n");
        let rows = [
            (layout.data().to_path_buf(), None),
            (link.join("var").join("tod").join(DATA), None),
            (Path::new(&format!("{tod}/../tod/data")).to_path_buf(), None),
            (Path::new(DATA).to_path_buf(), Some(layout.tod())),
        ];
        for (path, within) in rows {
            let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_tod"));
            command.arg("status").arg(&path);
            if let Some(within) = within {
                command.current_dir(within);
            }
            let ran = support::ran(command, "status");
            let row = format!("{} from {within:?}", path.display());
            assert_eq!(ran.status.code(), Some(1), "{row}: {ran:?}");
            assert!(ran.stdout.is_empty(), "{row}: {ran:?}");
            assert_eq!(stderr(&ran), line, "{row}");
        }
        let unresolved = case.root().join("absent").join("..").join("var");
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_tod"));
        command.arg("status").arg(unresolved.join("tod").join(DATA));
        let ran = support::ran(command, "status");
        assert_eq!(ran.status.code(), Some(1), "{ran:?}");
        assert!(ran.stdout.is_empty(), "{ran:?}");
        let cause = "tod status: the stores did not open: the root: entity not found\n";
        assert_eq!(stderr(&ran), cause, "a parent that does not resolve");
        case.finish();
    }

    #[test]
    fn the_leftovers_clause_of_a_root_with_a_line_feed_is_one_line() {
        for (name, end, escape) in [
            ("line\nfeed", '\n', "\\n"),
            ("carriage\rreturn", '\r', "\\r"),
        ] {
            let case = Case::new(name);
            leftovers(&case, 8);
            let layout = case.layout();
            let tod = layout.tod().display().to_string();
            assert!(tod.contains(name), "the root contains {name:?}");
            let tod = tod.replace(end, escape);
            let named = format!("{tod}: 8 entries beside data, at the bound of 8");
            let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_tod"));
            command.arg("status").arg(layout.data());
            let ran = support::ran(command, "status");
            assert_eq!(ran.status.code(), Some(1), "{ran:?}");
            assert!(ran.stdout.is_empty(), "{ran:?}");
            let line = format!("tod status: the stores did not open: {named}\n");
            assert_eq!(stderr(&ran), line);
            case.finish();
        }
    }

    #[test]
    fn a_word_counts_an_entry_of_another_name_beside_an_absent_data() {
        let case = Case::new("serve-setup-status-foreign");
        leftovers(&case, 7);
        let layout = case.layout();
        let tod = layout.tod().display();
        let named = format!("{tod}: 8 entries beside data, at the bound of 8");
        let line = format!("tod status: the stores did not open: {named}\n");
        for name in ["copy", "restoring"] {
            let file = layout.tod().join(name);
            std::fs::write(&file, "a copy\n").expect("a file beside the staging directories");
            let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_tod"));
            command.arg("status").arg(layout.data());
            let ran = support::ran(command, "status");
            assert_eq!(ran.status.code(), Some(1), "{ran:?}");
            assert!(ran.stdout.is_empty(), "{ran:?}");
            assert_eq!(stderr(&ran), line, "seven staging directories and {name}");
            std::fs::remove_file(file).expect("the planted file is removed");
        }
        case.finish();
    }

    #[test]
    fn a_start_over_a_root_under_restore_ends_unhealthy_and_names_the_entry() {
        let case = Case::new("serve-setup-restoring");
        assert_eq!(start(&case), 0);
        let layout = case.layout();
        let mark = layout.tod().join("restoring");
        std::fs::write(&mark, "").expect("the mark as a regular file");
        let started = support::spawn("child", CHILD, case.root(), &LINE);
        assert_eq!(started.status.code(), Some(1), "{started:?}");
        let named = format!("{}: the mark of a root under restore", mark.display());
        assert_eq!(stderr(&started), format!("tod serve: stores: {named}\n"));
        assert_eq!(support::status(&layout), support::unhealthy("stores"));
        std::fs::remove_file(&mark).expect("the mark is removed");
        assert_eq!(start(&case), 0, "the start behind the mark's removal");
        assert_eq!(support::status(&layout), support::healthy());
        case.finish();
    }

    #[test]
    fn a_refusal_of_the_set_up_reaches_standard_error_as_one_line() {
        use std::os::unix::fs::PermissionsExt;
        let case = Case::new("serve-setup-named");
        assert_eq!(start(&case), 0);
        let main = case
            .layout()
            .data()
            .join("records")
            .join(tod_store_sqlite::FILE_NAME);
        let mode = |bits| std::fs::set_permissions(&main, std::fs::Permissions::from_mode(bits));
        mode(0o640).expect("a group bit on the record store's file");
        let ran = support::spawn("child", CHILD, case.root(), &LINE);
        assert_eq!(ran.status.code(), Some(1), "{ran:?}");
        let (at, uid) = (main.display(), user(&case));
        let line = format!("tod serve: stores: {at}: a file, mode 0640, user {uid}, 1 name\n");
        assert_eq!(stderr(&ran), line);
        assert_eq!(
            support::status(&case.layout()),
            support::unhealthy("stores")
        );
        mode(0o600).expect("the record store's file at mode 0600");
        assert_eq!(start(&case), 0);
        case.finish();
    }

    #[test]
    fn a_standing_data_opens_in_place() {
        let case = Case::new("serve-setup-data");
        assert_eq!(start(&case), 0);
        let tod = case.layout().tod().to_path_buf();
        let data = (
            support::listing(&tod),
            support::listing(case.layout().data()),
        );
        assert_eq!(start(&case), 0);
        let again = (
            support::listing(&tod),
            support::listing(case.layout().data()),
        );
        assert_eq!(data.1, again.1, "data's entries keep their inodes");
        let keep = |listing: &[(String, u64)]| {
            listing
                .iter()
                .filter(|(name, _)| name == DATA)
                .cloned()
                .collect::<Vec<_>>()
        };
        assert_eq!(keep(&data.0), keep(&again.0), "data keeps its inode");
        assert_eq!(names(&again.0), [CLIENT, DATA, HEALTH]);
        case.finish();
    }

    #[test]
    fn a_data_with_a_part_moved_away_is_refused_and_never_rebuilt() {
        for (part, reason) in [
            (SPOOL, "spool"),
            (SINK, "sink"),
            ("records", "stores"),
            ("blobs", "stores"),
        ] {
            let case = Case::new("serve-setup-part");
            assert_eq!(start(&case), 0);
            let data = case.layout().data().to_path_buf();
            std::fs::rename(data.join(part), case.root().join(part)).expect("the part moves away");
            let before = support::listing(&data);
            let (stops, written) = support::written();
            let clock = StoreClock::at(START);
            let host = support::host(&clock, support::done_at_first_wait(), stops);
            assert_eq!(
                support::entry(support::line(), case.root(), host),
                1,
                "{part}"
            );
            assert_eq!(
                support::words_of(&written),
                ["starting", "unhealthy"],
                "{part}"
            );
            assert_eq!(
                support::listing(&data),
                before,
                "{part}: data is not rebuilt"
            );
            let (status, found) = support::status(&case.layout());
            assert_eq!(
                (status.as_str(), found.as_str()),
                ("unhealthy", Some(reason)),
                "{part}"
            );
            assert_eq!(
                names(&support::listing(case.layout().tod())),
                [CLIENT, DATA, HEALTH]
            );
            case.finish();
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn before_the_rename_the_process_holds_under_var_tod_the_descriptors_of_var_tod_and_the_staging_directory_alone()
     {
        let case = Case::new("serve-setup-descriptors");
        let layout = case.layout();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let staged = Arc::new(Mutex::new(None));
        let (log, at) = (Arc::clone(&seen), Arc::clone(&staged));
        let stops = support::stops(move |stop| {
            let mut log = log.lock().unwrap_or_else(PoisonError::into_inner);
            let (tod, stood) = (layout.tod(), layout.data().exists());
            let under = support::watch::descriptors_under;
            match stop {
                Stop::Spool => log.push(("spool", under(tod), None, stood)),
                Stop::Dropped(path) => {
                    *at.lock().unwrap_or_else(PoisonError::into_inner) = Some(path.to_path_buf());
                    log.push(("dropped", under(tod), None, stood));
                }
                Stop::Renamed => {
                    let names = support::listing(&layout.data().join("records"));
                    let engine = names.iter().filter(|(name, _)| name.contains('-')).count();
                    log.push(("renamed", under(tod), Some(engine), stood));
                }
                _ => {}
            }
        });
        let clock = StoreClock::at(START);
        let host = support::host(&clock, support::done_at_first_wait(), stops);
        assert_eq!(support::entry(support::line(), case.root(), host), 0);
        let seen = seen.lock().unwrap_or_else(PoisonError::into_inner).clone();
        assert_eq!(seen.len(), 3, "{seen:?}");
        let staging = staged
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let staging = staging.expect("the staging directory");
        let (_, at_spool, _, data_stood) = &seen[0];
        assert!(
            at_spool
                .iter()
                .any(|held| held.starts_with(&staging) && *held != staging)
                && !data_stood,
            "the control: the open parts hold descriptors: {seen:?}"
        );
        let (tod, data) = (
            case.layout().tod().to_path_buf(),
            case.layout().data().to_path_buf(),
        );
        assert_eq!(
            &seen[1..],
            [
                (
                    "dropped",
                    vec![tod.clone(), tod.clone(), staging],
                    None,
                    false
                ),
                ("renamed", vec![tod.clone(), tod, data], Some(0), true)
            ]
        );
        case.finish();
    }

    #[test]
    fn a_failed_rename_ends_unhealthy_and_leaves_the_staging_directory() {
        let case = Case::new("serve-setup-rename");
        let layout = case.layout();
        let planted = layout.clone();
        let renamed = Arc::new(Mutex::new(false));
        let reached = Arc::clone(&renamed);
        let stops = support::stops(move |stop| match stop {
            Stop::Dropped(_) => {
                std::fs::create_dir(planted.data()).expect("a directory at data");
                std::fs::write(planted.data().join("planted"), "x").expect("a file in it");
            }
            Stop::Renamed => *reached.lock().unwrap_or_else(PoisonError::into_inner) = true,
            _ => {}
        });
        let clock = StoreClock::at(START);
        let host = support::host(&clock, support::done_at_first_wait(), stops);
        assert_eq!(support::entry(support::line(), case.root(), host), 1);
        let (status, reason) = support::status(&layout);
        assert_eq!(
            (status.as_str(), reason.as_str()),
            ("unhealthy", Some("stores"))
        );
        assert_eq!(
            layout.leftovers().expect("a listing"),
            1,
            "the staging directory stays"
        );
        assert!(
            !*renamed.lock().unwrap_or_else(PoisonError::into_inner),
            "the rename failed"
        );
        assert!(
            layout.data().join("planted").exists(),
            "the planted data stands"
        );
        case.finish();
    }

    #[test]
    fn leftovers_beside_a_standing_data_are_not_counted() {
        let case = Case::new("serve-setup-standing-leftovers");
        assert_eq!(start(&case), 0);
        let before = leftovers(&case, 8);
        assert_eq!(start(&case), 0);
        assert_eq!(support::status(&case.layout()), support::healthy());
        assert_eq!(support::listing(case.layout().tod()).len(), before.len());
        case.finish();
    }

    #[test]
    fn a_start_that_ends_unhealthy_prints_no_start_line() {
        let case = Case::new("serve-setup-unhealthy-line");
        leftovers(&case, 8);
        let output = support::spawn("child", CHILD, case.root(), &LINE);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let out = String::from_utf8_lossy(&output.stdout);
        assert!(!out.contains(tod::serve::STARTED), "{out}");
        let (status, reason) = support::status(&case.layout());
        assert_eq!(
            (status.as_str(), reason.as_str()),
            ("unhealthy", Some("stores")),
            "the child's last line"
        );
        case.finish();
    }
}

mod sv_10_one_scope_one_cursor_one_commit {
    use super::*;
    use tod_core::ports::record_store::{Record, RecordKind, RecordStore};
    use tod_core::records::{CompartmentId, DestinationId, Key};
    use tod_store_sqlite::SqliteStore;

    fn registration(
        records: &dyn RecordStore,
    ) -> (
        Vec<tod_core::ports::record_store::Versioned>,
        Vec<tod_core::ports::record_store::Versioned>,
    ) {
        let scopes = records.scan(RecordKind::Scope).expect("a scan");
        let cursors = records.scan(RecordKind::SourceCursor).expect("a scan");
        (scopes, cursors)
    }

    #[test]
    fn after_the_put_the_store_holds_no_scope_and_no_cursor() {
        let case = Case::new("serve-register-put");
        let clock = StoreClock::at(START);
        let staging = Arc::new(Mutex::new(None));
        let read = Arc::new(Mutex::new(None));
        let (at, seen, store_clock) = (Arc::clone(&staging), Arc::clone(&read), clock.clone());
        let stops = support::stops(move |stop| match stop {
            Stop::Staging(path) => {
                *at.lock().unwrap_or_else(PoisonError::into_inner) = Some(path.to_path_buf())
            }
            Stop::BlobPut => {
                let dir = at
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone()
                    .expect("the staging path");
                let records = SqliteStore::open(&dir.join("records"), store_clock.host())
                    .expect("a second handle");
                let found = registration(&records);
                let compartments = support::listing(&dir.join("blobs"))
                    .iter()
                    .filter(|(name, _)| name.len() == 35 && name.ends_with(".db"))
                    .count();
                *seen.lock().unwrap_or_else(PoisonError::into_inner) =
                    Some((found.0.len(), found.1.len(), compartments));
            }
            _ => {}
        });
        let host = support::host(&clock, support::done_at_first_wait(), stops);
        assert_eq!(support::entry(support::line(), case.root(), host), 0);
        assert_eq!(
            *read.lock().unwrap_or_else(PoisonError::into_inner),
            Some((0, 0, 1)),
            "no scope, no cursor and the one compartment of the put"
        );
        case.finish();
    }

    #[test]
    fn a_second_start_puts_no_blob_and_changes_neither_record() {
        let case = Case::new("serve-register-twice");
        let clock = StoreClock::at(START);
        let wire = || drop(support::wired(&case, &clock));
        wire();
        let blobs = case.layout().data().to_path_buf().join("blobs");
        let first = (
            registration(&support::open_records(&case.layout(), &clock)),
            support::listing(&blobs),
        );
        let scope = support::registered(&support::open_records(&case.layout(), &clock));
        let (log, end) = (format!("{scope}.db-wal"), case.root().join("watch-end"));
        let opens = |events: &[support::watch::Event]| {
            let of_log = events
                .iter()
                .filter(|(_, bits, name)| bits & support::watch::OPEN != 0 && *name == log);
            of_log.count()
        };
        let read = || {
            let store = tod_blob_fs::FsBlobStore::open(&blobs).expect("the blob store opens");
            let empty = tod_core::records::ContentHash::of(&[]);
            let found = tod_core::ports::blob_store::BlobStore::get(
                &store,
                CompartmentId::of(scope),
                &empty,
            );
            assert_eq!(found, Ok(Some(Vec::new())), "the control reads the blob");
        };
        let watched = [blobs.clone()];
        let (_, one_read) = support::watch::during(&end, &watched, support::watch::OPEN, read);
        let start = || support::wired(&case, &clock);
        let (started, reopen) = support::watch::during(&end, &watched, support::watch::OPEN, start);
        let handle = &*started.opened.blobs;
        assert_eq!(handle.puts(), 0, "the second start puts no blob");
        let put =
            tod_core::ports::blob_store::BlobStore::put(handle, CompartmentId::of(scope), &[]);
        assert_eq!(put, Ok(tod_core::records::ContentHash::of(&[])));
        assert_eq!(handle.puts(), 1, "the control: the count counts a put");
        drop(started);
        if cfg!(target_os = "linux") {
            assert!(
                opens(&one_read) > 0,
                "the control opens the log: {one_read:?}"
            );
        }
        assert_eq!(
            opens(&reopen),
            opens(&one_read),
            "a start over a standing data opens the compartment's log as one read does: {reopen:?}"
        );
        let second = (
            registration(&support::open_records(&case.layout(), &clock)),
            support::listing(&blobs),
        );
        assert_eq!(first, second);
        let (scopes, cursors) = first.0;
        assert_eq!((scopes.len(), cursors.len()), (1, 1));
        let Record::Scope(scope) = scopes[0].record() else {
            panic!("a scope")
        };
        let Record::SourceCursor(cursor) = cursors[0].record() else {
            panic!("a cursor")
        };
        assert_eq!(scope.compartment, CompartmentId::of(scope.id));
        let blob_store = tod_blob_fs::FsBlobStore::open(&blobs).expect("the blob store opens");
        let empty = tod_core::records::ContentHash::of(&[]);
        assert_eq!(
            tod_core::ports::blob_store::BlobStore::get(&blob_store, scope.compartment, &empty),
            Ok(Some(Vec::new())),
            "the blob of no bytes stands in the scope's compartment"
        );
        assert!(
            scope.authority.can_read(scope.compartment),
            "the scope reads its own compartment"
        );
        assert_eq!(
            scope.authority.publish_set().count(),
            0,
            "the publish set is empty"
        );
        assert!(
            !scope
                .authority
                .can_publish(&DestinationId::new("private").expect("a name"))
        );
        assert_eq!(
            (cursor.scope, cursor.compartment),
            (scope.id, scope.compartment)
        );
        assert_eq!(cursor.source.as_str(), "intake");
        assert_eq!(cursor.stale_after_ms, 60_000);
        let page = tod_core::ports::record_store::PageLimit::new(64).expect("a page");
        assert_eq!(
            tod::serve::run::LIMITS,
            tod_kernel::RunLimits::new(200, 600_000, page)
        );
        let records = support::open_records(&case.layout(), &clock);
        assert!(
            records
                .get(&Key::Scope(tod_core::records::ScopeId::STORE))
                .expect("a read")
                .is_none(),
            "the store's own row is the operator's"
        );
        drop(records);
        case.finish();
    }
}

mod sv_16_the_peer_asks_twice {
    use super::*;
    use std::collections::BTreeSet;
    use tod::serve::peer::FixedPeer;
    use tod_core::ports::record_store::{RecordKind, RecordStore};
    use tod_core::ports::runner::{RunEnd, RunEvent, RunPoll, Runner, ScriptedPeer};
    use tod_core::records::{
        CompartmentId, CorrelationId, EventId, ScopeId, Serves, Task, TaskId, Timestamp,
    };
    use tod_core::run::{RunReply, RunRequest};
    use tod_core::verbs::{Step, StepEnd, WakeContext};

    #[test]
    fn the_fixed_peer_asks_for_the_context_then_commits_one_finishing_step() {
        let at = Timestamp::from_millis(START);
        for count in [0, 1, 5] {
            let runner = tod::serve::peer::runner();
            let scope = ScopeId::mint(at, 7).expect("a scope id");
            let task = TaskId::mint(at, 9).expect("a task id");
            let run = CorrelationId::mint(at, 11).expect("a run id");
            let events: Vec<EventId> = (0..count)
                .map(|draw| EventId::mint(at, draw).expect("an event id"))
                .collect();
            runner.submit(run, task).expect("the run is accepted");
            let ask = |seq| match runner.poll(run, task).expect("a poll") {
                RunPoll::Asked { seq: got, request } if got == seq => request,
                other => panic!("{other:?}"),
            };
            assert_eq!(ask(1), RunRequest::WakeContext);
            let record = Task::new(task, Serves::Goal, scope, CompartmentId::of(scope), at);
            let context =
                WakeContext::new(record, Vec::new(), Vec::new(), Vec::new(), events.clone());
            runner
                .answer(run, task, 1, RunReply::WakeContext(context.clone()))
                .expect("the answer");
            let step = Step::new(events.clone(), Vec::new(), Vec::new(), StepEnd::Finish);
            assert_eq!(ask(2), RunRequest::CommitStep(step));
            assert_eq!(
                runner.log(run),
                [
                    RunEvent::Asked(1),
                    RunEvent::Answered(1, RunReply::WakeContext(context)),
                    RunEvent::Asked(2),
                ]
            );
            runner
                .answer(run, task, 2, RunReply::Stepped)
                .expect("the answer");
            assert_eq!(
                runner.poll(run, task).expect("a poll"),
                RunPoll::Ended(RunEnd::Exited)
            );
            assert_eq!(runner.log(run), Vec::<RunEvent>::new());
        }
        assert!(matches!(
            FixedPeer.next(Some(&RunReply::Stepped)),
            tod_core::ports::runner::PeerMove::Exit
        ));
    }

    #[test]
    fn the_wired_runner_empties_the_log_of_a_stopped_run() {
        let runner = tod::serve::wire::Fixed::default().runner;
        let task = TaskId::mint(Timestamp::from_millis(START), 9).expect("a task id");
        let run = CorrelationId::mint(Timestamp::from_millis(START), 11).expect("a run id");
        runner.submit(run, task).expect("the run is accepted");
        runner.poll(run, task).expect("a poll");
        assert_eq!(runner.log(run), [RunEvent::Asked(1)]);
        runner.stop(run, task).expect("the stop");
        assert_eq!(runner.poll(run, task), Ok(RunPoll::Ended(RunEnd::Stopped)));
        assert_eq!(runner.log(run), Vec::<RunEvent>::new());
    }

    #[test]
    fn no_command_names_an_item_of_the_child_process_runner() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut found = Vec::new();
        super::sv_02_args_refused_line::sources(&src, &mut found);
        let under = |path: &str| {
            let path = Path::new(path)
                .strip_prefix(&src)
                .expect("a file under src");
            path.to_str().expect("a UTF-8 path").to_owned()
        };
        let named = |found: &[(String, String)], names: &[&str]| {
            let mut files: Vec<String> = found
                .iter()
                .filter(|(_, text)| names.iter().any(|name| text.contains(name)))
                .map(|(path, _)| under(path))
                .collect();
            files.sort();
            files
        };
        let on_the_path = [
            "main.rs",
            "cli.rs",
            "load.rs",
            "burst.rs",
            "recovery/disk.rs",
            "footprint.rs",
            "serve/run.rs",
        ];
        for file in on_the_path {
            assert!(found.iter().any(|(path, _)| under(path) == file), "{file}");
        }
        let items = [
            "tod_runner_child",
            "ChildRunner",
            "child_runner",
            "runner-child",
            "runner_child",
        ];
        let module = ["descriptors::", "mod descriptors"];
        assert_eq!(
            named(&found, &items),
            ["descriptors.rs", "peer/host.rs", "serve/agent.rs"]
        );
        let types = ["ChildRunner", "child_runner"];
        assert_eq!(named(&found, &types), ["descriptors.rs", "serve/agent.rs"]);
        assert_eq!(named(&found, &module), ["lib.rs", "serve/agent.rs"]);
        let at = |file: &str| src.join(file).display().to_string();
        let moved = [
            (at("serve/descriptors.rs"), "ChildRunner".to_owned()),
            (at("serve/lib.rs"), "mod descriptors;".to_owned()),
        ];
        assert_eq!(named(&moved, &items), ["serve/descriptors.rs"]);
        assert_eq!(named(&moved, &module), ["serve/lib.rs"]);
    }

    #[test]
    fn the_entry_takes_no_runner_and_no_peer() {
        type Entry = fn(
            Vec<OsString>,
            &Path,
            tod::serve::Host,
            tod::serve::References,
            &Path,
            tod::serve::agent::Names,
        ) -> u8;
        let entry: Entry = tod::serve::entry;
        let tod::serve::Host {
            store_clock: _,
            wait: _,
            wake: _,
            stop_asked: _,
            stops: _,
            on_launch: _,
            fns: _,
            read_deadline,
            read_wait: _,
        } = support::host(
            &StoreClock::at(START),
            support::done_at_first_wait(),
            support::no_stops(),
        );
        assert_eq!(read_deadline, tod::serve::READ_DEADLINE);
        assert_eq!(tod::serve::READ_DEADLINE, std::time::Duration::from_secs(5));
        assert_eq!(tod::serve::CLIENT_PROGRAM, "/usr/bin/aws");
        let tod::serve::References {
            key: _,
            chain: _,
            anchor: _,
        } = support::references();
        let _ = entry;
    }

    #[test]
    fn three_arrivals_each_end_as_one_event_handled_under_one_task_done() {
        let case = Case::new("serve-three");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        support::append(&case.layout(), &["a", "b", "c"]);
        assert_eq!(start(&case), 0);
        let records = support::open_records(&case.layout(), &clock);
        support::ended(&records, 3);
        support::delivered(&case.layout(), &clock, &["a", "b", "c"]);
        let tasks = support::tasks(&records);
        let bound: BTreeSet<_> = support::events(&records)
            .iter()
            .map(|event| event.task.expect("a bound event"))
            .collect();
        assert_eq!(
            bound,
            tasks.iter().map(|task| task.id).collect(),
            "each event stands under its own task"
        );
        assert!(
            tasks.iter().all(|task| task.grants_since_step == 0),
            "{tasks:?}"
        );
        for kind in [
            RecordKind::Operation,
            RecordKind::Wait,
            RecordKind::Note,
            RecordKind::Spend,
        ] {
            assert_eq!(records.scan(kind).expect("a scan").len(), 0, "{kind:?}");
        }
        let held: Vec<usize> = support::versioned(&records).iter().map(Vec::len).collect();
        let expected = RecordKind::ALL.map(|kind| match kind {
            RecordKind::Scope | RecordKind::SourceCursor => 1,
            RecordKind::Event | RecordKind::Task => 3,
            RecordKind::TraceEntry => 6,
            RecordKind::Connection => 2,
            _ => 0,
        });
        assert_eq!(
            held, expected,
            "the rows of each kind, two trace rows a run"
        );
        drop(records);
        case.finish();
    }

    #[test]
    fn one_finishing_step_handles_zero_one_or_many_events_bound_to_one_task() {
        use tod_core::ports::record_store::{Expect, Record, Transaction};
        use tod_core::records::{EventStatus, TaskState};

        for names in [&[][..], &["a"][..], &["a", "b", "c"][..]] {
            let case = Case::new("serve-one-task");
            let clock = StoreClock::at(START);
            let layout = case.layout();
            assert_eq!(start(&case), 0);
            let records = support::open_records(&layout, &clock);
            let scope = support::registered(&records);
            let at = Timestamp::from_millis(START);
            let id = TaskId::mint(at, 9).expect("a task id");
            let task = Task::new(id, Serves::Goal, scope, CompartmentId::of(scope), at);
            records
                .commit(Transaction::new().put(Record::Task(task), Expect::Absent))
                .expect("one pending task");
            support::pause(&layout, &clock);
            let spool =
                tod_intake_spool::IntakeSpool::open(&layout.data().join(tod::serve::layout::SPOOL))
                    .expect("the case's spool");
            for name in names {
                spool
                    .append(&support::source(), &support::arrival(name).with_task(id))
                    .expect("an arrival bound to the task");
            }
            drop(spool);
            assert_eq!(start(&case), 0);
            let mut expected = support::events(&records);
            assert_eq!(expected.len(), names.len());
            for event in &mut expected {
                assert_eq!((event.task, event.status), (Some(id), EventStatus::Pending));
                event.status = EventStatus::Handled;
            }

            support::resume(&layout, &clock);
            let log = Log::default();
            let host = support::host(&clock, support::done_at_first_wait(), log.stops());
            assert_eq!(support::entry(support::line(), case.root(), host), 0);
            assert_eq!(log.steps().iter().filter(|s| finished(s)).count(), 1);
            let tasks = support::tasks(&records);
            assert!(
                matches!(&tasks[..], [task] if task.id == id && task.state == TaskState::Done),
                "{tasks:?}"
            );
            assert_eq!(support::events(&records), expected);
            drop(records);
            case.finish();
        }
    }
}

mod sv_19_the_step_reads_the_pause_first {
    use super::*;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
    use tod_core::records::{Budget, Cost, EventStatus, Key, Scope, Timestamp};

    fn run_logged(
        case: &Case,
        clock: &StoreClock,
        log: &Log,
        then: impl FnMut(usize) -> Woke + Send + 'static,
    ) -> u8 {
        let host = support::host(clock, log.wait(then), log.stops());
        support::entry(support::line(), case.root(), host)
    }

    #[test]
    fn under_the_pause_a_seeking_worker_takes_in_alone() {
        let case = Case::new("serve-pause-seek");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        support::pause(&case.layout(), &clock);
        support::append(&case.layout(), &["a", "b"]);
        let log = Log::default();
        assert_eq!(
            run_logged(&case, &clock, &log, |waits| if waits < 2 {
                Woke::Again
            } else {
                Woke::Done
            }),
            0
        );
        let seen = log.seen();
        let opening = (&seen[0], &seen[1], &seen[2]);
        assert!(
            matches!(opening, (Seen::Stepped(Stepped::Paused(first)), Seen::Stepped(Stepped::Paused(second)), Seen::Waited(_)) if first.stored == 2 && second.stored == 0),
            "a take-in that stored steps again at once: {seen:?}"
        );
        let steps = log.steps();
        assert!(
            steps
                .iter()
                .all(|stepped| matches!(stepped, Stepped::Paused(_))),
            "{steps:?}"
        );
        assert!(
            matches!(&steps[0], Stepped::Paused(took) if took.stored == 2),
            "{steps:?}"
        );
        let records = support::open_records(&case.layout(), &clock);
        let events = support::events(&records);
        assert_eq!(events.len(), 2);
        assert!(
            events
                .iter()
                .all(|event| event.status == EventStatus::Pending && event.task.is_none())
        );
        assert_eq!(support::tasks(&records).len(), 0, "no task is made");
        drop(records);
        case.finish();
    }

    #[test]
    fn a_claimable_task_stays_as_it_stands_under_the_pause_until_resume() {
        let case = Case::new("serve-pause-claimable");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        support::append(&case.layout(), &["a"]);
        let stops = support::stops(|stop| {
            if let Stop::Stepped(stepped) = stop
                && claimed(stepped)
            {
                panic!("the holder stops behind its claim");
            }
        });
        let host = support::host(&clock, support::done_at_first_wait(), stops);
        let held = catch_unwind(AssertUnwindSafe(|| {
            support::entry(support::line(), case.root(), host)
        }));
        assert!(held.is_err(), "the holder stopped at its claim");
        support::pause(&case.layout(), &clock);
        clock.advance(tod_core::verbs::LEASE_TERM_MS + 1);
        let row = |clock: &StoreClock| {
            let records = support::open_records(&case.layout(), clock);
            let tasks = records
                .scan(tod_core::ports::record_store::RecordKind::Task)
                .expect("a scan");
            assert_eq!(tasks.len(), 1);
            tasks[0].clone()
        };
        let before = row(&clock);
        let log = Log::default();
        let (layout, at, seen) = (case.layout(), clock.clone(), Arc::new(Mutex::new(None)));
        let read = Arc::clone(&seen);
        let status = run_logged(&case, &clock, &log, move |waits| {
            if waits == 1 {
                let records = support::open_records(&layout, &at);
                let tasks = records
                    .scan(tod_core::ports::record_store::RecordKind::Task)
                    .expect("a scan");
                *read.lock().unwrap_or_else(PoisonError::into_inner) = Some(tasks[0].clone());
                support::resume(&layout, &at);
                Woke::Again
            } else {
                Woke::Done
            }
        });
        assert_eq!(status, 0);
        assert_eq!(
            seen.lock().unwrap_or_else(PoisonError::into_inner).clone(),
            Some(before),
            "the task's row is equal"
        );
        let seen = log.seen();
        let first_wait = seen
            .iter()
            .position(|seen| matches!(seen, Seen::Waited(_)))
            .expect("a wait");
        assert!(
            seen[..first_wait]
                .iter()
                .all(|seen| matches!(seen, Seen::Stepped(Stepped::Paused(_)))),
            "{seen:?}"
        );
        assert!(
            log.steps().iter().any(finished),
            "the run ends after resume"
        );
        support::delivered(&case.layout(), &clock, &["a"]);
        case.finish();
    }

    #[test]
    fn a_misshapen_store_row_claims_nothing() {
        let case = Case::new("serve-pause-misshapen");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        let records = support::open_records(&case.layout(), &clock);
        let mut row = Scope::store(Timestamp::from_millis(START));
        row.budget = Budget::capped_at(Cost::from_billionths(1));
        records
            .commit(Transaction::new().put(Record::Scope(row), Expect::Absent))
            .expect("the planted row");
        drop(records);
        support::append(&case.layout(), &["a"]);
        let log = Log::default();
        let (layout, at) = (case.layout(), clock.clone());
        let unread = Arc::new(Mutex::new(None));
        let seen = Arc::clone(&unread);
        let status = run_logged(&case, &clock, &log, move |waits| match waits {
            1 => Woke::Again,
            2 => {
                let records = support::open_records(&layout, &at);
                let stored = (
                    support::events(&records).len(),
                    support::tasks(&records).len(),
                );
                *seen.lock().unwrap_or_else(PoisonError::into_inner) = Some(stored);
                let key = Key::Scope(tod_core::records::ScopeId::STORE);
                let planted = records.get(&key).expect("a read").expect("the planted row");
                let canonical = Scope::store(Timestamp::from_millis(START));
                let repair = Transaction::new()
                    .put(Record::Scope(canonical), Expect::Version(planted.version()));
                records.commit(repair).expect("the row is repaired");
                Woke::Again
            }
            _ => Woke::Done,
        });
        assert_eq!(status, 0);
        let steps = log.steps();
        assert_eq!(steps[..2], [Stepped::Unread, Stepped::Unread], "{steps:?}");
        let reports = steps.iter().filter(|stepped| **stepped == Stepped::Unread);
        assert_eq!(reports.count(), 2, "two unread steps in all: {steps:?}");
        let seen = log.seen();
        assert!(
            matches!(
                seen[..4],
                [
                    Seen::Stepped(Stepped::Unread),
                    Seen::Waited(_),
                    Seen::Stepped(Stepped::Unread),
                    Seen::Waited(_)
                ]
            ),
            "one wait behind each unread step: {seen:?}"
        );
        assert_eq!(
            *unread.lock().unwrap_or_else(PoisonError::into_inner),
            Some((0, 0)),
            "the two unread steps stored nothing"
        );
        assert!(steps[2..].iter().any(finished), "{steps:?}");
        support::delivered(&case.layout(), &clock, &["a"]);
        case.finish();
    }

    pub(super) fn misshapen() -> Record {
        let mut row = Scope::store(Timestamp::from_millis(START));
        row.budget = Budget::capped_at(Cost::from_billionths(1));
        Record::Scope(row)
    }

    #[test]
    fn a_read_that_passes_starts_the_count_again() {
        let canonical = Record::Scope(Scope::store(Timestamp::from_millis(START)));
        starts_again("serve-pause-unread-count", canonical, "idle");
    }

    #[test]
    fn a_step_under_a_pause_starts_the_count_again() {
        let mut row = Scope::store(Timestamp::from_millis(START));
        row.paused_at = Some(Timestamp::from_millis(START));
        starts_again("serve-pause-unread-paused", Record::Scope(row), "paused");
    }

    #[test]
    fn a_take_in_that_stores_starts_the_count_again() {
        let case = Case::new("serve-pause-unread-stored");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        let records = support::open_records(&case.layout(), &clock);
        let plant = Transaction::new().put(misshapen(), Expect::Absent);
        records.commit(plant).expect("the planted row");
        drop(records);
        support::append(&case.layout(), &["a"]);
        let (layout, at) = (case.layout(), clock.clone());
        let write = move |put: Record| {
            let records = support::open_records(&layout, &at);
            let key = Key::Scope(tod_core::records::ScopeId::STORE);
            let row = records.get(&key).expect("a read").expect("the row");
            let write = Transaction::new().put(put, Expect::Version(row.version()));
            records.commit(write).expect("the row is written");
        };
        let log = Log::default();
        let (logged, replant) = (log.stops(), write.clone());
        let stops = support::stops(move |stop| {
            logged(stop);
            if let Stop::Stepped(Stepped::Paused(took)) = stop
                && took.stored > 0
            {
                replant(misshapen());
            }
        });
        let wait = log.wait(move |waits| {
            if waits == 4 {
                let mut row = Scope::store(Timestamp::from_millis(START));
                row.paused_at = Some(Timestamp::from_millis(START));
                write(Record::Scope(row));
            }
            if waits < 13 { Woke::Again } else { Woke::Done }
        });
        let host = support::host(&clock, wait, stops);
        assert_eq!(support::entry(support::line(), case.root(), host), 1);
        assert_eq!(
            support::status(&case.layout()),
            support::unhealthy("stores")
        );
        let steps = log.steps();
        let kinds: Vec<&str> = steps
            .iter()
            .map(|stepped| match stepped {
                Stepped::Unread => "unread",
                Stepped::Paused(take) if take.stored == 1 => "stored",
                Stepped::Passed(_) | Stepped::Paused(_) => "other",
            })
            .collect();
        let expected = [&["unread"; 4][..], &["stored"], &["unread"; 8]].concat();
        assert_eq!(kinds, expected, "{steps:?}");
        let waits = log
            .seen()
            .iter()
            .filter(|seen| matches!(seen, Seen::Waited(_)))
            .count();
        assert_eq!(waits, 11, "no wait behind the step that stored");
        case.finish();
    }

    fn starts_again(name: &str, repaired: Record, between: &'static str) {
        let case = Case::new(name);
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        let records = support::open_records(&case.layout(), &clock);
        let plant = Transaction::new().put(misshapen(), Expect::Absent);
        records.commit(plant).expect("the planted row");
        drop(records);
        let log = Log::default();
        let (layout, at) = (case.layout(), clock.clone());
        let twelfth = Arc::new(Mutex::new(None));
        let seen = Arc::clone(&twelfth);
        let status = run_logged(&case, &clock, &log, move |waits| {
            if waits == 4 || waits == 5 {
                let records = support::open_records(&layout, &at);
                let key = Key::Scope(tod_core::records::ScopeId::STORE);
                let row = records.get(&key).expect("a read").expect("the row");
                let put = match waits {
                    4 => repaired.clone(),
                    _ => misshapen(),
                };
                let write = Transaction::new().put(put, Expect::Version(row.version()));
                records.commit(write).expect("the row is written");
            }
            if waits == 12 {
                *seen.lock().unwrap_or_else(PoisonError::into_inner) =
                    Some(support::status(&layout));
            }
            if waits < 13 { Woke::Again } else { Woke::Done }
        });
        assert_eq!(status, 1);
        assert_eq!(
            support::status(&case.layout()),
            support::unhealthy("stores")
        );
        let steps = log.steps();
        let kinds: Vec<&str> = steps
            .iter()
            .map(|stepped| match stepped {
                Stepped::Unread => "unread",
                Stepped::Passed(pass) if pass.did == PassKind::Idle => "idle",
                Stepped::Paused(take) if take.stored == 0 => "paused",
                Stepped::Passed(_) | Stepped::Paused(_) => "other",
            })
            .collect();
        let expected = [&["unread"; 4][..], &[between], &["unread"; 8]].concat();
        assert_eq!(kinds, expected, "{steps:?}");
        let waits = log
            .seen()
            .iter()
            .filter(|seen| matches!(seen, Seen::Waited(_)))
            .count();
        assert_eq!(waits, 12, "no wait behind the eighth unread step in a row");
        assert_eq!(
            *twelfth.lock().unwrap_or_else(PoisonError::into_inner),
            Some(support::healthy()),
            "the file inside the twelfth wait"
        );
        case.finish();
    }

    #[test]
    fn a_run_held_when_the_pause_lands_ends_by_its_own_finishing_step() {
        let case = Case::new("serve-pause-held");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        support::append(&case.layout(), &["a"]);
        let (layout, at) = (case.layout(), clock.clone());
        let log = Log::default();
        let logged = log.clone();
        let stops = support::stops(move |stop| {
            if let Stop::Stepped(stepped) = stop {
                logged.stops()(Stop::Stepped(stepped));
                if claimed(stepped) {
                    support::pause(&layout, &at);
                }
            }
        });
        let host = support::host(&clock, support::done_at_first_wait(), stops);
        assert_eq!(support::entry(support::line(), case.root(), host), 0);
        let steps = log.steps();
        let claim = steps.iter().position(claimed).expect("a claim");
        let end = steps.iter().position(finished).expect("the run finishes");
        assert!(
            steps[claim..end]
                .iter()
                .all(|stepped| matches!(stepped, Stepped::Passed(_))),
            "{steps:?}"
        );
        assert!(matches!(steps[end + 1], Stepped::Paused(_)), "{steps:?}");
        support::delivered(&case.layout(), &clock, &["a"]);
        case.finish();
    }

    #[test]
    fn a_held_run_passes_over_a_misshapen_store_row_that_the_step_behind_its_end_reads() {
        let case = Case::new("serve-held-unread");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        support::append(&case.layout(), &["a"]);
        let (layout, at) = (case.layout(), clock.clone());
        let log = Log::default();
        let logged = log.stops();
        let stops = support::stops(move |stop| {
            logged(stop);
            if let Stop::Stepped(stepped) = stop
                && claimed(stepped)
            {
                let records = support::open_records(&layout, &at);
                let mut row = Scope::store(Timestamp::from_millis(START));
                row.budget = Budget::capped_at(Cost::from_billionths(1));
                records
                    .commit(Transaction::new().put(Record::Scope(row), Expect::Absent))
                    .expect("the planted row");
            }
        });
        let host = support::host(&clock, log.wait(|_| Woke::Done), stops);
        assert_eq!(support::entry(support::line(), case.root(), host), 0);
        let steps = log.steps();
        let claim = steps.iter().position(claimed).expect("a claim");
        let end = steps.iter().position(finished).expect("the run finishes");
        assert!(
            steps[claim..=end]
                .iter()
                .all(|stepped| matches!(stepped, Stepped::Passed(_))),
            "the held run's steps read no store row: {steps:?}"
        );
        assert_eq!(
            steps[end + 1..],
            [Stepped::Unread],
            "the step behind the run's end reads the row: {steps:?}"
        );
        support::delivered(&case.layout(), &clock, &["a"]);
        case.finish();
    }

    #[test]
    fn one_call_site_of_the_pass_and_one_of_the_take_in_stand_under_tod_src() {
        let mut found = Vec::new();
        super::sv_02_args_refused_line::sources(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut found,
        );
        let named = |text: &str, name: &str| {
            let method = text.matches(&format!(".{name}(")).count();
            let call = format!("::{name}");
            let path = text.match_indices(&call).filter(|(at, call)| {
                let next = text[at + call.len()..].chars().next();
                !next.is_some_and(|next| next.is_alphanumeric() || next == '_')
            });
            method + path.count()
        };
        let planted = "w.pass(/* c */); Worker::pass(&mut w); let f = Worker::take_in; x::passed(); x::take_in_all();";
        assert_eq!((named(planted, "pass"), named(planted, "take_in")), (2, 1));
        let called = |text: &str, name: &str| text.matches(&format!(".{name}()")).count();
        assert_eq!(
            (called(planted, "pass"), called(planted, "take_in")),
            (0, 0)
        );
        for name in ["pass", "take_in"] {
            let sites: Vec<&str> = found
                .iter()
                .flat_map(|(path, text)| (0..named(text, name)).map(move |_| path.as_str()))
                .collect();
            assert_eq!(sites.len(), 1, "{name}: {sites:?}");
            assert!(sites[0].ends_with("serve/run.rs"), "{name}: {sites:?}");
            let calls: Vec<&str> = found
                .iter()
                .flat_map(|(path, text)| (0..called(text, name)).map(move |_| path.as_str()))
                .collect();
            assert_eq!(
                calls.len(),
                1,
                "the one site of {name} is its call: {calls:?}"
            );
            assert!(calls[0].ends_with("serve/run.rs"), "{name}: {calls:?}");
        }
        for path in ["::pass(", "::take_in("] {
            let named: Vec<&str> = found
                .iter()
                .filter(|(_, text)| text.contains(path))
                .map(|(path, _)| path.as_str())
                .collect();
            assert_eq!(named, Vec::<&str>::new(), "{path}");
        }
    }
}

mod sv_21_the_loop_waits_when_there_is_nothing_to_do {
    use super::*;
    use tod::serve::run::IDLE;

    #[test]
    fn over_an_empty_spool_each_step_is_followed_by_one_wait() {
        let case = Case::new("serve-wait-empty");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        let log = Log::default();
        let host = support::host(
            &clock,
            log.wait(|waits| if waits < 3 { Woke::Again } else { Woke::Done }),
            log.stops(),
        );
        assert_eq!(support::entry(support::line(), case.root(), host), 0);
        let seen = log.seen();
        assert_eq!(seen.len(), 6, "{seen:?}");
        assert_eq!(IDLE, std::time::Duration::from_millis(5_000));
        for (at, seen) in seen.iter().enumerate() {
            let expected = if at % 2 == 0 { "step" } else { "wait" };
            let got = match seen {
                Seen::Waited(period) => {
                    assert_eq!(*period, IDLE, "the wait lasts the idle period");
                    "wait"
                }
                Seen::Stepped(stepped) if support::idle(stepped) => "step",
                Seen::Stepped(_) => "busy",
            };
            assert_eq!(got, expected, "{at}: {seen:?}");
        }
        case.finish();
    }

    #[test]
    fn with_three_arrivals_the_first_wait_follows_the_third_runs_end() {
        let case = Case::new("serve-wait-three");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        support::append(&case.layout(), &["a", "b", "c"]);
        let log = Log::default();
        let host = support::host(&clock, log.wait(|_| Woke::Done), log.stops());
        assert_eq!(support::entry(support::line(), case.root(), host), 0);
        let seen = log.seen();
        let waited = seen
            .iter()
            .position(|seen| matches!(seen, Seen::Waited(_)))
            .expect("a wait");
        let ends: Vec<usize> = seen
            .iter()
            .enumerate()
            .filter(|(_, seen)| matches!(seen, Seen::Stepped(stepped) if finished(stepped)))
            .map(|(at, _)| at)
            .collect();
        assert_eq!(ends.len(), 3, "{seen:?}");
        assert!(waited > ends[2], "{seen:?}");
        assert!(
            seen[..waited - 1]
                .iter()
                .all(|seen| matches!(seen, Seen::Stepped(stepped) if !support::idle(stepped))),
            "{seen:?}"
        );
        support::delivered(&case.layout(), &clock, &["a", "b", "c"]);
        case.finish();
    }

    fn logged(case: &Case, clock: &StoreClock) -> Vec<Seen> {
        let log = Log::default();
        let host = support::host(clock, log.wait(|_| Woke::Done), log.stops());
        assert_eq!(support::entry(support::line(), case.root(), host), 0);
        log.seen()
    }

    #[test]
    fn a_page_of_repeats_ahead_of_a_new_delivery_is_followed_by_no_wait() {
        let case = Case::new("serve-wait-repeats");
        let (layout, clock) = (case.layout(), StoreClock::at(START));
        assert_eq!(start(&case), 0);
        support::append(&layout, &["a"]);
        assert_eq!(start(&case), 0);
        support::delivered(&layout, &clock, &["a"]);
        let page = vec!["a"; tod::serve::run::PAGE.get()];

        support::append(&layout, &[&page[..], &["b"]].concat());
        let seen = logged(&case, &clock);
        assert!(
            matches!(&seen[..2], [Seen::Stepped(first), Seen::Stepped(second)]
                if support::idle(first) && claimed(second)),
            "the pass behind the page of repeats follows with no wait: {seen:?}"
        );
        let waits = seen.iter().filter(|seen| matches!(seen, Seen::Waited(_)));
        assert_eq!(waits.count(), 1, "{seen:?}");
        assert!(
            matches!(&seen[seen.len() - 2..], [Seen::Stepped(last), Seen::Waited(period)]
                if support::idle(last) && *period == IDLE),
            "an idle step that leaves the cursor where it stood takes the wait: {seen:?}"
        );
        support::delivered(&layout, &clock, &["a", "b"]);

        support::append(&layout, &page);
        let seen = logged(&case, &clock);
        assert!(
            matches!(&seen[..], [Seen::Stepped(only), Seen::Waited(_)] if support::idle(only)),
            "a cursor that reached the spool's last position takes the wait: {seen:?}"
        );

        support::pause(&layout, &clock);
        support::append(&layout, &[&page[..], &["c"]].concat());
        let stored: Vec<Option<usize>> = logged(&case, &clock)
            .iter()
            .map(|seen| match seen {
                Seen::Stepped(Stepped::Paused(took)) => Some(took.stored),
                Seen::Stepped(other) => panic!("a step under the pause: {other:?}"),
                Seen::Waited(_) => None,
            })
            .collect();
        assert_eq!(
            stored,
            [Some(0), Some(1), Some(0), None],
            "under the pause the take-in behind the page of repeats follows with no wait"
        );
        case.finish();
    }
}

mod sv_22_alerts_on_a_period_of_store_time {
    use super::*;
    use tod::serve::run::ALERTS_MS;
    use tod_core::ports::record_store::{RecordKind, RecordStore};
    use tod_core::records::{Alert, Key};

    #[test]
    fn the_old_work_note_stands_at_the_first_call_past_the_threshold() {
        let case = Case::new("serve-alerts");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        support::pause(&case.layout(), &clock);
        support::append(&case.layout(), &["a"]);
        let schedule = [30_000, 60_000, 89_999, 90_000];
        let (advanced, layout) = (clock.clone(), case.layout());
        let wait = Box::new(move |_| {
            let at = advanced.now() - START;
            match schedule.iter().find(|next| **next > at) {
                Some(next) => {
                    advanced.advance(next - at);
                    Woke::Again
                }
                None => Woke::Done,
            }
        });
        let notes = Arc::new(Mutex::new(Vec::new()));
        let (seen, read) = (Arc::clone(&notes), clock.clone());
        let stops = support::stops(move |stop| {
            if let Stop::Stepped(stepped) = stop
                && support::idle(stepped)
            {
                let records = support::open_records(&layout, &read);
                let count = records.scan(RecordKind::Note).expect("a scan").len();
                let key = Key::SourceCursor(support::source());
                let row = records.get(&key).expect("a read").expect("the cursor");
                let tod_core::ports::record_store::Record::SourceCursor(cursor) = row.into_record()
                else {
                    panic!("a cursor")
                };
                let old = cursor.pending_alert_at.map(|onset| {
                    let alert = Alert::OldWork {
                        source: support::source(),
                        onset,
                    };
                    let id = alert.id().expect("a note id");
                    records.get(&Key::Note(id)).expect("a read").is_some()
                });
                seen.lock().unwrap_or_else(PoisonError::into_inner).push((
                    read.now() - START,
                    count,
                    old,
                ));
            }
        });
        let host = support::host(&clock, wait, stops);
        assert_eq!(support::entry(support::line(), case.root(), host), 0);
        let notes = notes.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let at = |time: u64| {
            notes
                .iter()
                .find(|(at, ..)| *at == time)
                .copied()
                .unwrap_or_else(|| panic!("{time}: {notes:?}"))
        };
        let paused = at(0).1;
        for time in [30_000, 60_000, 89_999] {
            assert_eq!(at(time).1, paused, "no note at T + {time}: {notes:?}");
            assert_eq!(at(time).2, None, "{notes:?}");
        }
        assert_eq!(
            at(90_000).1,
            paused + 1,
            "exactly one note at T + 90,000: {notes:?}"
        );
        assert_eq!(
            at(90_000).2,
            Some(true),
            "the old-work note stands: {notes:?}"
        );
        assert_eq!(ALERTS_MS, 30_000);
        case.finish();
    }

    #[test]
    fn the_first_step_of_a_start_raises_the_alerts() {
        let case = Case::new("serve-alerts-first");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        support::pause(&case.layout(), &clock);
        support::append(&case.layout(), &["a"]);
        let host = support::host(&clock, support::done_at_first_wait(), support::no_stops());
        assert_eq!(support::entry(support::line(), case.root(), host), 0);
        clock.advance(60_001);
        let first = Arc::new(Mutex::new(None));
        let (seen, layout, read) = (Arc::clone(&first), case.layout(), clock.clone());
        let stops = support::stops(move |stop| {
            if let Stop::Stepped(_) = stop {
                let records = support::open_records(&layout, &read);
                let key = Key::SourceCursor(support::source());
                let row = records.get(&key).expect("a read").expect("the cursor");
                let tod_core::ports::record_store::Record::SourceCursor(cursor) = row.into_record()
                else {
                    panic!("a cursor")
                };
                let mut first = seen.lock().unwrap_or_else(PoisonError::into_inner);
                first.get_or_insert(cursor.pending_alert_at.is_some());
            }
        });
        let host = support::host(&clock, support::done_at_first_wait(), stops);
        assert_eq!(support::entry(support::line(), case.root(), host), 0);
        let first = *first.lock().unwrap_or_else(PoisonError::into_inner);
        assert_eq!(
            first,
            Some(true),
            "the old-work alert stands at the first step"
        );
        case.finish();
    }
}

mod an_effect_refused_for_a_missing_payload {
    use super::*;
    use serde_json::{Value, json};
    use std::collections::BTreeSet;
    use tod::serve::endpoints::{Endpoints, Sink, handler};
    use tod::serve::losses::LossLog;
    use tod::serve::run::{Faults, Stepper};
    use tod::serve::setup::Opened;
    use tod::serve::wire::{self, Wired};
    use tod_core::ports::blob_store::BlobStore;
    use tod_core::ports::clock::InMemoryClock;
    use tod_core::ports::compute::Compute;
    use tod_core::ports::record_store::RecordKind;
    use tod_core::ports::runner::InMemoryRunner;
    use tod_core::records::{
        Alert, AlertKind, CompartmentId, ContentHash, Event, EventId, EventStatus, Task, TaskId,
        TaskState, Timestamp, WorkerId,
    };
    use tod_kernel::{Kernel, KernelError, RequestKind, StandingAlert, Turn};
    use unheld::Made;

    type Stage = Box<dyn FnOnce() + Send>;

    struct Watch<M = Made> {
        clock: StoreClock,
        opened: Arc<Opened>,
        kernel: Kernel,
        made: M,
        address: std::net::SocketAddr,
        client: Arc<rustls::ClientConfig>,
        compute: Arc<dyn Compute>,
        passes: Mutex<Vec<(PassKind, Value)>>,
        /// Each line that the writer of the lost keys wrote, in its order.
        log: Mutex<std::sync::mpsc::Receiver<String>>,
    }

    impl<M> Watch<M> {
        /// Waits for the next `count` lines of the log and returns them in the order of their text.
        fn logged(&self, count: usize) -> Vec<String> {
            let log = self.log.lock().unwrap_or_else(PoisonError::into_inner);
            let next = |_| log.recv_timeout(support::DEADLINE).expect("a line");
            let mut lines = Vec::from_iter((0..count).map(next));
            lines.sort_unstable();
            lines
        }

        fn unheld(&self) -> Vec<StandingAlert> {
            let mut alerts = self.kernel.status().expect("the fleet's status").alerts;
            alerts.retain(|one| one.alert.kind() == AlertKind::OperationUnheld);
            alerts
        }

        fn notes(&self) -> usize {
            support::rows(&*self.opened.records, RecordKind::Note).len()
        }

        fn health(&self) -> Value {
            let answer = support::exchange(self.address, &self.client, &support::admitted());
            support::document(&answer)
        }

        fn ran(&self, word: &str, task: Option<TaskId>) -> Vec<Value> {
            let mut asked = json!({"v": 1, "command": word});
            if let Some(task) = task {
                asked["task"] = task.to_string().into();
            }
            let asked = support::post("/v1/operator", asked.to_string().as_bytes());
            let answer = support::exchange(self.address, &self.client, &asked);
            let ran = support::document(&answer);
            assert_eq!(
                (&ran["exit"], &ran["err"]),
                (&json!(0), &json!([])),
                "{ran}"
            );
            ran["out"].as_array().expect("the lines").clone()
        }

        fn since(&self) -> (Vec<PassKind>, Vec<[Value; 2]>) {
            let mut passes = self.passes.lock().unwrap_or_else(PoisonError::into_inner);
            let passes = std::mem::take(&mut *passes).into_iter();
            passes.map(|(did, document)| (did, told(&document))).unzip()
        }
    }

    fn told(document: &Value) -> [Value; 2] {
        ["status", "reason"].map(|name| document.get(name).expect(name).clone())
    }

    fn healthy() -> [Value; 2] {
        [json!("healthy"), Value::Null]
    }

    fn degraded() -> [Value; 2] {
        [json!("degraded"), json!("operations_unheld")]
    }

    fn refused_run() -> [PassKind; 5] {
        [
            PassKind::Claimed,
            PassKind::Started,
            PassKind::Relayed(Turn {
                request: RequestKind::RequestEffect,
                refused: Some(KernelError::PayloadMissing),
                dispatched: true,
            }),
            PassKind::Ended(EndCause::PeerGone),
            PassKind::Idle,
        ]
    }

    fn looped(
        case: &Case,
        clock: &StoreClock,
        made: impl FnOnce(&Opened) -> Made,
        stages: impl FnOnce(&Arc<Watch>) -> Vec<Stage>,
    ) -> Arc<Watch> {
        looped_over(case, clock, (unheld::runner(), support::SPIN), made, stages)
    }

    fn looped_over<M: Send + Sync + 'static>(
        case: &Case,
        clock: &StoreClock,
        (runner, spin): (Arc<InMemoryRunner>, usize),
        made: impl FnOnce(&Opened) -> M,
        stages: impl FnOnce(&Arc<Watch<M>>) -> Vec<Stage>,
    ) -> Arc<Watch<M>> {
        let keys = support::keys();
        let Wired {
            layout,
            mut health,
            opened,
            fixed,
            clock: host_clock,
            entropy,
            producer,
            listener,
            lock,
            ..
        } = support::wired_with(case.root(), clock, &keys);
        health.write(Status::Healthy).expect("the settled line");
        let made = made(&opened);
        let mut ports = wire::service_ports(&opened, &fixed, host_clock, entropy);
        let faults = Faults::of(&opened, &producer);
        let stepper = Stepper::new(ports.clone(), runner).expect("a worker");
        let mut board = support::board(&stepper, &health, &opened.spool);
        let (line, log) = std::sync::mpsc::channel();
        let kept = LossLog::over(move |bytes| {
            let _ = line.send(String::from_utf8_lossy(bytes).into_owned());
            Ok(bytes.len())
        });
        board.log = Some(kept.expect("the writer's thread"));
        let zero = Timestamp::from_millis(0);
        ports.clock = Arc::new(InMemoryClock::new(zero));
        let shown = board.shown.clone();
        let endpoints = Endpoints {
            producer,
            spool: Arc::clone(&opened.spool),
            wake: Arc::new(|| {}),
            stops: support::no_stops(),
            shown: shown.clone(),
            ports: ports.clone(),
            root: case.root().to_path_buf(),
            sink: Sink::new(&layout, &opened),
            settled: Arc::new(true.into()),
        };
        let address = listener.address();
        let serving = listener.serve(handler(endpoints));
        let serving = serving.expect("the workers start");
        let compute = ports.compute.clone();
        let watch = Arc::new(Watch {
            clock: clock.clone(),
            opened: Arc::new(opened),
            kernel: Kernel::new(ports, WorkerId::mint(zero, 1).expect("a worker id")),
            made,
            address,
            client: support::client(&keys, true),
            compute,
            passes: Mutex::default(),
            log: Mutex::new(log),
        });
        let mut stages = stages(&watch).into_iter();
        let wait = Box::new(move |_| match stages.next() {
            Some(stage) => {
                stage();
                Woke::Again
            }
            None => Woke::Done,
        });
        let seen = Arc::clone(&watch);
        let stops = support::stops(move |stop| {
            if let Stop::Stepped(Stepped::Passed(pass)) = stop {
                let document = serde_json::from_slice(&shown.bytes()).expect("a document");
                let mut passes = seen.passes.lock().unwrap_or_else(PoisonError::into_inner);
                passes.push((pass.did.clone(), document));
            }
        });
        let (wait, stops) = support::guarded_within(spin, wait, stops);
        let status = support::looped(stepper, &faults, wait, &stops, &mut health, &board);
        assert_eq!(status, 0, "the loop ends at its last wait");
        let until = std::time::Instant::now() + support::DEADLINE;
        assert!(board.log.is_some_and(|log| log.close(until)), "each line");
        drop((serving, lock));
        watch
    }

    struct Lost {
        events: Vec<EventId>,
        file: std::path::PathBuf,
    }

    impl Lost {
        fn is_sound(nth: usize) -> bool {
            nth % 7 == 6
        }

        fn taken_in(opened: &Opened, case: &Case) -> Self {
            let ids: Vec<_> = (0..35).map(|nth| format!("delivery-{nth}")).collect();
            let (spool, source) = (&opened.spool, support::source());
            for id in &ids {
                let appended = spool.append(&source, &support::arrival(id));
                appended.expect("the append returns");
            }
            let (records, blobs) = (opened.records.clone(), opened.blobs.clone());
            let mut ports = tod::operator::ports(records, blobs);
            ports.intake = spool.clone();
            let taker = WorkerId::mint(Timestamp::from_millis(START), 2).expect("a worker id");
            let taken = Kernel::new(ports, taker).intake(&source, 64);
            let events = taken.expect("the take-in").stored;
            let home = CompartmentId::of(support::registered(&*opened.records));
            let file = case
                .layout()
                .data()
                .join(format!("blobs/{}.db", home.scope()));
            let made = Self { events, file };
            for nth in (0..ids.len()).filter(|nth| !Self::is_sound(*nth)) {
                let hash = ContentHash::of(support::arrival(&ids[nth]).payload());
                made.stored("DELETE FROM blob WHERE hash = ?1", &hash);
            }
            made
        }

        fn stored(&self, act: &str, hash: &ContentHash) {
            let file = support::standing_db(&self.file);
            assert_eq!(file.execute(act, [hash.as_bytes()]), Ok(1), "{act}");
        }

        fn rows(&self, opened: &Opened, sound: bool) -> Vec<(Event, Task)> {
            let events = support::events(&*opened.records);
            let tasks = support::tasks(&*opened.records);
            let placed = self.events.iter().enumerate();
            let chosen = placed.filter(|(nth, _)| Self::is_sound(*nth) == sound);
            let mut rows = Vec::from_iter(chosen.map(|(_, id)| {
                let event = events.iter().find(|one| one.id == *id).expect("the event");
                let task = tasks.iter().find(|one| Some(one.id) == event.task);
                (event.clone(), task.expect("its task").clone())
            }));
            rows.sort_by_key(|(event, _)| event.id);
            rows
        }
    }

    /// The places in `lost` of the three tasks that a walk over equal lease ends meets first.
    fn first_walked(lost: &[(Event, Task)]) -> [usize; 3] {
        let mut places: Vec<_> = (0..lost.len()).collect();
        places.sort_by_key(|&nth| lost[nth].1.id);
        [places[0], places[1], places[2]]
    }

    fn lines_of(lost: &[(Event, Task)], but: &[usize]) -> Vec<Value> {
        let line = |(_, (event, task)): (usize, &(Event, Task))| {
            json!(format!(
                "alert kind=unheld subject={} onset_ms={START} recorded=yes \
                 reason=payload_missing event={} \
                 cancel=tod_cancel_through_the_front_or_with_service_stopped",
                task.id, event.id
            ))
        };
        let rows = lost.iter().enumerate().filter(|(n, _)| !but.contains(n));
        rows.map(line).collect()
    }

    fn unheld_lines<M>(watch: &Watch<M>) -> Vec<Value> {
        let mut lines = watch.ran("status", None);
        lines.retain(|line| line.as_str().is_some_and(|line| line.contains("=unheld ")));
        lines
    }

    /// The case holds the findings 504 and 508.
    #[test]
    fn no_session_starts_over_a_lost_payload_and_each_event_has_one_alert_and_two_ways_out() {
        let case = Case::new("serve-lost-payloads");
        let clock = StoreClock::at(START);
        let asked = Arc::new(Mutex::new(Vec::new()));
        let runner = InMemoryRunner::default();
        let log = Arc::clone(&asked);
        runner.on_submit(Box::new(move |task| {
            let mut asked = log.lock().unwrap_or_else(PoisonError::into_inner);
            asked.push(task);
            Box::new(tod::serve::peer::FixedPeer)
        }));
        let runner = Arc::new(runner);
        let sessions = move || {
            let asked = asked.lock().unwrap_or_else(PoisonError::into_inner);
            asked.clone()
        };
        let made = |opened: &Opened| Lost::taken_in(opened, &case);
        let at_first = sessions.clone();
        let stages = |watch: &Arc<Watch<Lost>>| -> Vec<Stage> {
            let mut stages: Vec<Stage> = Vec::new();
            for _ in 0..10 {
                let watch = Arc::clone(watch);
                stages.push(Box::new(move || watch.clock.advance(30_000)));
            }
            let [first, between, second] = [(); 3].map(|()| Arc::clone(watch));
            stages.push(Box::new(move || {
                let sound = first.made.rows(&first.opened, true);
                let done = |(event, task): &(Event, Task)| {
                    (event.status, task.state) == (EventStatus::Handled, TaskState::Done)
                };
                assert!(sound.iter().all(done), "{sound:?}");
                let sound: BTreeSet<_> = sound.iter().map(|(_, task)| task.id).collect();
                let asked = at_first();
                assert_eq!(asked.len(), 5, "one session for each sound task");
                assert_eq!(BTreeSet::from_iter(asked), sound);
                let lost = first.made.rows(&first.opened, false);
                assert!(lost.iter().all(|(_, task)| task.grants_since_step == 1));
                let noted = |(event, task): &(Event, Task)| {
                    let (task, event, onset) = (task.id, event.id, event.created_at);
                    StandingAlert::new(Alert::EventUnheld { task, onset, event }, true)
                };
                assert_eq!(first.unheld(), lost.iter().map(noted).collect::<Vec<_>>());
                assert_eq!(unheld_lines(&first), lines_of(&lost, &[]));
                assert_eq!(first.since().1.last(), Some(&degraded()));
                let [unread, _, again] = first_walked(&lost);
                let put = "INSERT INTO blob (hash, data) VALUES (?1, X'00')";
                first.made.stored(put, &lost[unread].0.payload_hash);
                let (id, before) = (lost[again].0.delivery_id.key().as_str(), first.notes());
                let posted = support::post("/v1/intake", support::arrival(id).payload());
                let posted = support::exchange(first.address, &first.client, &posted);
                assert_eq!(support::parts(&posted).0, "HTTP/1.1 202 Accepted");
                assert_eq!(before, 31, "beside the old-work alert's note");
            }));
            stages.push(Box::new(move || {
                let lost = between.made.rows(&between.opened, false);
                let again = first_walked(&lost)[2];
                assert_eq!(lost[again].0.status, EventStatus::Pending);
                let lines = lines_of(&lost, &[again]);
                assert_eq!(unheld_lines(&between), lines, "behind the take-in alone");
            }));
            stages.push(Box::new(move || {
                let (did, _) = second.since();
                let asks = PassKind::Relayed(Turn {
                    request: RequestKind::WakeContext,
                    refused: None,
                    dispatched: false,
                });
                let run = [
                    PassKind::Idle,
                    PassKind::Claimed,
                    PassKind::Started,
                    asks,
                    PassKind::Ended(EndCause::Finished),
                    PassKind::Idle,
                ];
                assert_eq!(did, run, "one session, behind the unread payload");
                let lost = || second.made.rows(&second.opened, false);
                let [_, ended, again] = first_walked(&lost());
                second.ran("cancel", Some(lost()[ended].1.id));
                assert_eq!(unheld_lines(&second), lines_of(&lost(), &[again, ended]));
                assert_eq!(lost()[ended].0.status, EventStatus::Pending);
            }));
            stages
        };
        let steps = 30 * 2 + 5 * 4 + 1;
        let played = (Arc::clone(&runner), steps);
        let first = looped_over(&case, &clock, played, made, stages);
        let notes = first.notes();
        let lost = Arc::into_inner(first).expect("the first loop's end").made;
        clock.advance(30_000);
        let played = (runner, support::SPIN);
        let twice = |_: &Arc<Watch<Lost>>| -> Vec<Stage> { vec![Box::new(|| ())] };
        let second = looped_over(&case, &clock, played, |_| lost, twice);
        let walked = [const { PassKind::Idle }; 2];
        assert_eq!(second.since().0, walked, "a second start");
        let mut rows = second.made.rows(&second.opened, false);
        rows.retain(|(_, task)| task.state == TaskState::Cancelled);
        assert_eq!(rows[0].0.status, EventStatus::Handled);
        assert_eq!((second.notes(), sessions().len()), (notes, 6));
        drop(second);
        case.finish();
    }

    #[test]
    fn the_first_refused_dispatch_raises_one_alert_and_a_cancel_ends_it() {
        let case = Case::new("serve-unheld");
        let (clock, layout) = (StoreClock::at(START), case.layout());
        let file = move || support::status(&layout);
        let stages = |watch: &Arc<Watch>| -> Vec<Stage> {
            assert_eq!(watch.unheld(), [], "no alert ahead of the first claim");
            assert_eq!(watch.notes(), 0, "no note ahead of the first claim");
            let text = tod_core::records::ContentHash::of(b"tod alert v1: operation unheld");
            let text = watch
                .opened
                .blobs
                .get(watch.made.operation.compartment, &text);
            assert_eq!(text, Ok(None), "no text ahead of the first claim");
            let row = watch.made.row(&*watch.opened.records);
            let standing = [StandingAlert::new(watch.made.alert(), true)];
            let [first, second, third, last] = [(); 4].map(|()| Arc::clone(watch));
            let (listed, before) = (standing.clone(), file.clone());
            vec![
                Box::new(move || {
                    let (did, words) = first.since();
                    assert_eq!(did, refused_run(), "the run ends as landed");
                    assert_eq!(words, vec![healthy(); 5], "no period has passed");
                    let made = &first.made;
                    let (scope, home) = (made.operation.scope, made.operation.compartment);
                    let note = made
                        .alert()
                        .note(scope, home, Timestamp::from_millis(START));
                    let held = made.note(&*first.opened.records);
                    assert_eq!(held, note, "the note of the alert's id");
                    let text = note.map(|note| first.opened.blobs.get(home, &note.body));
                    let text = text.expect("the note").expect("a read");
                    assert_eq!(
                        text.as_deref(),
                        Some(&b"tod alert v1: operation unheld"[..])
                    );
                    assert_eq!(first.notes(), 2, "beside the old-work alert's note");
                    assert_eq!(first.unheld(), listed);
                    first.clock.advance(30_000);
                }),
                Box::new(move || {
                    let (did, words) = second.since();
                    assert_eq!((did, words), (vec![PassKind::Idle], vec![degraded()]));
                    assert_eq!(told(&second.health()), degraded(), "the answer of 200");
                    assert_eq!(before(), support::healthy(), "the file's word");
                    second.clock.advance(1);
                }),
                Box::new(move || {
                    let (did, words) = third.since();
                    assert_eq!(did, refused_run(), "a second refused dispatch");
                    assert_eq!(words, vec![degraded(); 5], "at every pass between");
                    assert_eq!(third.notes(), 2, "no second note");
                    assert_eq!(third.unheld(), standing);
                    let mut lines = third.ran("status", None);
                    let old = lines[2].as_str().expect("a line");
                    assert!(old.starts_with("alert kind=pending "), "{old}");
                    assert_eq!(lines.remove(3), third.made.line());
                    let task = third.made.operation.task;
                    let line = format!("task id={task} state=cancelled");
                    assert_eq!(third.ran("cancel", Some(task)), [line]);
                    assert_eq!(third.unheld(), [], "with no pass between");
                    assert_eq!(third.ran("status", None), lines, "every other line");
                    third.clock.advance(29_999);
                }),
                Box::new(move || {
                    let (did, words) = last.since();
                    assert_eq!((did, words), (vec![PassKind::Idle], vec![healthy()]));
                    assert_eq!(told(&last.health()), healthy());
                    assert_eq!(
                        last.made.row(&*last.opened.records),
                        row,
                        "the stored operation"
                    );
                    assert!(
                        last.made.note(&*last.opened.records).is_some(),
                        "the note stands"
                    );
                    assert_eq!(file(), support::healthy(), "the file's word");
                }),
            ]
        };
        drop(looped(&case, &clock, unheld::plant, stages));
        case.finish();
    }

    #[test]
    fn a_start_over_a_root_that_holds_the_note_reads_degraded_at_its_first_pass() {
        let case = Case::new("serve-unheld-start");
        let clock = StoreClock::at(START);
        let first = looped(&case, &clock, unheld::plant, |_| Vec::new());
        assert_eq!(first.since(), (refused_run().to_vec(), vec![healthy(); 5]));
        let made = Arc::into_inner(first).expect("the first loop's end").made;
        let second = looped(&case, &clock, |_| made, |_| Vec::new());
        let (did, words) = second.since();
        assert_eq!((did, words), (vec![PassKind::Idle], vec![degraded()]));
        assert_eq!(support::status(&case.layout()), support::healthy());
        drop(second);
        case.finish();
    }

    #[test]
    fn a_paused_root_of_both_sources_tells_each_operation_and_follows_the_cancel() {
        use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
        use tod_core::records::{
            Alert, CompartmentId, EffectKind, OperationId, Serves, SourceCursor, SourceId,
        };
        let case = Case::new("serve-unheld-paused");
        let clock = StoreClock::at(START);
        let plant = |opened: &Opened| {
            let made = unheld::plant(opened);
            let first = &made.operation;
            let (scope, home) = (first.scope, first.compartment);
            let (at, mut second) = (Timestamp::from_millis(START), first.clone());
            let kind = EffectKind::new("label").expect("an effect kind");
            let to = &first.destination;
            second.id = OperationId::derive(home, first.task, Serves::Goal, &kind, to);
            second.created_at = at;
            let triage = SourceId::new("triage").expect("a source");
            let triage = SourceCursor::new(triage, 60_000, scope, CompartmentId::of(scope), at);
            let mut rows = vec![Record::SourceCursor(triage)];
            for one in [first, &second] {
                let alert = Alert::OperationUnheld {
                    task: one.task,
                    onset: one.created_at,
                    operation: one.id,
                };
                rows.extend(alert.note(scope, home, at).map(Record::Note));
            }
            rows.push(Record::Operation(second));
            let rows = rows.into_iter().fold(Transaction::new(), |rows, row| {
                rows.put(row, Expect::Absent)
            });
            opened.records.commit(rows).expect("the noted operations");
            made
        };
        let stages = |watch: &Arc<Watch>| -> Vec<Stage> {
            watch.ran("pause", None);
            let [first, second, last] = [(); 3].map(|()| Arc::clone(watch));
            let listed = |watch: &Watch| {
                let mut lines = watch.ran("status", None);
                lines.retain(|line| line.as_str().is_some_and(|line| line.contains("=unheld ")));
                lines.len()
            };
            vec![
                Box::new(move || {
                    assert_eq!(told(&first.health()), degraded(), "at a paused step");
                    assert_eq!(listed(&first), 2, "a line for each operation");
                    first.ran("cancel", Some(first.made.operation.task));
                    assert_eq!(listed(&first), 0, "behind the cancel");
                    first.clock.advance(29_999);
                }),
                Box::new(move || {
                    assert_eq!(told(&second.health()), degraded(), "inside the period");
                    second.clock.advance(1);
                }),
                Box::new(move || assert_eq!(told(&last.health()), healthy())),
            ]
        };
        let watch = looped(&case, &clock, plant, stages);
        assert_eq!(watch.since(), (vec![], vec![]), "each step stood paused");
        drop(watch);
        case.finish();
    }

    #[test]
    fn a_held_pass_hides_an_unheld_operation_until_the_delivery_is_in() {
        use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
        use tod_core::records::Key;
        let name = "an_effect_refused_for_a_missing_payload::a_held_pass_hides_an_unheld_operation_until_the_delivery_is_in";
        if support::role().is_none() {
            let case = Case::new("serve-unheld-held-pass-lines");
            let child = support::rerun(name, "held pass", case.root(), &LINE);
            let ran = support::ran_with(child, "held pass", "");
            assert_eq!(ran.status.code(), Some(0), "{ran:?}");
            let text = stderr(&ran);
            let lines = text.lines().filter_map(|line| line.rsplit(": ").next());
            let told = "no new payload is taken in while that connection stands, log_pass_held, \
                source_refuses_posts, log_pass_held, the service no longer reports a held pass, \
                operations_unheld, null";
            assert!(lines.eq(told.split(", ")), "{text}");
            let kept = case.root().join("kept");
            std::fs::write(&kept, b"").expect("a further entry");
            assert!(std::panic::catch_unwind(|| case.finish_vacant()).is_err() && kept.exists());
            std::fs::remove_file(&kept).expect("the entry goes");
            return std::fs::remove_dir(kept.parent().unwrap()).expect("an empty directory");
        }
        let case = Case::new("serve-unheld-held-pass");
        let (clock, layout) = (StoreClock::at(START - 1_000), case.layout());
        let plant = |opened: &Opened| {
            let made = unheld::plant(opened);
            let (scope, home) = (made.operation.scope, made.operation.compartment);
            let at = Timestamp::from_millis(START);
            let note = made.alert().note(scope, home, at).expect("a note");
            let noted = Transaction::new().put(Record::Note(note), Expect::Absent);
            opened.records.commit(noted).expect("the noted operation");
            made
        };
        let stages = |watch: &Arc<Watch>| -> Vec<Stage> {
            watch.ran("pause", None);
            let cursor = Key::SourceCursor(support::source());
            let cursor = watch.opened.records.get(&cursor).expect("a read");
            let Some(Record::SourceCursor(cursor)) = cursor.map(|row| row.into_record()) else {
                panic!("the source's cursor");
            };
            let at = cursor.compartment;
            let logged = watch.opened.blobs.put(at, b"a first payload");
            logged.expect("a put into the log");
            let file = format!("{}.db", at.scope());
            let file = layout.data().join("blobs").join(file);
            let reader = rusqlite::Connection::open(&file).expect("a reader");
            let begun = reader.execute_batch("BEGIN; SELECT count(*) FROM blob;");
            begun.expect("the reader's word");
            let log = std::fs::File::options()
                .write(true)
                .open(file.with_extension("db-wal"));
            log.and_then(|log| log.set_len(1 << 28))
                .expect("the log's length");
            support::append(&layout, &["a"]);
            let read = |watch: &Watch| {
                let answer = support::exchange(watch.address, &watch.client, &support::admitted());
                assert_eq!(support::parts(&answer).0, "HTTP/1.1 200 OK");
                let document = support::document(&answer);
                eprintln!("{}", document["reason"].as_str().unwrap_or("null"));
                let unread = document["sources"][0]["unread"].as_u64();
                let listed = watch
                    .ran("status", None)
                    .contains(&watch.made.line().into());
                (told(&document), unread, listed)
            };
            let post = |watch: &Watch| {
                let asked = support::post("/v1/intake", br#"{"v":1,"feed":"mail","id":"b"}"#);
                support::exchange(watch.address, &watch.client, &asked)
            };
            let spool = support::spool_file(&layout);
            let state = |reason: &str, n| ([json!("degraded"), json!(reason)], Some(n), true);
            let [first, refused, taken, second, last] = [(); 5].map(|()| Arc::clone(watch));
            vec![
                Box::new(move || {
                    assert_eq!(read(&first), state("log_pass_held", 1), "both stand");
                    spool.execute_batch("BEGIN IMMEDIATE").expect("the lock");
                    assert_eq!(post(&first), support::UNAVAILABLE);
                }),
                Box::new(move || {
                    assert_eq!(read(&refused), state("source_refuses_posts", 1));
                    assert!(post(&refused).starts_with(b"HTTP/1.1 202 Accepted\r\n"));
                }),
                Box::new(move || {
                    assert_eq!(read(&taken), state("log_pass_held", 2));
                    reader.execute_batch("COMMIT").expect("the reader's end");
                }),
                Box::new(move || {
                    let unheld = (degraded(), Some(0), true);
                    assert_eq!(read(&second), unheld, "the delivery is in");
                    second.ran("cancel", Some(second.made.operation.task));
                    second.clock.advance(30_000);
                }),
                Box::new(move || assert_eq!(read(&last), (healthy(), Some(0), false))),
            ]
        };
        let watch = looped(&case, &clock, plant, stages);
        assert_eq!(watch.since(), (vec![], vec![]), "each step stood paused");
        drop(watch);
        case.finish();
    }

    mod a_loss_beside_an_open_wait {
        use super::*;
        use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
        use tod_core::records::{DeliveryId, Key, WaitState};
        use unheld::{completion, event, job};

        /// These losses are calls with no stored command. Each other one is a pending completion with no stored payload.
        const CALLS: std::ops::RangeInclusive<u128> = 69..=71;
        const ENDED: u128 = 72;

        fn at(ms: u64) -> Timestamp {
            Timestamp::from_millis(START + ms)
        }

        /// The task and the deadline of the wait of loss `nth`.
        fn placed(nth: u128) -> (TaskId, Timestamp) {
            let (task, ends) = match nth {
                1 | 2 | ENDED => (nth, 3_600_000),
                68 | 71 => (4, 3_600_000),
                70 => (5, 60_000),
                _ => (3, 3_600_000),
            };
            (TaskId::mint(at(0), task).expect("a task id"), at(ends))
        }

        fn plant(opened: &Opened, nth: u128) {
            let open = nth != ENDED;
            unheld::lose(opened, nth, placed(nth), CALLS.contains(&nth), open);
        }

        fn provision(watch: &Watch<()>, nth: u128) {
            let (task, until) = placed(nth);
            let made = watch.compute.provision(task, until);
            let _ = made.expect("the instance of the call");
        }

        /// What the log and what `tod status` say of loss `nth`.
        fn words(nth: u128) -> [String; 2] {
            let (lost, id, more) = match CALLS.contains(&nth) {
                true => ("command", format!("wait {}", job(nth)), ""),
                false => (
                    "payload",
                    format!("event {}", event(nth)),
                    " completion=yes",
                ),
            };
            let member = id.replace(' ', "=");
            let log = format!("{lost} missing: {id}");
            [log, format!("{lost}_missing {member}{more}")]
        }

        fn read(watch: &Watch<()>) -> ([Value; 2], Vec<Value>) {
            (told(&watch.health()), unheld_lines(watch))
        }

        fn line(task: TaskId, recorded: &str, reason: &str) -> Value {
            json!(format!(
                "alert kind=unheld subject={task} onset_ms={START} recorded={recorded} \
                 reason={reason} cancel=tod_cancel_through_the_front_or_with_service_stopped"
            ))
        }

        fn named(losses: impl IntoIterator<Item = u128>) -> ([Value; 2], Vec<Value>) {
            let line = |nth| line(placed(nth).0, "no", &words(nth)[1]);
            (degraded(), losses.into_iter().map(line).collect())
        }

        /// The lines of the log for `losses` in the order of their text.
        fn lines(case: &Case, losses: impl IntoIterator<Item = u128>) -> Vec<String> {
            let blobs = case.layout().data().join("blobs");
            let head = format!("tod serve: {}: ", blobs.display());
            let line = |nth| format!("{head}{}\n", words(nth)[0]);
            let mut lines = Vec::from_iter(losses.into_iter().map(line));
            lines.sort();
            lines
        }

        /// The two losses that still stand once each other one has ended, and how the waits ended.
        fn rest(watch: &Watch<()>) {
            use WaitState::{Cancelled, Completed, Open, TimedOut};
            assert_eq!(read(watch), named([68, 71]));
            let states = [1, 2, 3, 69, 70, 68].map(|nth| {
                let row = watch.opened.records.get(&Key::Wait(job(nth)));
                match row.expect("a read").expect("a row").into_record() {
                    Record::Wait(wait) => wait.state,
                    other => panic!("{other:?}"),
                }
            });
            let ends = [Completed, Completed, Cancelled, Cancelled, TimedOut, Open];
            assert_eq!(states, ends);
            let events = support::events(&*watch.opened.records);
            let pends = |one: &Event| one.id == event(2) && one.status == EventStatus::Pending;
            assert!(events.iter().any(pends), "beside its ended wait");
        }

        #[test]
        fn each_is_named_until_it_ends_and_a_new_start_names_it_again() {
            let case = Case::new("serve-losses");
            let clock = StoreClock::at(START);
            let runner = InMemoryRunner::default();
            runner.on_submit(Box::new(|_| Box::new(tod::serve::peer::FixedPeer)));
            let played = (Arc::new(runner), support::SPIN);
            let plants = |opened: &Opened| (1..=ENDED).for_each(|nth| plant(opened, nth));
            let blobs = case.layout().data().join("blobs");
            let [ahead, behind] = [1..=68, 69..=71].map(|losses| lines(&case, losses));
            let again = lines(&case, [68, 71]);
            let stages = |watch: &Arc<Watch<()>>| -> Vec<Stage> {
                CALLS.for_each(|nth| provision(watch, nth));
                watch.ran("pause", None);
                let scope = support::registered(&*watch.opened.records);
                let file = blobs.join(format!("{scope}.db"));
                let [paused, all, next, last, later] = [(); 5].map(|()| Arc::clone(watch));
                let hash = ContentHash::of(completion("68", 68).payload());
                let stored = move |act| {
                    let ran = support::standing_db(&file).execute(act, [hash.as_bytes()]);
                    assert_eq!(ran, Ok(1), "{act}");
                };
                let other = stored.clone();
                vec![
                    Box::new(|| ()),
                    Box::new(move || {
                        assert_eq!(read(&paused), named(1..=68), "under a pause");
                        assert_eq!(paused.logged(68), ahead, "under a pause");
                        paused.ran("resume", None);
                    }),
                    Box::new(move || {
                        assert_eq!(read(&all), named(1..=71));
                        assert_eq!(all.logged(3), behind, "each call behind the pause");
                        all.ran("cancel", Some(placed(3).0));
                        let sent = [completion("1", 1), completion("whole", 2)];
                        for arrival in sent {
                            let sent = all.opened.spool.append(&support::source(), &arrival);
                            sent.expect("the append returns");
                        }
                        other("INSERT INTO blob (hash, data) VALUES (?1, X'00')");
                        all.clock.advance(30_000);
                    }),
                    Box::new(move || {
                        let held = named([2, 68, 70, 71]);
                        assert_eq!(read(&next), held, "68 over a failed read");
                        stored("DELETE FROM blob WHERE hash = ?1");
                        next.clock.advance(30_000);
                    }),
                    Box::new(move || rest(&last)),
                    Box::new(move || rest(&later)),
                ]
            };
            let watch = looped_over(&case, &clock, played.clone(), plants, stages);
            assert!(watch.log.lock().unwrap().try_recv().is_err(), "one a key");
            drop(watch);
            let stages = |watch: &Arc<Watch<()>>| -> Vec<Stage> {
                CALLS.for_each(|nth| provision(watch, nth));
                let [first, last] = [(); 2].map(|()| Arc::clone(watch));
                vec![
                    Box::new(move || {
                        assert_eq!(read(&first), named([68, 71]), "a new start");
                        assert_eq!(first.logged(2), again, "a new start");
                        first.ran("cancel", Some(placed(68).0));
                        first.clock.advance(30_000);
                    }),
                    Box::new(move || assert_eq!(read(&last), (healthy(), vec![]))),
                ]
            };
            drop(looped_over(&case, &clock, played, |_| (), stages));
            case.finish();
        }

        /// The task of the lost completion has a noted lost event and a later one with no note. Another has a lost operation.
        #[test]
        fn a_lost_completion_has_its_line_behind_the_landed_alerts_and_reads_apart_from_them() {
            let (case, clock) = (Case::new("serve-losses-mixed"), StoreClock::at(START));
            let (task, onset) = (placed(1).0, at(0));
            let made = |opened: &Opened| {
                plant(opened, 1);
                let scope = support::registered(&*opened.records);
                let home = CompartmentId::of(scope);
                let noted = event(81);
                let alert = |event| Alert::EventUnheld { task, onset, event };
                let note = alert(noted).note(scope, home, onset).expect("a note");
                let mut rows = Transaction::new().put(Record::Note(note), Expect::Absent);
                for id in [noted, event(82)] {
                    let sent = support::arrival(&id.to_string());
                    let from = DeliveryId::new(support::source(), sent.key().clone());
                    let (kind, hash) = (sent.kind().clone(), ContentHash::of(sent.payload()));
                    let mut lost = Event::new(id, from, kind, hash, scope, home, onset);
                    lost.task = Some(task);
                    rows = rows.put(Record::Event(lost), Expect::Absent);
                }
                opened.records.commit(rows).expect("the lost events");
                unheld::plant(opened)
            };
            let stages = |watch: &Arc<Watch>| -> Vec<Stage> {
                let watch = Arc::clone(watch);
                let lost = |recorded, nth| {
                    let reason = format!("payload_missing event={}", event(nth));
                    line(task, recorded, &reason)
                };
                let landed = vec![watch.made.line().into(), lost("yes", 81), lost("no", 82)];
                let lines = [landed, named([1]).1].concat();
                vec![Box::new(move || assert_eq!(unheld_lines(&watch), lines))]
            };
            drop(looped(&case, &clock, made, stages));
            case.finish();
        }

        /// The child's standard error is full from its start until its loop is over. Its one loss ends ahead of that.
        #[cfg(target_os = "linux")]
        #[test]
        fn a_standard_error_that_takes_no_byte_holds_no_step_and_gets_the_line_at_the_stop() {
            let name = "an_effect_refused_for_a_missing_payload::a_loss_beside_an_open_wait::a_standard_error_that_takes_no_byte_holds_no_step_and_gets_the_line_at_the_stop";
            let clock = StoreClock::at(START);
            if let Some((_, words)) = support::role() {
                let root = std::env::current_dir().expect("the child's working directory");
                let layout = tod::serve::layout::Layout::new(&root).expect("a layout");
                let (ticks, mut first) = (clock.clone(), true);
                let wait = Box::new(move |_| {
                    if std::mem::take(&mut first) {
                        let ports = support::operator_ports(&layout, &ticks);
                        let worker = WorkerId::mint(at(0), 2).expect("a worker id");
                        let cancelled = Kernel::new(ports, worker).cancel_task(placed(1).0);
                        cancelled.expect("the cancel");
                        ticks.advance(30_000);
                        return Woke::Again;
                    }
                    let own = std::fs::read_link("/proc/thread-self").expect("its thread");
                    println!("\n@over{}", Path::new("/").join(own).display());
                    Woke::Done
                });
                let host = support::host(&clock, wait, support::no_stops());
                let (given, client) = support::given();
                let ended =
                    tod::serve::entry(words, &root, host, given, &client, Default::default());
                std::process::exit(ended.into());
            }
            let case = Case::new("serve-losses-stalled");
            let wired = support::wired_with(case.root(), &clock, &support::keys());
            plant(&wired.opened, 1);
            drop(wired);
            let (unread, writer) = std::io::pipe().expect("a pipe");
            let filled = support::fill(&writer);
            let mut command = support::rerun(name, "stalled", case.root(), &LINE);
            let stand_in = support::StandIn::serving(&support::keys());
            support::give(&mut command, &stand_in, &support::references());
            command.stderr(writer).stdout(std::process::Stdio::piped());
            let mut child = support::Child::start(command, "stalled");
            let address = child.address().expect("the start line");
            let over = child.line(support::OUT, "@over");
            let thread = over.rsplit_once('/').expect("a path").1.parse();
            let thread = thread.expect("the id of the loop's thread");
            // The stop waits for the line behind the listener's end, so the port is free as long as it does.
            let free = || std::net::TcpListener::bind(address).is_ok();
            let waits = || free() && support::process_state(thread) == 'S';
            child.reached_alive(waits).expect("its stop waits");
            child.attach(support::ERR, unread, filled + support::CAPTURE);
            let ran = child.ended();
            assert_eq!(ran.status.code(), Some(0), "{ran:?}");
            assert_eq!(stderr(&ran).trim_start(), lines(&case, [1]).concat());
            case.finish();
        }
    }
}

mod sv_23_the_loop_exits_on_a_stores_fault {
    use super::*;
    use rusqlite::Connection;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use tod::serve::health::Status;
    use tod::serve::run::{Faults, Stepper};
    use tod::serve::wire::{self, Wired};
    use tod_core::port_error::{PortError, PortErrorKind};
    use tod_core::ports::blob_store::BlobStore;
    use tod_core::ports::intake::{Batch, Intake};
    use tod_core::ports::record_store::{Record, RecordKind, RecordStore, Transaction};
    use tod_core::records::{EventStatus, Position, SourceId};
    use tod_store_sqlite::SqliteStore;

    struct Down(Arc<AtomicUsize>);

    impl Intake for Down {
        fn read(&self, _: &SourceId, _: Position, _: usize) -> Result<Batch, PortError> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Err(PortError::new(
                PortErrorKind::Unavailable,
                "the planted intake is down",
            ))
        }

        fn ack(&self, _: &SourceId, _: Position) -> Result<(), PortError> {
            Err(PortError::new(
                PortErrorKind::Unavailable,
                "the planted intake is down",
            ))
        }

        fn last(&self, _: &SourceId) -> Result<Position, PortError> {
            Err(PortError::new(
                PortErrorKind::Unavailable,
                "the planted intake is down",
            ))
        }
    }

    fn refusing(path: &Path) -> (Connection, Arc<AtomicBool>) {
        let mut connection = Connection::open(path).expect("open the engine's file");
        let armed = Arc::new(AtomicBool::new(false));
        let hook = Arc::clone(&armed);
        connection
            .commit_hook(Some(move || hook.swap(false, Ordering::SeqCst)))
            .expect("the commit hook");
        (connection, armed)
    }

    enum Plant {
        Nothing,
        Records,
        RecordsAtBusy,
        RecordsAtWait,
        RecordsAtDone,
        Blobs,
        BlobsAtWait,
        BlobsAtDone,
        Intake(Arc<AtomicUsize>),
        Spool,
        Producer,
        SpoolAtWait,
        SpoolAtDone,
    }

    /// When `spool.last` meets a delivery with no source row, it returns an error and leaves the spool handle dead.
    fn killed(layout: &tod::serve::layout::Layout, spool: &tod_intake_spool::IntakeSpool) {
        drop(support::orphan(layout));
        assert!(
            spool.last(&support::source()).is_err(),
            "the read meets the damage"
        );
        assert!(spool.is_dead(), "the damage leaves the handle dead");
    }

    fn repaired(layout: &tod::serve::layout::Layout) {
        support::repaired(layout);
    }

    fn quarantine(store: &SqliteStore, armed: &AtomicBool) {
        armed.store(true, Ordering::SeqCst);
        assert!(
            store.commit(Transaction::new()).is_err(),
            "the refused commit"
        );
        assert!(store.fault().is_some(), "the handle is quarantined");
    }

    /// Wires the case's root, plants one fault, and runs the loop with a wait that answers `Again` three times.
    /// Answers the loop's status, its waits and its steps.
    fn looped(case: &Case, plant: Plant) -> (u8, usize, usize) {
        let clock = StoreClock::at(START);
        let Wired {
            lock: _lock,
            layout,
            mut health,
            mut opened,
            fixed,
            clock: host_clock,
            entropy,
            agent: _,
            reader: _,
            listener: _,
            projects: _,
            producer,
        } = support::wired(case, &clock);
        health.write(Status::Healthy).expect("the settled line");
        let file = layout
            .data()
            .join("records")
            .join(tod_store_sqlite::FILE_NAME);
        let (connection, armed) = refusing(&file);
        let store =
            Arc::new(SqliteStore::from_connection(connection, clock.host()).expect("a handle"));
        if matches!(
            plant,
            Plant::Records | Plant::RecordsAtBusy | Plant::RecordsAtWait | Plant::RecordsAtDone
        ) {
            opened.records = store.clone();
        }
        if matches!(plant, Plant::Records) {
            quarantine(&store, &armed);
        }
        let blob_plant = matches!(
            plant,
            Plant::Blobs | Plant::BlobsAtWait | Plant::BlobsAtDone
        );
        let blob_fault: Option<Box<dyn Fn() + Send>> = blob_plant.then(|| {
            let compartment =
                tod_core::records::CompartmentId::of(support::registered(&*opened.records));
            let hex: String = compartment
                .scope()
                .to_bytes()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect();
            let blobs = layout.data().join("blobs");
            let (connection, armed) = refusing(&blobs.join(format!("{hex}.db")));
            opened.blobs =
                Arc::new(tod_blob_fs::FsBlobStore::open(&blobs).expect("a second handle"));
            opened
                .blobs
                .adopt(compartment, connection)
                .expect("the adopted connection");
            let handle = Arc::clone(&opened.blobs);
            let fault: Box<dyn Fn() + Send> = Box::new(move || {
                armed.store(true, Ordering::SeqCst);
                assert!(handle.put(compartment, b"x").is_err());
                assert!(handle.fault().is_some(), "the handle is quarantined");
            });
            fault
        });
        if let (Plant::Blobs, Some(fault)) = (&plant, &blob_fault) {
            fault();
        }
        if matches!(plant, Plant::Spool) {
            killed(&layout, &opened.spool);
        }
        if matches!(plant, Plant::Producer) {
            killed(&layout, &producer);
            repaired(&layout);
            let source = support::source();
            assert!(
                opened.spool.last(&source).is_ok(),
                "the loop's handle reads"
            );
        }
        let mut ports = wire::service_ports(&opened, &fixed, host_clock, entropy);
        if let Plant::Intake(reads) = &plant {
            ports.intake = Arc::new(Down(Arc::clone(reads)));
        }
        let faults = Faults::of(&opened, &producer);
        let stepper = Stepper::new(ports, fixed.runner.clone()).expect("a worker");
        let board = support::board(&stepper, &health, &opened.spool);
        let (waits, steps) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (counted, stepped) = (Arc::clone(&waits), Arc::clone(&steps));
        let (at_wait, at_done) = (
            matches!(plant, Plant::RecordsAtWait),
            matches!(plant, Plant::RecordsAtDone),
        );
        let at_busy = matches!(plant, Plant::RecordsAtBusy);
        if at_busy {
            support::append(&layout, &["a"]);
        }
        let (busy_store, busy_armed) = (store.clone(), Arc::clone(&armed));
        let (blobs_at_wait, blobs_at_done) = (
            matches!(plant, Plant::BlobsAtWait),
            matches!(plant, Plant::BlobsAtDone),
        );
        let spool_at_done = matches!(plant, Plant::SpoolAtDone);
        let dying = matches!(plant, Plant::SpoolAtWait | Plant::SpoolAtDone)
            .then(|| (layout.clone(), opened.spool.clone()));
        let wait = Box::new(move |_| {
            if at_wait || at_done {
                quarantine(&store, &armed);
            }
            if let Some((layout, spool)) = &dying {
                killed(layout, spool);
            }
            if blobs_at_wait || blobs_at_done {
                blob_fault.as_ref().expect("the blob plant")();
            }
            let done = at_done || blobs_at_done || spool_at_done;
            if counted.fetch_add(1, Ordering::SeqCst) < 3 && !done {
                Woke::Again
            } else {
                Woke::Done
            }
        });
        let stops = support::stops(move |stop| {
            if let Stop::Stepped(step) = stop {
                if at_busy && stepped.load(Ordering::SeqCst) == 0 {
                    assert!(!support::idle(step), "a busy first step: {step:?}");
                    quarantine(&busy_store, &busy_armed);
                }
                stepped.fetch_add(1, Ordering::SeqCst);
            }
        });
        let (wait, stops) = support::guarded(wait, stops);
        let status = support::looped(stepper, &faults, wait, &stops, &mut health, &board);
        (
            status,
            waits.load(Ordering::SeqCst),
            steps.load(Ordering::SeqCst),
        )
    }

    #[test]
    fn the_first_faulted_handle_in_the_loop_s_order_is_named_with_its_part() {
        let case = Case::new("serve-fault-order-named");
        let clock = StoreClock::at(START);
        let Wired {
            lock,
            layout,
            mut opened,
            producer,
            ..
        } = support::wired(&case, &clock);
        let data = layout.data().to_path_buf();
        let file = data.join("records").join(tod_store_sqlite::FILE_NAME);
        let (connection, armed) = refusing(&file);
        let store =
            Arc::new(SqliteStore::from_connection(connection, clock.host()).expect("a handle"));
        opened.records = store.clone();
        let compartment =
            tod_core::records::CompartmentId::of(support::registered(&*opened.records));
        let hex = support::hex(&compartment.scope().to_bytes());
        let blobs = data.join("blobs");
        let (adopted, blob_armed) = refusing(&blobs.join(format!("{hex}.db")));
        opened.blobs = Arc::new(tod_blob_fs::FsBlobStore::open(&blobs).expect("a second handle"));
        opened
            .blobs
            .adopt(compartment, adopted)
            .expect("the adopted connection");
        let faults = Faults::of(&opened, &producer);
        let named = || faults.named(&data).map(|refusal| refusal.to_string());
        let at = |part: &str, found: &str| {
            let part = data.join(part);
            Some(format!("stores: {}: {found}", part.display()))
        };
        assert_eq!(named(), None, "no handle holds a fault");
        killed(&layout, &producer);
        repaired(&layout);
        let source = support::source();
        assert!(
            opened.spool.last(&source).is_ok(),
            "the loop's handle reads"
        );
        assert_eq!(named(), at("spool", "the producer's handle is dead"));
        killed(&layout, &opened.spool);
        repaired(&layout);
        assert_eq!(named(), at("spool", "the spool's handle is dead"));
        blob_armed.store(true, Ordering::SeqCst);
        assert!(opened.blobs.put(compartment, b"x").is_err());
        assert_eq!(
            named(),
            at("blobs", "commit the payload failed: other error, code 531")
        );
        quarantine(&store, &armed);
        assert_eq!(
            named(),
            at("records", "commit failed: other error, code 531")
        );
        assert!(faults.any(), "the loop's read of the same handles");
        drop((faults, producer, opened, lock));
        case.finish();
    }

    #[test]
    fn a_handle_s_fault_is_named_ahead_of_the_count_of_failed_reads() {
        use super::sv_19_the_step_reads_the_pause_first::misshapen;
        use tod_core::ports::record_store::Expect;
        let case = Case::new("serve-unread-behind-handles");
        let clock = StoreClock::at(START);
        let Wired {
            lock,
            layout,
            mut health,
            opened,
            fixed,
            clock: host_clock,
            entropy,
            producer,
            ..
        } = support::wired(&case, &clock);
        health.write(Status::Healthy).expect("the settled line");
        let plant = Transaction::new().put(misshapen(), Expect::Absent);
        opened.records.commit(plant).expect("the planted row");
        let ports = wire::service_ports(&opened, &fixed, host_clock, entropy);
        let faults = Faults::of(&opened, &producer);
        let stepper = Stepper::new(ports, fixed.runner.clone()).expect("a worker");
        let board = support::board(&stepper, &health, &opened.spool);
        let waits = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&waits);
        let wait = Box::new(move |_| {
            if counted.fetch_add(1, Ordering::SeqCst) < 16 {
                Woke::Again
            } else {
                Woke::Done
            }
        });
        let (wait, stops) = support::guarded(wait, support::no_stops());
        let status = support::looped(stepper, &faults, wait, &stops, &mut health, &board);
        assert_eq!((status, waits.load(Ordering::SeqCst)), (1, 7));
        let data = layout.data().to_path_buf();
        let named = || faults.named(&data).map(|refusal| refusal.to_string());
        let at = |part: &str, found: &str| {
            let part = data.join(part);
            Some(format!("stores: {}: {found}", part.display()))
        };
        let count = "the store's scope did not read at 8 steps in a row";
        assert_eq!(named(), at("records", count));
        killed(&layout, &producer);
        repaired(&layout);
        let source = support::source();
        assert!(
            opened.spool.last(&source).is_ok(),
            "the loop's handle reads"
        );
        assert_eq!(
            named(),
            at("spool", "the producer's handle is dead"),
            "the four handles are read ahead of the count"
        );
        drop((faults, producer, opened, lock));
        case.finish();
    }

    #[test]
    fn the_document_of_the_loops_end_holds_the_count_of_its_last_pass() {
        let case = Case::new("serve-end-passes");
        let clock = StoreClock::at(START);
        let Wired {
            lock: _lock,
            projects: _,
            layout,
            mut health,
            opened,
            fixed,
            clock: host_clock,
            entropy,
            agent: _,
            reader: _,
            listener: _,
            producer,
        } = support::wired(&case, &clock);
        health.write(Status::Healthy).expect("the settled line");
        let ports = wire::service_ports(&opened, &fixed, host_clock, entropy);
        let faults = Faults::of(&opened, &producer);
        let stepper = Stepper::new(ports, fixed.runner.clone()).expect("a worker");
        let board = support::board(&stepper, &health, &opened.spool);
        let shown = board.shown.clone();
        let read = move || {
            let document: serde_json::Value =
                serde_json::from_slice(&shown.bytes()).expect("the shown document");
            (document["status"].clone(), document["passes"].clone())
        };
        assert_eq!(read(), ("healthy".into(), 0.into()), "the first document");
        board.post(&stepper, &health);
        assert_eq!(
            read(),
            ("healthy".into(), 0.into()),
            "the settled start's document"
        );
        support::append(&layout, &["a"]);
        let (dying, mut waits) = ((layout.clone(), opened.spool.clone()), 0);
        let wait = Box::new(move |_| {
            waits += 1;
            if waits == 3 {
                killed(&dying.0, &dying.1);
            }
            Woke::Again
        });
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (noted, at_step) = (Arc::clone(&seen), read.clone());
        let stops = support::stops(move |stop| {
            if let Stop::Stepped(step) = stop {
                let mut noted = noted.lock().unwrap_or_else(PoisonError::into_inner);
                noted.push((at_step().1, support::idle(step)));
            }
        });
        let (wait, stops) = support::guarded(wait, stops);
        let status = support::looped(stepper, &faults, wait, &stops, &mut health, &board);
        assert_eq!(status, 1, "the loop ends on the dead spool");
        let seen = seen.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let counts: Vec<serde_json::Value> = seen.iter().map(|(count, _)| count.clone()).collect();
        let steps: Vec<serde_json::Value> = (1..=seen.len()).map(Into::into).collect();
        assert_eq!(counts, steps, "n behind the nth pass");
        let idle = seen.iter().filter(|(_, idle)| *idle).count();
        assert_eq!(
            idle, 3,
            "one idle pass ahead of each of three waits: {seen:?}"
        );
        assert!(
            idle < seen.len(),
            "a pass that takes the arrival in counts one as well: {seen:?}"
        );
        assert_eq!(
            read(),
            ("unhealthy".into(), seen.len().into()),
            "the document of the loop's end"
        );
        let rows: Vec<(u64, bool)> = seen
            .iter()
            .map(|(count, idle)| (count.as_u64().expect("a count"), *idle))
            .collect();
        assert_eq!(
            rows,
            [
                (1, false),
                (2, false),
                (3, false),
                (4, false),
                (5, true),
                (6, true),
                (7, true)
            ],
            "the rows of the run with one arrival, whole"
        );
        assert_eq!(
            read(),
            ("unhealthy".into(), 7.into()),
            "the end's count as a number"
        );
        drop((health, faults, producer, stops, opened, board));
        case.finish();
    }

    #[test]
    fn the_document_of_the_end_of_three_idle_passes_holds_three() {
        let case = Case::new("serve-end-idle-passes");
        let clock = StoreClock::at(START);
        let Wired {
            lock: _lock,
            projects: _,
            layout,
            mut health,
            opened,
            fixed,
            clock: host_clock,
            entropy,
            agent: _,
            reader: _,
            listener: _,
            producer,
        } = support::wired(&case, &clock);
        health.write(Status::Healthy).expect("the settled line");
        let ports = wire::service_ports(&opened, &fixed, host_clock, entropy);
        let faults = Faults::of(&opened, &producer);
        let stepper = Stepper::new(ports, fixed.runner.clone()).expect("a worker");
        let board = support::board(&stepper, &health, &opened.spool);
        let shown = board.shown.clone();
        let read = move || {
            let document: serde_json::Value =
                serde_json::from_slice(&shown.bytes()).expect("the shown document");
            (document["status"].clone(), document["passes"].clone())
        };
        assert_eq!(read(), ("healthy".into(), 0.into()), "the first document");
        board.post(&stepper, &health);
        assert_eq!(
            read(),
            ("healthy".into(), 0.into()),
            "the settled start's document"
        );
        let (dying, mut waits) = ((layout.clone(), opened.spool.clone()), 0);
        let wait = Box::new(move |_| {
            waits += 1;
            if waits == 3 {
                killed(&dying.0, &dying.1);
            }
            Woke::Again
        });
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (noted, at_step) = (Arc::clone(&seen), read.clone());
        let stops = support::stops(move |stop| {
            if let Stop::Stepped(_) = stop {
                let mut noted = noted.lock().unwrap_or_else(PoisonError::into_inner);
                noted.push(at_step().1);
            }
        });
        let (wait, stops) = support::guarded(wait, stops);
        let status = support::looped(stepper, &faults, wait, &stops, &mut health, &board);
        assert_eq!(status, 1, "the loop ends on the dead spool");
        let seen = seen.lock().unwrap_or_else(PoisonError::into_inner).clone();
        assert_eq!(seen, [1, 2, 3], "n behind the nth pass");
        assert_eq!(
            read(),
            ("unhealthy".into(), 3.into()),
            "the document of the loop's end"
        );
        drop((health, faults, producer, stops, opened, board));
        case.finish();
    }

    #[test]
    fn a_fault_named_inside_the_wait_ends_the_loop_before_another_step() {
        let case = Case::new("serve-fault-at-wait");
        assert_eq!(looped(&case, Plant::RecordsAtWait), (1, 1, 1));
        let (status, reason) = support::status(&case.layout());
        assert_eq!(
            (status.as_str(), reason.as_str()),
            ("unhealthy", Some("stores"))
        );
        case.finish();
    }

    #[test]
    fn a_fault_named_at_a_busy_steps_stop_point_ends_the_loop_before_another_step() {
        let case = Case::new("serve-fault-at-busy");
        assert_eq!(looped(&case, Plant::RecordsAtBusy), (1, 0, 1));
        let (status, reason) = support::status(&case.layout());
        assert_eq!(
            (status.as_str(), reason.as_str()),
            ("unhealthy", Some("stores"))
        );
        case.finish();
    }

    #[test]
    fn a_quarantined_record_store_handle_ends_the_loop_unhealthy_with_stores() {
        let case = Case::new("serve-fault-records");
        assert_eq!(looped(&case, Plant::Records), (1, 0, 1));
        let (status, reason) = support::status(&case.layout());
        assert_eq!(
            (status.as_str(), reason.as_str()),
            ("unhealthy", Some("stores"))
        );
        case.finish();
    }

    #[test]
    fn a_quarantined_blob_store_handle_ends_the_loop_unhealthy_with_stores() {
        let case = Case::new("serve-fault-blobs");
        assert_eq!(looped(&case, Plant::Blobs), (1, 0, 1));
        let (status, reason) = support::status(&case.layout());
        assert_eq!(
            (status.as_str(), reason.as_str()),
            ("unhealthy", Some("stores"))
        );
        case.finish();
    }

    #[test]
    fn a_fault_named_inside_a_wait_that_answers_done_ends_the_loop_unhealthy() {
        let case = Case::new("serve-fault-at-done");
        assert_eq!(looped(&case, Plant::RecordsAtDone), (1, 1, 1));
        let (status, reason) = support::status(&case.layout());
        assert_eq!(
            (status.as_str(), reason.as_str()),
            ("unhealthy", Some("stores"))
        );
        case.finish();
    }

    #[test]
    fn a_blob_fault_named_inside_a_wait_ends_the_loop_before_another_step_and_ahead_of_done() {
        for (plant, leg) in [(Plant::BlobsAtWait, "again"), (Plant::BlobsAtDone, "done")] {
            let case = Case::new("serve-blob-fault-at-wait");
            assert_eq!(looped(&case, plant), (1, 1, 1), "{leg}");
            let (status, reason) = support::status(&case.layout());
            assert_eq!(
                (status.as_str(), reason.as_str()),
                ("unhealthy", Some("stores")),
                "{leg}"
            );
            case.finish();
        }
    }

    #[test]
    fn a_dead_spool_handle_ends_the_loop_unhealthy_with_stores_behind_its_first_step() {
        let case = Case::new("serve-fault-spool");
        assert_eq!(looped(&case, Plant::Spool), (1, 0, 1));
        let (status, reason) = support::status(&case.layout());
        assert_eq!(
            (status.as_str(), reason.as_str()),
            ("unhealthy", Some("stores"))
        );
        case.finish();
    }

    #[test]
    fn a_dead_producer_handle_ends_the_loop_unhealthy_with_stores_as_a_dead_reader_handle_does() {
        let case = Case::new("serve-fault-producer");
        assert_eq!(looped(&case, Plant::Producer), (1, 0, 1));
        let (status, reason) = support::status(&case.layout());
        assert_eq!(
            (status.as_str(), reason.as_str()),
            ("unhealthy", Some("stores"))
        );
        case.finish();
    }

    #[test]
    fn a_spool_handle_that_dies_inside_the_wait_ends_the_loop_before_another_step() {
        let case = Case::new("serve-fault-spool-at-wait");
        assert_eq!(looped(&case, Plant::SpoolAtWait), (1, 1, 1));
        let (status, reason) = support::status(&case.layout());
        assert_eq!(
            (status.as_str(), reason.as_str()),
            ("unhealthy", Some("stores"))
        );
        case.finish();
    }

    #[test]
    fn a_spool_handle_that_dies_inside_a_wait_that_answers_done_ends_the_loop_unhealthy() {
        let case = Case::new("serve-fault-spool-at-done");
        assert_eq!(looped(&case, Plant::SpoolAtDone), (1, 1, 1));
        let (status, reason) = support::status(&case.layout());
        assert_eq!(
            (status.as_str(), reason.as_str()),
            ("unhealthy", Some("stores"))
        );
        case.finish();
    }

    #[test]
    fn an_unavailable_intake_keeps_the_loop_stepping() {
        let case = Case::new("serve-fault-intake");
        let reads = Arc::new(AtomicUsize::new(0));
        assert_eq!(looped(&case, Plant::Intake(Arc::clone(&reads))), (0, 4, 4));
        assert_eq!(
            reads.load(Ordering::SeqCst),
            4,
            "each step read the planted intake"
        );
        assert_eq!(support::status(&case.layout()), support::healthy());
        let records = support::open_records(&case.layout(), &StoreClock::at(START));
        let key = tod_core::records::Key::SourceCursor(support::source());
        let row = records.get(&key).expect("a read").expect("the cursor");
        let tod_core::ports::record_store::Record::SourceCursor(cursor) = row.into_record() else {
            panic!("a cursor")
        };
        assert!(
            cursor.last_failure.is_some(),
            "the cursor records the failed read"
        );
        assert_eq!(support::events(&records).len(), 0);
        drop(records);
        case.finish();
    }

    enum Held {
        WriteLock,
        Snapshot,
    }

    const FRAMES_PAST_THE_LOG_BOUND: u64 = 1 << 28;

    fn refused_at_the_first_step(name: &str, held: &Held) {
        let case = Case::new(name);
        let clock = StoreClock::at(START);
        let Wired {
            lock: _lock,
            layout,
            mut health,
            opened,
            fixed,
            clock: host_clock,
            entropy,
            agent: _,
            reader: _,
            listener: _,
            projects: _,
            producer: intake,
        } = support::wired(&case, &clock);
        let settled = Status::Unhealthy(tod::serve::health::Reason::Gate);
        health.write(settled).expect("the settled line");
        let line = support::inode(layout.health());
        let dir = layout.data().join(tod::serve::layout::SPOOL);
        let file = dir.join(tod_intake_spool::FILE_NAME);
        let source = support::source();
        let producer = tod_intake_spool::IntakeSpool::open(&dir).expect("a producer's handle");
        let producer = Arc::new(producer);
        let before = producer.acked(&source).expect("acked");
        let first = producer.append(&source, &support::arrival("a"));
        let first = first.expect("the append returns");
        let flags =
            rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_NOFOLLOW;
        let other = Connection::open_with_flags(&file, flags).expect("a connection of the case");
        match held {
            Held::WriteLock => other
                .execute_batch("BEGIN IMMEDIATE")
                .expect("the write lock"),
            Held::Snapshot => {
                other.execute_batch("BEGIN").expect("a read transaction");
                let rows = other.query_row("SELECT count(*) FROM delivery", [], |row| row.get(0));
                assert_eq!(rows, Ok(1_i64), "the snapshot holds the delivery");
                let page = other.query_row("PRAGMA page_size", [], |row| row.get::<_, u32>(0));
                let page = u64::from(page.expect("the page size"));
                let log = dir.join(format!("{}-wal", tod_intake_spool::FILE_NAME));
                let found = std::fs::symlink_metadata(&log).expect("the spool's log stands");
                assert!(found.is_file(), "the spool's log is a regular file");
                let log = std::fs::OpenOptions::new().write(true).open(log);
                let length = 32 + FRAMES_PAST_THE_LOG_BOUND * (page + 24);
                log.expect("the spool's log opens")
                    .set_len(length)
                    .expect("the log's length with no byte written");
            }
        }
        let other = Arc::new(Mutex::new(Some(other)));
        let ports = wire::service_ports(&opened, &fixed, host_clock, entropy);
        let faults = Faults::of(&opened, &intake);
        let stepper = Stepper::new(ports, fixed.runner.clone()).expect("a worker");
        let board = support::board(&stepper, &health, &opened.spool);
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (records, spool) = (opened.records.clone(), opened.spool.clone());
        let (noted, feed) = (Arc::clone(&seen), Arc::clone(&producer));
        let (at, named) = (layout.clone(), source.clone());
        let stops = support::stops(move |stop| {
            if let Stop::Stepped(_) = stop {
                let stored = support::events(&*records).len();
                let acked = feed.acked(&named).expect("acked");
                let mut noted = noted.lock().unwrap_or_else(PoisonError::into_inner);
                noted.push((stored, acked));
                if noted.len() == 1 {
                    assert!(!spool.is_dead(), "the answer leaves the handle alive");
                    assert_eq!(support::status(&at), support::gate(), "the line");
                    let held = other.lock().unwrap_or_else(PoisonError::into_inner).take();
                    let held = held.expect("the second connection");
                    held.execute_batch("ROLLBACK").expect("the release");
                    drop(held);
                    let next = feed.append(&named, &support::arrival("b"));
                    next.expect("the append behind the release");
                }
            }
        });
        let wait = Box::new(|_| Woke::Done);
        let (wait, stops) = support::guarded(wait, stops);
        let status = support::looped(stepper, &faults, wait, &stops, &mut health, &board);
        let last = producer.last(&source).expect("last");
        let seen = seen.lock().unwrap_or_else(PoisonError::into_inner).clone();
        assert_eq!(status, 0, "the loop goes on to its wait: {seen:?}");
        assert!(
            before < first && first < last,
            "{before:?} {first:?} {last:?}"
        );
        assert_eq!(
            (seen.first(), seen.last()),
            (Some(&(1, before)), Some(&(2, last))),
            "the held step stores its arrival unacknowledged, and the loop ends behind both"
        );
        assert!(
            seen.iter()
                .all(|step| *step == (1, before) || *step == (2, last)),
            "the acknowledgement moves in the step that takes the next arrival in: {seen:?}"
        );
        assert_eq!(support::status(&layout), support::gate());
        assert_eq!(
            support::inode(layout.health()),
            line,
            "the health file keeps its line"
        );
        drop((health, faults, producer, stops, opened));
        let fresh = tod_intake_spool::IntakeSpool::open(&dir).expect("a fresh handle");
        assert_eq!(
            (fresh.acked(&source), fresh.last(&source)),
            (Ok(last), Ok(last)),
            "the spool stands acknowledged through its last position"
        );
        drop(fresh);
        support::delivered(&layout, &clock, &["a", "b"]);
        case.finish();
    }

    #[test]
    fn a_live_spool_that_answers_busy_at_a_step_keeps_the_loop_stepping() {
        refused_at_the_first_step("serve-busy-spool", &Held::WriteLock);
    }

    #[test]
    fn a_live_spool_that_answers_full_at_a_step_keeps_the_loop_stepping() {
        refused_at_the_first_step("serve-full-spool", &Held::Snapshot);
    }

    #[test]
    fn a_fault_of_the_record_store_handle_of_the_entry_ends_the_child_at_status_1() {
        let case = Case::new("serve-fault-entry");
        let output = support::spawn("child", "fault", case.root(), &LINE);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let (status, reason) = support::status(&case.layout());
        assert_eq!(
            (status.as_str(), reason.as_str()),
            ("unhealthy", Some("stores"))
        );
        case.finish();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_stores_fault_under_a_full_descriptor_table_ends_unhealthy_with_stores() {
        let case = Case::new("serve-fault-full");
        let command = support::rerun("child", "fault full", case.root(), &LINE);
        let output = support::ran(capped(&command), "fault full");
        assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
        let out = String::from_utf8_lossy(&output.stdout);
        assert_eq!(
            marks(&out),
            ["cleared full=true"],
            "the table stands full ahead of the create: {out}"
        );
        let (status, reason) = support::status(&case.layout());
        assert_eq!(
            (status.as_str(), reason.as_str()),
            ("unhealthy", Some("stores"))
        );
        case.finish();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_stores_fault_behind_a_settle_under_a_full_descriptor_table_ends_unhealthy_with_stores() {
        let case = Case::new("serve-fault-full-twice");
        let role = "fault behind a full settle";
        let command = support::rerun("child", role, case.root(), &LINE);
        let output = support::ran(capped(&command), role);
        assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
        let out = String::from_utf8_lossy(&output.stdout);
        assert_eq!(
            marks(&out),
            [
                "cleared full=true",
                "written free=0",
                "cleared full=true",
                "written free=0"
            ],
            "the table stands full ahead of each create and again behind each close: {out}"
        );
        let (status, reason) = support::status(&case.layout());
        assert_eq!(
            (status.as_str(), reason.as_str()),
            ("unhealthy", Some("stores"))
        );
        case.finish();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_refusal_of_the_wiring_under_a_full_descriptor_table_ends_unhealthy_with_sink() {
        let case = Case::new("serve-refusal-full");
        assert_eq!(start(&case), 0);
        let sink = case.layout().data().join(tod::serve::layout::SINK);
        std::fs::remove_file(&sink).expect("the sink is removed");
        std::fs::create_dir(&sink).expect("a directory at the sink's name");
        let role = "full ahead of the bind";
        let command = support::rerun("child", role, case.root(), &LINE);
        let output = support::ran(capped(&command), role);
        assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
        let out = String::from_utf8_lossy(&output.stdout);
        assert_eq!(
            marks(&out),
            ["cleared full=true", "written free=0"],
            "a write with nothing staged under a full table: {out}"
        );
        let (status, reason) = support::status(&case.layout());
        assert_eq!(
            (status.as_str(), reason.as_str()),
            ("unhealthy", Some("sink"))
        );
        case.finish();
    }

    #[test]
    fn a_fault_of_the_record_store_ends_the_loop_with_one_line() {
        let case = Case::new("serve-fault-named");
        let output = support::spawn("child", "fault", case.root(), &LINE);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let records = case.layout().data().join("records");
        let fault = "read failed: corrupt error, code 0";
        let line = format!("tod serve: stores: {}: {fault}\n", records.display());
        assert_eq!(stderr(&output), line);
        assert_eq!(
            support::status(&case.layout()),
            support::unhealthy("stores")
        );
        case.finish();
    }

    #[test]
    fn the_eighth_failed_read_ends_the_loop_with_one_line() {
        use super::sv_19_the_step_reads_the_pause_first::misshapen;
        use tod_core::ports::record_store::Expect;
        let case = Case::new("serve-unread-named");
        assert_eq!(start(&case), 0);
        let records = support::open_records(&case.layout(), &StoreClock::at(START));
        let plant = Transaction::new().put(misshapen(), Expect::Absent);
        records.commit(plant).expect("the planted row");
        drop(records);
        let output = support::spawn("child", "unread", case.root(), &LINE);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let records = case.layout().data().join("records");
        let found = "the store's scope did not read at 8 steps in a row";
        let line = format!("tod serve: stores: {}: {found}\n", records.display());
        assert_eq!(stderr(&output), line);
        assert_eq!(
            support::status(&case.layout()),
            support::unhealthy("stores")
        );
        case.finish();
    }

    #[test]
    fn a_fault_line_reaches_stderr_while_the_entry_s_caller_holds_its_lock() {
        let case = Case::new("serve-fault-locked");
        let output = support::spawn("child", "fault locked", case.root(), &LINE);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let records = case.layout().data().join("records");
        let fault = "read failed: corrupt error, code 0";
        let line = format!("tod serve: stores: {}: {fault}\n", records.display());
        assert_eq!(stderr(&output), line);
        assert_eq!(
            support::status(&case.layout()),
            support::unhealthy("stores")
        );
        case.finish();
    }

    #[test]
    fn a_refused_blob_write_in_the_entry_ends_the_child_at_status_1() {
        let case = Case::new("serve-blob-fault-entry");
        let output = support::spawn("child", "blob fault", case.root(), &LINE);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr)
                .lines()
                .any(|line| line == "@blob write armed"),
            "{output:?}"
        );
        let (status, reason) = support::status(&case.layout());
        assert_eq!(
            (status.as_str(), reason.as_str()),
            ("unhealthy", Some("stores"))
        );
        case.finish();
    }

    #[test]
    fn a_planted_panic_ends_the_child_with_a_status_above_zero() {
        let case = Case::new("serve-fault-panic");
        let output = support::spawn("child", "panic", case.root(), &LINE);
        let code = output.status.code().expect("the child exits");
        assert!(code > 0, "{output:?}");
        let err = String::from_utf8_lossy(&output.stderr);
        assert!(
            err.contains("a planted panic at the loop's stop point"),
            "{err}"
        );
        case.finish();
    }

    fn with_a_pending_event(case: &Case) -> std::path::PathBuf {
        let clock = StoreClock::at(START);
        let Wired {
            lock: _lock,
            layout,
            opened,
            fixed,
            clock: host_clock,
            entropy,
            ..
        } = support::wired(case, &clock);
        support::append(&layout, &["a"]);
        let scope = support::registered(&*opened.records);
        let ports = wire::service_ports(&opened, &fixed, host_clock, entropy);
        let at = tod_core::records::Timestamp::from_millis(START);
        let worker = tod_core::records::WorkerId::mint(at, 2).expect("a worker id");
        let took = tod_kernel::Kernel::new(ports, worker).intake(&support::source(), 8);
        assert_eq!(took.map(|took| took.stored.len()), Ok(1));
        layout.data().join("blobs").join(format!("{scope}.db"))
    }

    fn change(file: &Path, sql: &str) {
        let connection = support::standing_db(file);
        let changed = connection.execute(sql, []).expect("the statement runs");
        assert_eq!(changed, 1, "{sql}");
    }

    fn served_behind(name: &str, sql: &str) -> ((u8, usize, usize), EventStatus) {
        let case = Case::new(name);
        let file = with_a_pending_event(&case);
        change(&file, sql);
        let looped = looped(&case, Plant::Nothing);
        let records = support::open_records(&case.layout(), &StoreClock::at(START));
        let events = support::rows(&records, RecordKind::Event);
        let [Record::Event(event)] = &events[..] else {
            panic!("one event: {events:?}");
        };
        let status = event.status;
        drop(records);
        case.finish();
        (looped, status)
    }

    #[test]
    fn the_loop_leaves_unhandled_an_event_whose_payload_is_absent() {
        let sql = "DELETE FROM blob WHERE instr(CAST(data AS TEXT), '\"feed\"') > 0";
        let served = served_behind("serve-payload-absent", sql);
        assert_eq!(served, ((0, 4, 6), EventStatus::Pending));
    }

    #[test]
    fn the_loop_leaves_unhandled_an_event_whose_payload_holds_other_bytes() {
        let sql = "UPDATE blob SET data = zeroblob(length(data)) WHERE instr(CAST(data AS TEXT), '\"feed\"') > 0";
        let served = served_behind("serve-payload-changed", sql);
        assert_eq!(served, ((0, 4, 6), EventStatus::Pending));
    }
}

mod the_lines_of_a_held_pass {
    use super::*;
    use tod::serve::run::{Faults, Stepper};
    use tod::serve::wire;
    use tod_core::ports::blob_store::BlobStore;
    use tod_core::records::{CompartmentId, ScopeId, Timestamp};

    fn other() -> CompartmentId {
        CompartmentId::of(ScopeId::mint(Timestamp::from_millis(START), 1).expect("an id"))
    }

    fn told(line: &str, at: CompartmentId) -> bool {
        line.starts_with(&format!("tod serve: blobs: compartment {}: ", at.scope()))
    }

    fn registered(case: &Case) -> CompartmentId {
        let records = support::open_records(&case.layout(), &StoreClock::at(START));
        CompartmentId::of(support::registered(&records))
    }

    #[test]
    fn two_held_compartments_take_a_begin_line_each_ahead_of_the_loops_next_step() {
        let name = "the_lines_of_a_held_pass::two_held_compartments_take_a_begin_line_each_ahead_of_the_loops_next_step";
        if support::role().is_some() {
            return one_step_beside_held_compartments(false);
        }
        let case = Case::new("serve-held-two");
        let ran = support::spawn(name, "two", case.root(), &LINE);
        assert_eq!(ran.status.code(), Some(0), "{ran:?}");
        let mut held = [registered(&case), other()];
        held.sort_unstable();
        let text = stderr(&ran);
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(lines.len(), 3, "{text}");
        assert!(told(lines[0], held[0]) && told(lines[1], held[1]), "{text}");
        assert_eq!(lines[2], "@1 \"degraded\" \"log_pass_held\"");
        case.finish();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_standard_error_that_takes_no_byte_delays_no_document_and_does_not_stop_the_loop() {
        let name = "the_lines_of_a_held_pass::a_standard_error_that_takes_no_byte_delays_no_document_and_does_not_stop_the_loop";
        if support::role().is_some() {
            return one_step_beside_held_compartments(true);
        }
        for drained in [true, false] {
            let case = Case::new("serve-held-full");
            let (unread, writer) = std::io::pipe().expect("a pipe");
            let filled = support::fill(&writer);
            let mut command = support::rerun(name, "full", case.root(), &LINE);
            command.stderr(writer).stdout(std::process::Stdio::piped());
            let mut child = support::Child::start(command, "full");
            child.line(support::OUT, "@shown");
            if drained {
                let read = unread.try_clone().expect("the pipe's read end");
                child.attach(support::ERR, read, filled + support::CAPTURE);
            }
            let ran = child.ended();
            assert_eq!(ran.status.code(), Some(0), "drained {drained}: {ran:?}");
            if drained {
                let text = stderr(&ran);
                let mut lines = text.lines().filter(|line| !line.is_empty());
                let line = lines.next().expect("a line behind the document");
                assert!(told(line, registered(&case)), "{line}");
                assert_eq!(lines.next(), None);
            }
            drop(unread);
            case.finish();
        }
    }

    fn one_step_beside_held_compartments(full: bool) {
        let root = std::env::current_dir().expect("the child's working directory");
        let clock = StoreClock::at(START);
        let mut wired = support::wired_at(&root, &clock);
        let settled = wired.health.write(Status::Healthy);
        settled.expect("the settled line");
        let at = CompartmentId::of(support::registered(&*wired.opened.records));
        let blobs = wired.layout.data().join("blobs");
        let store = tod_blob_fs::FsBlobStore::open(&blobs).expect("a second handle");
        let held = if full { vec![at] } else { vec![at, other()] };
        let readers = held.iter().map(|at| {
            let made = wired.opened.blobs.put(*at, b"a first payload");
            made.expect("the compartment's file");
            let file = blobs.join(format!("{}.db", at.scope()));
            let [own, reader] =
                [&file; 2].map(|file| rusqlite::Connection::open(file).expect("open"));
            let unwaited = own.busy_timeout(std::time::Duration::ZERO);
            unwaited.expect("a refused pass answers at once");
            store.adopt(*at, own).expect("the adopted connection");
            let logged = store.put(*at, b"a second payload");
            logged.expect("a put into the log");
            let begun = reader.execute_batch("BEGIN; SELECT count(*) FROM blob;");
            begun.expect("the reader's word");
            let log = std::fs::File::options()
                .write(true)
                .open(file.with_extension("db-wal"));
            log.and_then(|log| log.set_len(1 << 28))
                .expect("the log's length");
            assert!(store.put(*at, b"a third payload").is_err());
            reader
        });
        let readers: Vec<_> = readers.collect();
        wired.opened.blobs = Arc::new(store);

        let ports = wire::service_ports(&wired.opened, &wired.fixed, wired.clock, wired.entropy);
        let faults = Faults::of(&wired.opened, &wired.producer);
        let stepper = Stepper::new(ports, wired.fixed.runner.clone()).expect("a worker");
        let board = support::board(&stepper, &wired.health, &wired.opened.spool);
        support::append(&wired.layout, &["a"]);
        let shown = board.shown.clone();
        if full {
            let shown = shown.clone();
            std::thread::spawn(move || {
                while !String::from_utf8_lossy(&shown.bytes()).contains("log_pass_held") {
                    std::thread::yield_now();
                }
                println!("\n@shown");
            });
        }
        let stops = support::stops(move |stop| {
            if let (Stop::Stepped(_), false) = (stop, full) {
                let document: serde_json::Value =
                    serde_json::from_slice(&shown.bytes()).expect("JSON");
                let [pass, status, reason] =
                    ["passes", "status", "reason"].map(|name| &document[name]);
                eprintln!("@{pass} {status} {reason}");
            }
        });
        let (wait, stops) = support::guarded(support::done_at_first_wait(), stops);
        let status = support::looped(stepper, &faults, wait, &stops, &mut wired.health, &board);
        assert_eq!(status, 0);
        drop(readers);
    }
}

mod a_reader_that_holds_the_pass_of_a_compartments_log {
    use super::sv_19_the_step_reads_the_pause_first::misshapen;
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use tod::serve::layout::Layout;
    use tod::serve::run::{self, Faults, Stepper};
    use tod::serve::wire::{self, Wired};
    use tod_blob_fs::FsBlobStore;
    use tod_core::port_error::PortErrorKind;
    use tod_core::ports::blob_store::BlobStore;
    use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
    use tod_core::records::{CompartmentId, EventStatus, Key, Scope, ScopeId, SourceId, Timestamp};
    use tod_intake_spool::IntakeSpool;

    const CUT: u64 = 1 << 28;

    struct Held {
        layout: Layout,
        clock: StoreClock,
        at: CompartmentId,
        handle: Arc<FsBlobStore>,
        producer: Arc<IntakeSpool>,
        reader: rusqlite::Connection,
    }

    impl Held {
        fn say(&self, sql: &str) {
            self.reader.execute_batch(sql).expect("the reader's word");
        }

        fn begin(&self) {
            assert_eq!(self.handle.pass_held(), []);
            self.say("BEGIN; SELECT count(*) FROM blob;");
            let name = format!("{}.db-wal", self.at.scope());
            let log = std::fs::File::options()
                .write(true)
                .open(self.layout.data().join("blobs").join(name));
            log.and_then(|log| log.set_len(CUT))
                .expect("the log's length");
        }

        fn refused(&self, bytes: &[u8]) {
            let refused = self
                .handle
                .put(self.at, bytes)
                .map_err(|error| error.kind());
            assert_eq!(refused.err(), Some(PortErrorKind::Unavailable));
            assert_eq!(self.handle.pass_held(), [self.at]);
            assert_eq!(self.handle.fault(), None, "the handle is left usable");
        }

        fn commits(&self, bytes: &[u8]) {
            self.handle.put(self.at, bytes).expect("a commit");
            assert_eq!(self.handle.pass_held(), []);
        }

        fn kill_the_producer(&self) {
            let spool = support::spool_file(&self.layout);
            let orphan = "INSERT INTO delivery (source, position, key, kind, subjects, payload)
                          VALUES (x'6b', 1, x'6b', x'6b', x'', x'')";
            spool.execute(orphan, []).expect("a row with no source");
            let source = SourceId::new("k").expect("a source");
            assert!(self.producer.last(&source).is_err() && self.producer.is_dead());
            let repair = "DELETE FROM delivery WHERE source = x'6b'";
            spool.execute(repair, []).expect("the damage goes");
        }
    }

    fn lines(records: &dyn RecordStore) -> [String; 2] {
        let scope = support::registered(records);
        [
            "a connection outside the service refused the pass at its log's cut length when it was last tried: no new payload is taken in while that connection stands",
            "the service no longer reports a held pass",
        ]
        .map(|text| format!("tod serve: blobs: compartment {scope}: {text}\n"))
    }

    fn healthy(from: u64, to: u64, step: &str) -> String {
        String::from_iter((from..=to).map(|n| format!("@{n} {step} \"healthy\" null 0\n")))
    }

    fn degraded(from: u64, to: u64, step: &str) -> String {
        let word = r#""degraded" "log_pass_held" 1"#;
        String::from_iter((from..=to).map(|n| format!("@{n} {step} {word}\n")))
    }

    fn read(document: &[u8]) -> (serde_json::Value, String) {
        let document: serde_json::Value = serde_json::from_slice(document).expect("JSON");
        let unread = &document["sources"][0]["unread"];
        let word = format!("{} {} {unread}", document["status"], document["reason"]);
        (document, word)
    }

    fn served(
        first: &[&str],
        waits: usize,
        act: impl Fn(&Held, u64) -> bool + Send + Sync + 'static,
    ) {
        let root = std::env::current_dir().expect("the child's working directory");
        let clock = StoreClock::at(START);
        let Wired {
            lock: _lock,
            layout,
            mut health,
            mut opened,
            fixed,
            clock: host_clock,
            entropy,
            producer,
            ..
        } = support::wired_at(&root, &clock);
        health.write(Status::Healthy).expect("the settled line");
        let settled = std::fs::read(layout.health()).expect("the health file");
        let at = CompartmentId::of(support::registered(&*opened.records));
        let blobs = layout.data().join("blobs");
        let file = blobs.join(format!("{}.db", at.scope()));
        let [own, reader] = [&file; 2].map(|file| rusqlite::Connection::open(file).expect("open"));
        let unwaited = own.busy_timeout(std::time::Duration::ZERO);
        unwaited.expect("a refused pass answers at once");
        opened.blobs = Arc::new(FsBlobStore::open(&blobs).expect("a second handle"));
        opened.blobs.adopt(at, own).expect("the adopted connection");
        let ports = wire::service_ports(&opened, &fixed, host_clock, entropy);
        let faults = Faults::of(&opened, &producer);
        let stepper = Stepper::new(ports, fixed.runner.clone()).expect("a worker");
        let board = support::board(&stepper, &health, &opened.spool);
        support::append(&layout, first);
        let (shown, handle) = (board.shown.clone(), Arc::clone(&opened.blobs));
        let held = Mutex::new(Held {
            layout,
            clock,
            at,
            handle,
            producer,
            reader,
        });
        let asked = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&asked);
        let stops = support::stops(move |at| {
            let Stop::Stepped(stepped) = at else { return };
            let held = held.lock().unwrap_or_else(PoisonError::into_inner);
            let file = std::fs::read(held.layout.health()).expect("the health file");
            assert_eq!(file, settled, "the health file keeps its bytes");
            let (document, word) = read(&shown.bytes());
            let pass = document["passes"].as_u64().expect("a count");
            let step = match stepped {
                Stepped::Paused(_) => "paused",
                Stepped::Unread => "unread",
                Stepped::Passed(_) => "passed",
            };
            eprintln!("@{pass} {step} {word}");
            stop.store(act(&held, pass), Ordering::SeqCst);
        });
        let mut left = waits;
        let wait = Box::new(move |_| {
            left -= 1;
            if left > 0 { Woke::Again } else { Woke::Done }
        });
        let (wait, stops) = support::guarded(wait, stops);
        let asked: run::StopAsked = Arc::new(move || asked.load(Ordering::SeqCst));
        let status = run::run(stepper, &faults, wait, &asked, &stops, &mut health, &board);
        eprintln!("@end {status} {}", read(&board.shown.bytes()).1);
    }

    #[test]
    fn the_document_and_two_lines_tell_it_and_the_health_file_keeps_its_bytes() {
        let name = "a_reader_that_holds_the_pass_of_a_compartments_log::the_document_and_two_lines_tell_it_and_the_health_file_keeps_its_bytes";
        if support::role().is_some() {
            let put = std::sync::atomic::AtomicU64::new(0);
            return served(&["a"], 5, move |held, pass| {
                match pass {
                    2 => {
                        held.begin();
                        held.refused(b"a put that nothing tries again");
                        put.store(held.handle.puts(), Ordering::SeqCst);
                    }
                    3 => support::append(&held.layout, &["b"]),
                    4 => assert_eq!(held.handle.puts(), put.load(Ordering::SeqCst)),
                    5 | 11 => held.say("COMMIT"),
                    10 | 16 => {
                        held.begin();
                        support::append(&held.layout, &[if pass == 10 { "c" } else { "d" }]);
                    }
                    _ => {}
                }
                false
            });
        }
        let case = Case::new("serve-pass-held");
        let ran = support::spawn(name, "held pass", case.root(), &LINE);
        assert_eq!(ran.status.code(), Some(0), "{ran:?}");
        let records = support::open_records(&case.layout(), &StoreClock::at(START));
        support::ended(&records, 3);
        let [begun, ended] = lines(&records);
        let told = [
            &healthy(1, 3, "passed"),
            &begun,
            &degraded(4, 5, "passed"),
            &ended,
            &healthy(6, 10, "passed"),
            &begun,
            &degraded(11, 11, "passed"),
            &ended,
            &healthy(12, 16, "passed"),
            &begun,
            &degraded(17, 17, "passed"),
            "@end 0 \"degraded\" \"log_pass_held\" 1\n",
        ];
        assert_eq!(stderr(&ran), told.concat());
        drop(records);
        case.finish();
    }

    #[test]
    fn a_paused_and_an_unread_step_tell_it_and_a_stop_beside_it_prints_no_end() {
        let name = "a_reader_that_holds_the_pass_of_a_compartments_log::a_paused_and_an_unread_step_tell_it_and_a_stop_beside_it_prints_no_end";
        if support::role().is_some() {
            return served(&[], 11, |held, pass| {
                let (layout, clock) = (&held.layout, &held.clock);
                let records = support::open_records(layout, clock);
                let commit = |record, expect| {
                    let row = Transaction::new().put(record, expect);
                    records.commit(row).expect("the store's scope row");
                };
                match pass {
                    1 | 6 => {
                        let expect = if pass == 1 {
                            held.commits(b"the first use");
                            Expect::Absent
                        } else {
                            let paused = records.get(&Key::Scope(ScopeId::STORE));
                            let paused = paused.expect("a read").expect("the paused row");
                            Expect::Version(paused.version())
                        };
                        commit(misshapen(), expect);
                        support::append(layout, &["a"]);
                        held.begin();
                        held.refused(b"a put that nothing tries again");
                    }
                    2 => {
                        held.say("COMMIT");
                        held.commits(b"a commit with no step");
                    }
                    3 | 7 => {
                        let planted = records.get(&Key::Scope(ScopeId::STORE));
                        let planted = planted.expect("a read").expect("the planted row");
                        let canonical = Scope::store(Timestamp::from_millis(START));
                        commit(Record::Scope(canonical), Expect::Version(planted.version()));
                        support::pause(layout, clock);
                        if pass == 3 {
                            held.begin();
                        }
                    }
                    4 => held.say("COMMIT"),
                    8 => {
                        let still = "the repeat of a stored payload ends no hold";
                        assert_eq!(held.handle.pass_held(), [held.at], "{still}");
                        support::append(layout, &["b"]);
                    }
                    _ => {}
                }
                pass == 9
            });
        }
        let case = Case::new("serve-pass-held-paused");
        let ran = support::spawn(name, "held pass", case.root(), &LINE);
        assert_eq!(ran.status.code(), Some(0), "{ran:?}");
        let records = support::open_records(&case.layout(), &StoreClock::at(START));
        let [begun, ended] = lines(&records);
        let told = [
            &healthy(1, 1, "passed"),
            &begun,
            &degraded(2, 2, "unread"),
            &ended,
            "@3 unread \"healthy\" null 1\n",
            &begun,
            &degraded(4, 4, "paused"),
            &ended,
            &healthy(5, 6, "paused"),
            &begun,
            &degraded(7, 7, "unread"),
            &ended,
            &healthy(8, 8, "paused"),
            &begun,
            &degraded(9, 9, "paused"),
            "@end 0 \"degraded\" \"log_pass_held\" 1\n",
        ];
        assert_eq!(stderr(&ran), told.concat());
        let events = support::events(&records);
        let pending = |event: &tod_core::records::Event| event.status == EventStatus::Pending;
        assert!(
            events.len() == 1 && events.iter().all(pending),
            "{events:?}"
        );
        drop(records);
        case.finish();
    }

    #[test]
    fn a_fault_beside_it_posts_from_the_last_reading_and_prints_no_end() {
        let name = "a_reader_that_holds_the_pass_of_a_compartments_log::a_fault_beside_it_posts_from_the_last_reading_and_prints_no_end";
        if let Some((role, _)) = support::role() {
            return served(&[], 3, move |held, pass| {
                match pass {
                    1 => {
                        held.commits(b"the first use");
                        support::append(&held.layout, &["a"]);
                        held.begin();
                    }
                    2 => {
                        support::append(&held.layout, &["b"]);
                        if role == "unwritten" {
                            held.say("COMMIT");
                            held.commits(b"a commit behind the last reading");
                            let new = held.layout.health_new();
                            std::fs::create_dir(new).expect("a directory at the new name");
                        }
                        held.kill_the_producer();
                    }
                    _ => panic!("a step behind the fault"),
                }
                false
            });
        }
        let ends = [
            (
                "written",
                "\"unhealthy\" \"stores\"",
                support::unhealthy("stores"),
            ),
            (
                "unwritten",
                "\"degraded\" \"log_pass_held\"",
                support::healthy(),
            ),
        ];
        for (role, word, file) in ends {
            let case = Case::new(&format!("serve-pass-held-fault-{role}"));
            let ran = support::spawn(name, role, case.root(), &LINE);
            assert_eq!(ran.status.code(), Some(0), "{ran:?}");
            let records = support::open_records(&case.layout(), &StoreClock::at(START));
            let [begun, _] = lines(&records);
            let end = format!("@end 1 {word} 2\n");
            let told = [
                &healthy(1, 1, "passed"),
                &begun,
                &degraded(2, 2, "passed"),
                &end,
            ];
            assert_eq!(stderr(&ran), told.map(String::as_str).concat(), "{role}");
            assert_eq!(support::status(&case.layout()), file, "{role}");
            drop(records);
            case.finish();
        }
    }
}

mod sv_25_replaced_by_rename_on_a_change_alone {
    use super::*;
    use std::collections::BTreeSet;
    use std::os::unix::fs::PermissionsExt;
    use tod::serve::layout::{CLIENT, HEALTH, HEALTH_NEW};

    #[test]
    fn a_backward_clock_step_preserves_the_health_timestamps() {
        use std::sync::atomic::{AtomicU64, Ordering};
        use tod::serve::{
            args,
            health::{HealthFile, Status},
        };
        use tod_core::records::Timestamp;
        use tod_host_os::OsClock;

        let case = Case::new("serve-health-backward");
        let before = START + 17;
        let after = before - 1;
        let source = Arc::new(AtomicU64::new(before));
        let read = Arc::clone(&source);
        let clock = OsClock::new(move || Timestamp::from_millis(read.load(Ordering::Relaxed)));
        let args = args::parse(support::line()).expect("valid service arguments");
        let mut health = HealthFile::new(
            &case.layout(),
            args.region().clone(),
            Arc::new(clock),
            support::no_stops(),
        );
        health.write(Status::Starting).expect("starting");
        source.store(after, Ordering::Relaxed);
        health.write(Status::Healthy).expect("healthy");
        let file = support::health(&case.layout());
        assert_eq!(
            (file["started_at_ms"].as_u64(), file["at_ms"].as_u64()),
            (Some(before), Some(before))
        );
        case.finish();
    }

    #[test]
    fn the_file_holds_one_line_with_exactly_the_listed_keys() {
        let case = Case::new("serve-health-keys");
        let epoch = || {
            let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
            let millis = since.expect("a time behind the epoch").as_millis();
            u64::try_from(millis).expect("milliseconds inside 64 bits")
        };
        let before = epoch();
        assert_eq!(start(&case), 0);
        let after = epoch();
        let text = std::fs::read_to_string(case.layout().health()).expect("the file reads");
        assert_eq!(text.lines().count(), 1, "{text}");
        assert!(text.ends_with('\n'), "{text}");
        let file = support::health(&case.layout());
        let keys: BTreeSet<&str> = file
            .as_object()
            .expect("an object")
            .keys()
            .map(String::as_str)
            .collect();
        let listed: BTreeSet<&str> = [
            "v",
            "status",
            "reason",
            "at_ms",
            "started_at_ms",
            "pid",
            "mode",
            "region",
        ]
        .into();
        assert_eq!(keys, listed);
        assert_eq!(file["v"], 1);
        assert_eq!(
            (&file["status"], &file["reason"]),
            (&"healthy".into(), &serde_json::Value::Null),
            "a healthy file's reason is the JSON null"
        );
        assert_eq!(
            (file["mode"].as_str(), file["region"].as_str()),
            (Some("shadow"), Some("test-1"))
        );
        assert_eq!(file["pid"], std::process::id());
        let started = file["started_at_ms"].as_u64().expect("a time");
        assert!(started <= file["at_ms"].as_u64().expect("a time"));
        let at = file["at_ms"].as_u64().expect("a time");
        assert!(
            before <= started && started <= at && at <= after,
            "{before} to {after}: {file}"
        );
        assert_ne!(
            started, START,
            "the host's clock, not the store's, dates the file"
        );
        let mode = std::os::unix::fs::PermissionsExt::mode(
            &std::fs::metadata(case.layout().health())
                .expect("metadata")
                .permissions(),
        );
        assert_eq!(mode & 0o777, 0o600);
        case.finish();
    }

    #[test]
    fn the_deployments_read_takes_the_settled_file_and_a_file_of_two_lines_fails_the_paste() {
        let case = Case::new("serve-health-read");
        assert_eq!(start(&case), 0);
        let file = support::health(&case.layout());
        assert_eq!(
            (&file["status"], &file["reason"]),
            (&"healthy".into(), &serde_json::Value::Null)
        );
        let line = std::fs::read_to_string(case.layout().health()).expect("the file reads");
        std::fs::write(case.layout().health(), format!("{line}{line}")).expect("the control file");
        assert!(support::read_health(&case.layout()).is_err());
        case.finish();
    }

    #[test]
    fn the_inode_changes_with_each_write_and_stands_across_quiet_passes_and_a_pause() {
        let case = Case::new("serve-health-inode");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        let inodes = Arc::new(Mutex::new(Vec::new()));
        let (seen, path) = (Arc::clone(&inodes), case.layout().health().to_path_buf());
        let stops = support::stops(move |stop| {
            let mark = match stop {
                Stop::Written(status) => format!("written {}", status.word()),
                Stop::Starting => "renamed starting".to_owned(),
                Stop::Stepped(_) => "stepped".to_owned(),
                _ => return,
            };
            seen.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push((mark, support::inode(&path)));
        });
        let (layout, at) = (case.layout(), clock.clone());
        let wait = Box::new(move |_| {
            let waits = at.now() - START;
            at.advance(1);
            match waits {
                0 => support::pause(&layout, &at),
                1 => support::resume(&layout, &at),
                2 => {}
                _ => return Woke::Done,
            }
            Woke::Again
        });
        let host = support::host(&clock, wait, stops);
        assert_eq!(support::entry(support::line(), case.root(), host), 0);
        let inodes = inodes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let marks: Vec<&str> = inodes.iter().map(|(mark, _)| mark.as_str()).collect();
        assert_eq!(
            &marks[..4],
            [
                "written starting",
                "renamed starting",
                "written healthy",
                "stepped"
            ],
            "{inodes:?}"
        );
        assert_eq!(marks.len(), 7, "{inodes:?}");
        let (old, starting, settled) = (inodes[0].1, inodes[1].1, inodes[3].1);
        assert!(old != starting && starting != settled, "{inodes:?}");
        assert!(
            inodes[3..].iter().all(|(_, inode)| *inode == settled),
            "{inodes:?}"
        );
        assert_eq!(support::inode(case.layout().health()), settled);
        assert_eq!(support::status(&case.layout()), support::healthy());
        case.finish();
    }

    #[test]
    fn over_a_root_another_process_left_settled_the_first_write_reads_starting_with_this_pid() {
        let case = Case::new("serve-health-restart");
        let output = support::spawn("child", CHILD, case.root(), &LINE);
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        let child = support::health(&case.layout());
        assert_eq!(
            (&child["status"], &child["reason"]),
            (&"healthy".into(), &serde_json::Value::Null)
        );
        assert_ne!(child["pid"], std::process::id());
        let first = Arc::new(Mutex::new(None));
        let (seen, layout) = (Arc::clone(&first), case.layout());
        let stops = support::stops(move |stop| {
            if let Stop::Starting = stop {
                let file = support::health(&layout);
                let mut first = seen.lock().unwrap_or_else(PoisonError::into_inner);
                first.get_or_insert((file["status"].clone(), file["pid"].clone()));
            }
        });
        let clock = StoreClock::at(START);
        let host = support::host(&clock, support::done_at_first_wait(), stops);
        assert_eq!(support::entry(support::line(), case.root(), host), 0);
        let first = first.lock().unwrap_or_else(PoisonError::into_inner).clone();
        assert_eq!(first, Some(("starting".into(), std::process::id().into())));
        case.finish();
    }

    #[test]
    fn over_a_stale_temporary_file_the_start_settles() {
        let case = Case::new("serve-health-stale");
        let tod = case.layout().tod().to_path_buf();
        support::private_dirs(&tod);
        std::fs::write(tod.join(HEALTH_NEW), "a stale line\nand another\n").expect("a stale file");
        let open = std::fs::Permissions::from_mode(0o644);
        std::fs::set_permissions(tod.join(HEALTH_NEW), open).expect("a wider mode");
        assert_eq!(start(&case), 0);
        assert_eq!(support::status(&case.layout()), support::healthy());
        let mode = std::fs::metadata(tod.join(HEALTH))
            .expect("the health file")
            .permissions()
            .mode();
        assert_eq!(
            mode & 0o777,
            0o600,
            "the stale file's mode does not reach the health file"
        );
        let names: Vec<String> = support::listing(&tod)
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert_eq!(names, [CLIENT, "data", HEALTH]);
        case.finish();
    }

    #[test]
    fn each_write_of_one_start_fills_a_new_file_and_takes_no_byte_of_a_stale_staged_file() {
        use std::io::Read;
        use std::os::unix::fs::MetadataExt;
        let case = Case::new("serve-health-staged");
        let layout = case.layout();
        let tod = layout.tod().to_path_buf();
        support::private_dirs(&tod);
        let long = "x".repeat(512);
        let stale = format!("{long}\n{long}\n");
        std::fs::write(tod.join("health.json.next"), &stale).expect("a stale staged file");
        let mut planted =
            std::fs::File::open(tod.join("health.json.next")).expect("the stale file");
        assert_eq!(layout.leftovers().expect("a count"), 0, "the staged name");
        let written = Arc::new(Mutex::new(Vec::new()));
        let handles = Arc::new(Mutex::new(Vec::new()));
        let cleared = Arc::new(Mutex::new(Vec::new()));
        let (seen, held, at) = (Arc::clone(&written), Arc::clone(&handles), layout.clone());
        let staged = Arc::clone(&cleared);
        let stepped = std::sync::atomic::AtomicBool::new(false);
        let stops = support::stops(move |stop| {
            let open = || std::fs::File::open(at.health()).expect("the health file opens");
            let mut held = held.lock().unwrap_or_else(PoisonError::into_inner);
            match stop {
                Stop::Cleared => {
                    let next = std::fs::File::open(at.tod().join("health.json.next"));
                    let mut staged = staged.lock().unwrap_or_else(PoisonError::into_inner);
                    staged.push(next.ok());
                }
                Stop::Written(status) => {
                    let inode = support::inode(at.health_new());
                    let text =
                        std::fs::read_to_string(at.health_new()).expect("the temporary file");
                    let mut seen = seen.lock().unwrap_or_else(PoisonError::into_inner);
                    seen.push((status.word(), inode, text));
                }
                Stop::Starting => held.push(open()),
                Stop::Stepped(_) if !stepped.swap(true, std::sync::atomic::Ordering::SeqCst) => {
                    held.push(open());
                }
                _ => {}
            }
        });
        let records = layout.data().join("records");
        let mut waits = 0;
        let wait = Box::new(move |_| {
            waits += 1;
            if waits > 1 {
                return Woke::Done;
            }
            let file = records.join(tod_store_sqlite::FILE_NAME);
            let connection = rusqlite::Connection::open(file).expect("a connection of the case");
            connection
                .execute("DELETE FROM meta", [])
                .expect("the meta row is deleted");
            Woke::Again
        });
        let clock = StoreClock::at(START);
        let host = support::host(&clock, wait, stops);
        assert_eq!(support::entry(support::line(), case.root(), host), 1);
        let mut handles =
            std::mem::take(&mut *handles.lock().unwrap_or_else(PoisonError::into_inner));
        handles.push(std::fs::File::open(layout.health()).expect("the health file opens"));
        let written = written
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let words: Vec<&str> = written.iter().map(|(word, _, _)| *word).collect();
        assert_eq!(words, ["starting", "healthy", "unhealthy"]);
        let inodes: Vec<u64> = handles
            .iter()
            .map(|handle| handle.metadata().expect("the handle's metadata").ino())
            .collect();
        let distinct: BTreeSet<u64> = inodes.iter().copied().collect();
        assert_eq!((inodes.len(), distinct.len()), (3, 3), "{inodes:?}");
        let planted_inode = planted.metadata().expect("the stale file's metadata").ino();
        let taken = written
            .iter()
            .filter(|(_, inode, _)| *inode == planted_inode);
        assert_eq!(
            taken.count(),
            0,
            "no write fills the stale file: {written:?}"
        );
        let pins = std::mem::take(&mut *cleared.lock().unwrap_or_else(PoisonError::into_inner));
        let cleared: Vec<Option<u64>> = pins
            .iter()
            .map(|pin| Some(pin.as_ref()?.metadata().expect("a pinned file").ino()))
            .collect();
        let filled: Vec<Option<u64>> = written.iter().map(|(_, inode, _)| Some(*inode)).collect();
        assert_eq!(
            cleared,
            [Some(planted_inode), filled[1], filled[2]],
            "each write behind the wiring fills the file staged at its clear: {written:?}"
        );
        let links = planted
            .metadata()
            .expect("the stale file's metadata")
            .nlink();
        assert_eq!(links, 0, "the start removes the stale file's name");
        let names: Vec<String> = support::listing(&tod)
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert_eq!(names, [CLIENT, "data", HEALTH]);
        let mut text = String::new();
        planted
            .read_to_string(&mut text)
            .expect("the stale file reads");
        assert_eq!(text, stale, "the stale file keeps its bytes");
        for (at, (word, inode, _)) in written.iter().enumerate() {
            assert_eq!(*inode, inodes[at], "{word}: {written:?} {inodes:?}");
            let ahead = inodes[..at].iter().filter(|ahead| *ahead == inode).count();
            assert_eq!(ahead, 0, "{word}: {written:?} {inodes:?}");
        }
        let null = serde_json::Value::Null;
        let read = [
            ("starting", &null),
            ("healthy", &null),
            ("unhealthy", &"stores".into()),
        ];
        for ((mut handle, (status, reason)), (_, _, recorded)) in
            handles.into_iter().zip(read).zip(&written)
        {
            let mut text = String::new();
            handle.read_to_string(&mut text).expect("the handle reads");
            assert_eq!(
                &text, recorded,
                "{status}: the bytes at the write's stop point"
            );
            let (line, rest) = text.split_once('\n').expect("a line end");
            assert_eq!(rest, "", "{status}: one line: {text}");
            let line: serde_json::Value = serde_json::from_str(line).expect("the line parses");
            assert_eq!((&line["status"], &line["reason"]), (&status.into(), reason));
        }
        case.finish();
    }
}

mod sv_27_a_start_settles_in_one_of_these_states {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn a_start_whose_descriptor_table_fills_behind_the_bind_settles_healthy() {
        let case = Case::new("serve-row-full");
        let command = support::rerun("child", "full at bind", case.root(), &LINE);
        let output = support::ran(capped(&command), "full at bind");
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        let out = String::from_utf8_lossy(&output.stdout);
        let marks = marks(&out);
        let (cleared, rest) = marks.split_first().expect("a mark at the clear");
        assert_eq!(
            cleared, "cleared full=true",
            "the table stands full ahead of the create: {out}"
        );
        let (freed, stepped) = rest.split_first().expect("a mark at the free");
        let freed = freed.strip_prefix("freed ").expect("the free's mark");
        let freed: usize = freed.parse().expect("a count");
        assert!(
            freed > 0,
            "the table stood full at the settled write: {out}"
        );
        assert!(!stepped.is_empty(), "a step behind the free: {out}");
        assert!(
            stepped.iter().all(|mark| mark == "stepped full=false"),
            "the table stays free behind the free: {out}"
        );
        assert_eq!(support::status(&case.layout()), support::healthy());
        case.finish();
    }

    #[cfg(all(
        target_os = "linux",
        target_pointer_width = "64",
        not(any(
            target_arch = "mips64",
            target_arch = "mips64r6",
            target_arch = "sparc64"
        ))
    ))]
    #[test]
    fn a_settled_write_under_a_limit_of_no_descriptors_settles_healthy() {
        let case = Case::new("serve-row-limited");
        let output = support::spawn("child", "limited at the clear", case.root(), &LINE);
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        let out = String::from_utf8_lossy(&output.stdout);
        assert_eq!(
            marks(&out),
            ["cleared full=true", "written healthy restored=true"],
            "no new descriptor from the clear to the stop point: {out}"
        );
        assert_eq!(support::status(&case.layout()), support::healthy());
        let names: Vec<String> = support::listing(case.layout().tod())
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert_eq!(names, ["client", "data", "health.json"]);
        case.finish();
    }

    #[test]
    fn a_refused_pair_writes_no_file_and_ends_at_status_2() {
        let case = Case::new("serve-row-refused");
        let words = [
            "--mode",
            "shadow",
            "--port",
            "1",
            "--destination",
            "publish",
            "--region",
            "r",
        ];
        let clock = StoreClock::at(START);
        let host = support::host(&clock, support::done_at_first_wait(), support::no_stops());
        assert_eq!(support::entry(support::words(&words), case.root(), host), 2);
        assert_eq!(
            std::fs::read_dir(case.root()).expect("a listing").count(),
            0
        );
        case.finish();
    }

    #[test]
    fn a_refused_line_over_a_standing_root_leaves_the_health_file_and_data_as_they_stand() {
        let case = Case::new("serve-row-refused-standing");
        assert_eq!(start(&case), 0);
        let layout = case.layout();
        let stood = || {
            (
                support::listing(layout.tod()),
                support::listing(layout.data()),
                std::fs::read(layout.health()).expect("the health file reads"),
            )
        };
        let before = stood();
        let publish = [
            "--mode",
            "shadow",
            "--port",
            "1",
            "--destination",
            "publish",
            "--region",
            "r",
        ];
        for words in [&publish[..], &["--mode=shadow"], &[]] {
            let clock = StoreClock::at(START);
            let host = support::host(&clock, support::done_at_first_wait(), support::no_stops());
            let status = support::entry(support::words(words), case.root(), host);
            assert_eq!(status, 2, "{words:?}");
            assert_eq!(stood(), before, "{words:?}: the entry in this process");
            let output = support::spawn("child", CHILD, case.root(), words);
            assert_eq!(output.status.code(), Some(2), "{words:?}");
            assert_eq!(stood(), before, "{words:?}: the entry in a child");
        }
        assert_eq!(support::status(&layout), support::healthy());
        case.finish();
    }

    #[test]
    fn a_data_that_does_not_open_ends_unhealthy_at_status_1_and_all_parts_open_settle_healthy() {
        let case = Case::new("serve-row-parts");
        assert_eq!(start(&case), 0);
        assert_eq!(support::status(&case.layout()), support::healthy());
        let sink = case
            .layout()
            .data()
            .to_path_buf()
            .join(tod::serve::layout::SINK);
        std::fs::remove_file(&sink).expect("the sink is removed");
        std::fs::create_dir(&sink).expect("a directory at the sink's name");
        let (stops, written) = support::written();
        let clock = StoreClock::at(START);
        let host = support::host(&clock, support::done_at_first_wait(), stops);
        assert_eq!(support::entry(support::line(), case.root(), host), 1);
        let (status, reason) = support::status(&case.layout());
        assert_eq!(
            (status.as_str(), reason.as_str()),
            ("unhealthy", Some("sink"))
        );
        assert_eq!(
            support::words_of(&written),
            ["starting", "unhealthy"],
            "no version reads healthy"
        );
        case.finish();
    }

    fn blocked(case: &Case, at: usize) -> (u8, Vec<&'static str>) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let (cleared, words) = (AtomicUsize::new(0), Arc::new(Mutex::new(Vec::new())));
        let (seen, new) = (Arc::clone(&words), case.layout().health_new().to_path_buf());
        let log = Log::default();
        let logged = log.stops();
        let stops = support::stops(move |stop| match stop {
            Stop::Cleared if cleared.fetch_add(1, Ordering::SeqCst) + 1 == at => {
                std::fs::write(&new, "x").expect("a file at the temporary name");
            }
            Stop::Written(status) => seen
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(status.word()),
            Stop::Stepped(_) => logged(stop),
            _ => {}
        });
        let clock = StoreClock::at(START);
        let host = support::host(&clock, log.wait(|_| Woke::Done), stops);
        let status = support::entry(support::line(), case.root(), host);
        let seen = log.seen();
        assert_eq!(
            seen.len(),
            0,
            "a failed write is followed by no step and no wait: {seen:?}"
        );
        (status, support::words_of(&words))
    }

    #[test]
    fn a_write_of_starting_that_fails_ends_the_start_at_status_1_with_nothing_built() {
        let case = Case::new("serve-row-starting-fails");
        assert_eq!(blocked(&case, 1), (1, Vec::new()));
        let names: Vec<String> = support::listing(case.layout().tod())
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert_eq!(
            names,
            [tod::serve::layout::HEALTH_NEW],
            "no health file, no data and no staging directory"
        );
        assert_eq!(start(&case), 0, "the next start replaces the stale file");
        assert_eq!(support::status(&case.layout()), support::healthy());
        case.finish();
    }

    #[test]
    fn a_write_of_the_settled_state_that_fails_ends_the_start_at_status_1_and_leaves_starting() {
        let case = Case::new("serve-row-healthy-fails");
        assert_eq!(blocked(&case, 2), (1, vec!["starting"]));
        let file = support::health(&case.layout());
        assert_eq!(
            (file["status"].as_str(), file["pid"].as_u64()),
            (Some("starting"), Some(u64::from(std::process::id()))),
            "the last file stands"
        );
        assert_eq!(start(&case), 0, "the next start replaces the stale file");
        assert_eq!(support::status(&case.layout()), support::healthy());
        case.finish();
    }
    #[test]
    fn a_failed_write_of_the_health_file_is_named_on_standard_error() {
        use std::os::unix::fs::PermissionsExt;
        let refused = |case: &Case| {
            let probe = case.root().join("probe");
            std::fs::write(&probe, "x").expect("a file");
            let create = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&probe);
            std::fs::remove_file(&probe).expect("the probe is removed");
            create.expect_err("the create is refused").to_string()
        };
        for (at, last) in [("blocked 1", None), ("blocked 2", Some("starting"))] {
            let case = Case::new("serve-row-write-named");
            let ran = support::spawn("child", at, case.root(), &LINE);
            assert_eq!(ran.status.code(), Some(1), "{at}: {ran:?}");
            let health = case.layout().health().display().to_string();
            let line = format!("tod serve: root: {health}: {}\n", refused(&case));
            assert_eq!(stderr(&ran), line, "{at}");
            let stands = case.layout().health().exists();
            let file = stands.then(|| support::health(&case.layout()));
            let status = file.as_ref().and_then(|file| file["status"].as_str());
            assert_eq!(status, last, "{at}");
            case.finish();
        }
        let case = Case::new("serve-row-unhealthy-named");
        assert_eq!(start(&case), 0);
        let main = case
            .layout()
            .data()
            .join("records")
            .join(tod_store_sqlite::FILE_NAME);
        let mode = |bits| std::fs::set_permissions(&main, std::fs::Permissions::from_mode(bits));
        mode(0o640).expect("a group bit on the record store's file");
        let ran = support::spawn("child", "blocked 2", case.root(), &LINE);
        assert_eq!(ran.status.code(), Some(1), "{ran:?}");
        let (at, uid) = (main.display(), user(&case));
        let line = format!("tod serve: stores: {at}: a file, mode 0640, user {uid}, 1 name\n");
        assert_eq!(stderr(&ran), line);
        let file = support::health(&case.layout());
        assert_eq!(
            file["status"].as_str(),
            Some("starting"),
            "the write of unhealthy failed"
        );
        mode(0o600).expect("the record store's file at mode 0600");
        case.finish();
    }
}

mod sv_02_the_child_role {
    use super::*;

    #[test]
    fn an_inherited_role_fails_before_the_entry_touches_its_directory() {
        for parent in [None, Some("1")] {
            let case = Case::new("serve-role-inherited");
            let mut command = support::command("child", CHILD, &LINE);
            if let Some(parent) = parent {
                command.env("TOD_SERVE_PARENT", parent);
            }
            command.current_dir(case.root());
            let ran = support::ran(command, CHILD);
            assert!(!ran.status.success(), "{parent:?}: {ran:?}");
            let listed: Vec<_> = std::fs::read_dir(case.root()).expect("a listing").collect();
            assert!(listed.is_empty(), "{parent:?}: {listed:?}");
            case.finish();
        }
        let case = Case::new("serve-role-below");
        let below = case.root().join("below");
        std::fs::create_dir(&below).expect("a directory below the case's");
        let mut command = support::command("child", CHILD, &LINE);
        command
            .env("TOD_SERVE_PARENT", std::process::id().to_string())
            .current_dir(&below);
        let ran = support::ran(command, CHILD);
        assert!(!ran.status.success(), "{ran:?}");
        let listed: Vec<_> = std::fs::read_dir(&below).expect("a listing").collect();
        assert!(listed.is_empty(), "{listed:?}");
        case.finish();
    }
}

mod sv_05_the_start_reads_what_it_set_up {
    use super::*;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
    use tod::serve::layout::{CLIENT, DATA, HEALTH, SINK, SPOOL};
    use tod_core::ports::record_store::RecordKind;

    #[test]
    fn a_data_with_no_registration_ends_unhealthy_with_stores_and_is_not_repaired() {
        let case = Case::new("serve-unregistered");
        let (layout, clock) = (case.layout(), StoreClock::at(START));
        layout.make().expect("var/tod");
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(layout.data())
            .expect("data");
        drop(tod::stores::create_on(layout.data(), clock.host()).expect("the two stores"));
        let created = tod_core::records::Timestamp::from_millis(START);
        drop(
            tod_intake_spool::IntakeSpool::create(&layout.data().join(SPOOL), created)
                .expect("the spool"),
        );
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(layout.data().join(SINK))
            .expect("the sink");
        let before = support::listing(layout.data());
        let (stops, written) = support::written();
        let host = support::host(&clock, support::done_at_first_wait(), stops);
        assert_eq!(support::entry(support::line(), case.root(), host), 1);
        assert_eq!(support::words_of(&written), ["starting", "unhealthy"]);
        let (status, reason) = support::status(&layout);
        assert_eq!(
            (status.as_str(), reason.as_str()),
            ("unhealthy", Some("stores"))
        );
        assert_eq!(
            support::listing(layout.data()),
            before,
            "data is not rebuilt"
        );
        let records = support::open_records(&layout, &clock);
        for kind in [RecordKind::Scope, RecordKind::SourceCursor] {
            assert_eq!(support::rows(&records, kind).len(), 0, "{kind:?}");
        }
        drop(records);
        case.finish();
    }

    #[test]
    fn a_blob_root_that_does_not_open_ends_the_start_unhealthy_with_stores() {
        let case = Case::new("serve-blob-root");
        assert_eq!(start(&case), 0);
        let blobs = case.layout().data().to_path_buf().join("blobs");
        let mode = |bits| std::fs::set_permissions(&blobs, std::fs::Permissions::from_mode(bits));
        mode(0o300).expect("the blob root at mode 0300");
        if std::fs::read_dir(&blobs).is_ok() {
            mode(0o700).expect("the blob root at mode 0700");
            support::waived(
                "blob-root-open",
                "a_blob_root_that_does_not_open_ends_the_start_unhealthy_with_stores: this process lists a directory of mode 0300",
            );
            case.finish();
            return;
        }
        let (stops, written) = support::written();
        let clock = StoreClock::at(START);
        let host = support::host(&clock, support::done_at_first_wait(), stops);
        let status = support::entry(support::line(), case.root(), host);
        mode(0o700).expect("the blob root at mode 0700");
        assert_eq!(status, 1);
        assert_eq!(support::words_of(&written), ["starting", "unhealthy"]);
        let (status, reason) = support::status(&case.layout());
        assert_eq!(
            (status.as_str(), reason.as_str()),
            ("unhealthy", Some("stores"))
        );
        assert_eq!(start(&case), 0);
        assert_eq!(support::status(&case.layout()), support::healthy());
        case.finish();
    }

    #[test]
    fn a_relative_root_keeps_every_write_of_the_start_in_the_first_directory() {
        let case = Case::new("serve-relative");
        let elsewhere = case.root().join("elsewhere");
        std::fs::create_dir(&elsewhere).expect("a second directory");
        let output = support::spawn("child", "relative", case.root(), &LINE);
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        assert_eq!(support::status(&case.layout()), support::healthy());
        let names: Vec<String> = support::listing(case.layout().tod())
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert_eq!(names, [CLIENT, DATA, HEALTH]);
        let moved: Vec<_> = std::fs::read_dir(&elsewhere).expect("a listing").collect();
        assert!(moved.is_empty(), "{moved:?}");
        case.finish();
    }

    #[test]
    fn a_relative_clients_path_names_the_program_from_the_first_directory() {
        let case = Case::new("serve-relative-client");
        std::fs::create_dir(case.root().join("elsewhere")).expect("a second directory");
        let stand_in = support::StandIn::serving(&support::keys());
        let program = stand_in.program();
        let scratch = program.parent().expect("the stand-in's directory");
        assert_eq!(
            scratch.parent(),
            case.root().parent(),
            "the stand-in's directory stands beside the case's"
        );
        let relative = Path::new("..")
            .join(scratch.file_name().expect("the directory's name"))
            .join(program.file_name().expect("the program's name"));
        let mut command = support::rerun("child", "relative", case.root(), &LINE);
        support::give(&mut command, &stand_in, &support::references());
        support::give_client(&mut command, &relative);
        let output = support::ran_with(command, "relative", "");
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        assert_eq!(support::status(&case.layout()), support::healthy());
        let order = [support::KEY, support::CHAIN, support::ANCHOR].map(str::to_owned);
        assert_eq!(stand_in.order(), order, "each read started the program");
        case.finish();
    }

    #[test]
    fn an_empty_root_names_the_working_directory() {
        let case = Case::new("serve-empty-root");
        let output = support::spawn("child", "empty", case.root(), &LINE);
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        assert_eq!(support::status(&case.layout()), support::healthy());
        let names: Vec<String> = support::listing(case.layout().tod())
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert_eq!(names, [CLIENT, DATA, HEALTH]);
        case.finish();
    }
}

mod sv_16_each_run_of_the_entry_asks_twice {
    use super::*;

    #[test]
    fn each_run_of_three_arrivals_passes_the_same_ordered_kinds_before_the_first_wait() {
        let case = Case::new("serve-runs-ordered");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        support::append(&case.layout(), &["a", "b", "c"]);
        let log = Log::default();
        let host = support::host(&clock, log.wait(|_| Woke::Done), log.stops());
        assert_eq!(support::entry(support::line(), case.root(), host), 0);
        let kinds: Vec<String> = log
            .steps()
            .iter()
            .map(|stepped| match stepped {
                Stepped::Passed(pass) => format!("{:?}", pass.did),
                other => format!("{other:?}"),
            })
            .collect();
        let runs: Vec<&[String]> = kinds
            .split_inclusive(|kind| kind.starts_with("Ended"))
            .filter(|run| run.last().is_some_and(|kind| kind.starts_with("Ended")))
            .collect();
        assert_eq!(runs.len(), 3, "{kinds:?}");
        let first = runs[0]
            .iter()
            .position(|kind| kind == "Claimed")
            .expect("a claim");
        let each = &runs[0][first..];
        assert!(runs[1..].iter().all(|run| run.ends_with(each)), "{kinds:?}");
        assert_eq!(each.len(), 4, "{each:?}");
        assert_eq!((each[0].as_str(), each[1].as_str()), ("Claimed", "Started"));
        assert!(
            each[2].starts_with("Relayed(Turn { request: WakeContext,"),
            "the context's request: {each:?}"
        );
        assert_eq!(
            each[3], "Ended(Finished)",
            "the commit's request ends the run: {each:?}"
        );
        support::delivered(&case.layout(), &clock, &["a", "b", "c"]);
        case.finish();
    }
}

mod sv_21_a_quiet_pass_and_a_late_pause {
    use super::*;
    use tod::serve::health::Status;
    use tod::serve::run::{Faults, IDLE, Stepper};
    use tod::serve::wire::{self, Wired};
    use tod_core::port_error::PortErrorKind;
    use tod_core::ports::runner::FailedCall;

    #[test]
    fn a_quiet_pass_of_a_held_run_waits_once_and_the_step_after_it_passes_under_the_pause() {
        let case = Case::new("serve-quiet-held");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        support::append(&case.layout(), &["a"]);
        let Wired {
            mut health,
            opened,
            fixed,
            clock: host_clock,
            entropy,
            producer,
            ..
        } = support::wired(&case, &clock);
        health.write(Status::Healthy).expect("the settled line");
        fixed
            .runner
            .fail_next(FailedCall::SubmitDropped, PortErrorKind::OutcomeUnknown);
        let ports = wire::service_ports(&opened, &fixed, host_clock, entropy);
        let (faults, stepper) = (
            Faults::of(&opened, &producer),
            Stepper::new(ports, fixed.runner.clone()).expect("a worker"),
        );
        let board = support::board(&stepper, &health, &opened.spool);
        let log = Log::default();
        let (logged, layout, at) = (log.stops(), case.layout(), clock.clone());
        let stops = support::stops(move |stop| {
            logged(stop);
            if let Stop::Stepped(stepped) = stop
                && claimed(stepped)
            {
                support::pause(&layout, &at);
            }
        });
        let wait = log.wait(|waits| if waits < 3 { Woke::Again } else { Woke::Done });
        let (wait, stops) = support::guarded(wait, stops);
        assert_eq!(
            support::looped(stepper, &faults, wait, &stops, &mut health, &board),
            0
        );
        let seen = log.seen();
        let quiet = seen
            .iter()
            .position(|seen| matches!(seen, Seen::Stepped(Stepped::Passed(pass)) if pass.did == PassKind::Quiet))
            .expect("a quiet pass");
        assert!(
            matches!(seen[quiet - 1], Seen::Stepped(ref stepped) if claimed(stepped)),
            "{seen:?}"
        );
        assert!(
            matches!(seen[quiet + 1], Seen::Waited(period) if period == IDLE),
            "{seen:?}"
        );
        assert!(
            matches!(seen[quiet + 2], Seen::Stepped(Stepped::Passed(_))),
            "{seen:?}"
        );
        let steps = log.steps();
        let end = steps
            .iter()
            .position(finished)
            .expect("the held run finishes");
        assert!(matches!(steps[end + 1], Stepped::Paused(_)), "{steps:?}");
        drop((health, faults, stops, opened));
        support::delivered(&case.layout(), &clock, &["a"]);
        case.finish();
    }

    #[test]
    fn a_pause_that_lands_behind_an_idle_pass_makes_the_next_step_paused() {
        let case = Case::new("serve-pause-behind-idle");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        let log = Log::default();
        let (layout, at) = (case.layout(), clock.clone());
        let wait = log.wait(move |waits| {
            if waits == 1 {
                support::pause(&layout, &at);
                return Woke::Again;
            }
            Woke::Done
        });
        let host = support::host(&clock, wait, log.stops());
        assert_eq!(support::entry(support::line(), case.root(), host), 0);
        let steps = log.steps();
        assert_eq!(steps.len(), 2, "{steps:?}");
        assert!(
            matches!(&steps[0], Stepped::Passed(pass) if pass.did == PassKind::Idle),
            "{steps:?}"
        );
        assert!(
            matches!(&steps[1], Stepped::Paused(took) if took.stored == 0),
            "{steps:?}"
        );
        case.finish();
    }

    fn half_leases(case: &Case, clock: &StoreClock) -> tod_store_sqlite::SqliteStore {
        use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
        use tod_core::records::{CompartmentId, Serves, Task, TaskId, Timestamp};

        let records = support::open_records(&case.layout(), clock);
        let scope = support::registered(&records);
        let at = Timestamp::from_millis(START);
        let page = (0..64).fold(Transaction::new(), |page, draw| {
            let id = TaskId::mint(at, draw).expect("a task id");
            let mut half = Task::new(id, Serves::Goal, scope, CompartmentId::of(scope), at);
            half.lease_expires_at = Some(Timestamp::from_millis(START - 2));
            page.put(Record::Task(half), Expect::Absent)
        });
        records.commit(page).expect("64 tasks with half a lease");
        records
    }

    #[test]
    fn a_pass_that_ends_midway_is_followed_by_no_wait_and_the_paused_step_behind_it_by_one() {
        use tod_core::ports::record_store::{RecordKind, RecordStore};

        let case = Case::new("serve-pause-behind-midway");
        let (layout, clock) = (case.layout(), StoreClock::at(START));
        assert_eq!(start(&case), 0);
        let records = half_leases(&case, &clock);
        let rows = || records.scan(RecordKind::Task).expect("a scan");
        let stored = rows();
        assert_eq!(stored.len(), tod::serve::run::PAGE.get());

        let log = Log::default();
        let (logged, paused, at) = (log.stops(), layout.clone(), clock.clone());
        let stops = support::stops(move |stop| {
            logged(stop);
            if matches!(stop, Stop::Stepped(Stepped::Passed(_))) {
                support::pause(&paused, &at);
            }
        });
        let host = support::host(&clock, log.wait(|_| Woke::Done), stops);
        assert_eq!(support::entry(support::line(), case.root(), host), 0);
        let seen = log.seen();
        assert!(
            matches!(&seen[..], [
                Seen::Stepped(Stepped::Passed(pass)),
                Seen::Stepped(Stepped::Paused(took)),
                Seen::Waited(period),
            ] if pass.did == PassKind::Idle && took.stored == 0 && *period == IDLE),
            "{seen:?}"
        );
        assert_eq!(rows(), stored, "each task stands at its stored version");
        drop(records);
        case.finish();
    }

    #[test]
    fn a_pass_that_ends_midway_is_followed_by_no_wait_and_the_unread_step_behind_it_by_one() {
        use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
        use tod_core::records::{Budget, Cost, Scope, Timestamp};

        let case = Case::new("serve-unread-behind-midway");
        let (layout, clock) = (case.layout(), StoreClock::at(START));
        assert_eq!(start(&case), 0);
        drop(half_leases(&case, &clock));

        let log = Log::default();
        let (logged, at) = (log.stops(), clock.clone());
        let stops = support::stops(move |stop| {
            logged(stop);
            if matches!(stop, Stop::Stepped(Stepped::Passed(_))) {
                let mut row = Scope::store(Timestamp::from_millis(START));
                row.budget = Budget::capped_at(Cost::from_billionths(1));
                let misshapen = Transaction::new().put(Record::Scope(row), Expect::Absent);
                let records = support::open_records(&layout, &at);
                records.commit(misshapen).expect("a misshapen store row");
            }
        });
        let host = support::host(&clock, log.wait(|_| Woke::Done), stops);
        assert_eq!(support::entry(support::line(), case.root(), host), 0);
        let seen = log.seen();
        assert!(
            matches!(&seen[..], [
                Seen::Stepped(Stepped::Passed(pass)),
                Seen::Stepped(Stepped::Unread),
                Seen::Waited(period),
            ] if pass.did == PassKind::Idle && *period == IDLE),
            "{seen:?}"
        );
        case.finish();
    }
}

mod sv_22_the_period_counts_from_the_last_call {
    use super::*;
    use tod_core::ports::record_store::{Record, RecordKind, RecordStore};
    use tod_core::records::Key;

    fn alert_at(layout: &tod::serve::layout::Layout, clock: &StoreClock) -> bool {
        let records = support::open_records(layout, clock);
        let key = Key::SourceCursor(support::source());
        let row = records.get(&key).expect("a read").expect("the cursor");
        let Record::SourceCursor(cursor) = row.into_record() else {
            panic!("a cursor")
        };
        cursor.pending_alert_at.is_some()
    }

    fn taken_in_under_the_pause(case: &Case, clock: &StoreClock) {
        assert_eq!(start(case), 0);
        support::pause(&case.layout(), clock);
        support::append(&case.layout(), &["a"]);
        let host = support::host(clock, support::done_at_first_wait(), support::no_stops());
        assert_eq!(support::entry(support::line(), case.root(), host), 0);
    }

    #[test]
    fn a_call_thirty_seconds_after_the_last_writes_the_note_that_a_longer_period_misses() {
        let case = Case::new("serve-alerts-cadence");
        let clock = StoreClock::at(START);
        taken_in_under_the_pause(&case, &clock);
        clock.advance(30_001);
        let schedule = [60_000, 60_001];
        let advanced = clock.clone();
        let wait = Box::new(move |_| {
            let at = advanced.now() - START;
            match schedule.iter().find(|next| **next > at) {
                Some(next) => {
                    advanced.advance(next - at);
                    Woke::Again
                }
                None => Woke::Done,
            }
        });
        let notes = Arc::new(Mutex::new(Vec::new()));
        let (seen, layout, read) = (Arc::clone(&notes), case.layout(), clock.clone());
        let stops = support::stops(move |stop| {
            if let Stop::Stepped(stepped) = stop
                && support::idle(stepped)
            {
                let records = support::open_records(&layout, &read);
                let count = records.scan(RecordKind::Note).expect("a scan").len();
                drop(records);
                let alert = alert_at(&layout, &read);
                seen.lock().unwrap_or_else(PoisonError::into_inner).push((
                    read.now() - START,
                    count,
                    alert,
                ));
            }
        });
        let host = support::host(&clock, wait, stops);
        assert_eq!(support::entry(support::line(), case.root(), host), 0);
        let notes = notes.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let at = |time: u64| {
            notes
                .iter()
                .find(|(at, ..)| *at == time)
                .copied()
                .unwrap_or_else(|| panic!("{time}: {notes:?}"))
        };
        let first = at(30_001);
        assert!(!first.2, "no note at T + 30,001: {notes:?}");
        assert_eq!(
            (at(60_000).1, at(60_000).2),
            (first.1, first.2),
            "no call at T + 60,000: {notes:?}"
        );
        assert_eq!(
            at(60_001).1,
            first.1 + 1,
            "one note at T + 60,001: {notes:?}"
        );
        assert!(at(60_001).2, "the old-work alert stands: {notes:?}");
        case.finish();
    }

    #[test]
    fn the_alerts_call_of_a_busy_step_stands_at_its_stop_point() {
        let case = Case::new("serve-alerts-busy");
        let clock = StoreClock::at(START);
        taken_in_under_the_pause(&case, &clock);
        support::resume(&case.layout(), &clock);
        clock.advance(60_001);
        let first = Arc::new(Mutex::new(None));
        let (seen, layout, read) = (Arc::clone(&first), case.layout(), clock.clone());
        let stops = support::stops(move |stop| {
            if let Stop::Stepped(stepped) = stop {
                let mut first = seen.lock().unwrap_or_else(PoisonError::into_inner);
                if first.is_none() {
                    *first = Some((support::idle(stepped), alert_at(&layout, &read)));
                }
            }
        });
        let host = support::host(&clock, support::done_at_first_wait(), stops);
        assert_eq!(support::entry(support::line(), case.root(), host), 0);
        let first = *first.lock().unwrap_or_else(PoisonError::into_inner);
        assert_eq!(
            first,
            Some((false, true)),
            "the first step is busy and the old-work alert stands at it"
        );
        support::delivered(&case.layout(), &clock, &["a"]);
        case.finish();
    }

    #[test]
    fn a_busy_step_behind_the_first_raises_the_alerts_once_the_period_has_passed() {
        let case = Case::new("serve-alerts-later-busy");
        let clock = StoreClock::at(START);
        taken_in_under_the_pause(&case, &clock);
        support::resume(&case.layout(), &clock);
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (log, layout, read) = (Arc::clone(&seen), case.layout(), clock.clone());
        let stops = support::stops(move |stop| {
            if let Stop::Stepped(stepped) = stop {
                let mut log = log.lock().unwrap_or_else(PoisonError::into_inner);
                log.push((support::idle(stepped), alert_at(&layout, &read)));
                if log.len() == 1 {
                    read.advance(60_001);
                }
            }
        });
        let host = support::host(&clock, support::done_at_first_wait(), stops);
        assert_eq!(support::entry(support::line(), case.root(), host), 0);
        let seen = seen.lock().unwrap_or_else(PoisonError::into_inner).clone();
        assert_eq!(
            seen[..2],
            [(false, false), (false, true)],
            "two busy steps, and the old-work alert stands at the second: {seen:?}"
        );
        support::delivered(&case.layout(), &clock, &["a"]);
        case.finish();
    }
}

mod sv_25_one_writer_replaces_the_file_on_a_change_of_reason {
    use super::*;
    use tod::serve::health::{HealthFile, Reason, Status};
    use tod_core::ports::clock::InMemoryClock;
    use tod_core::records::Timestamp;

    #[test]
    fn a_new_reason_is_written_with_the_time_of_its_write_and_a_repeat_writes_nothing() {
        let case = Case::new("serve-health-reason");
        let layout = case.layout();
        layout.make().expect("var/tod");
        let clock = Arc::new(InMemoryClock::new(Timestamp::from_millis(START)));
        let args = tod::serve::args::parse(support::line()).expect("the deployment's line");
        let mut health = HealthFile::new(
            &layout,
            args.region().clone(),
            clock.clone(),
            support::no_stops(),
        );
        let read = || {
            let file = support::health(&layout);
            let reason = file["reason"].as_str().map(str::to_owned);
            (
                reason,
                file["at_ms"].as_u64(),
                file["started_at_ms"].as_u64(),
            )
        };
        health.write(Status::Starting).expect("starting");
        clock.advance(5);
        health
            .write(Status::Unhealthy(Reason::Stores))
            .expect("unhealthy");
        assert_eq!(
            read(),
            (Some("stores".to_owned()), Some(START + 5), Some(START))
        );
        let stores = support::inode(layout.health());
        clock.advance(5);
        health
            .write(Status::Unhealthy(Reason::Spool))
            .expect("unhealthy");
        assert_eq!(
            read(),
            (Some("spool".to_owned()), Some(START + 10), Some(START))
        );
        let spool = support::inode(layout.health());
        assert_ne!(stores, spool, "a new reason replaces the file");
        clock.advance(5);
        health
            .write(Status::Unhealthy(Reason::Spool))
            .expect("unhealthy");
        assert_eq!(
            read(),
            (Some("spool".to_owned()), Some(START + 10), Some(START))
        );
        assert_eq!(
            support::inode(layout.health()),
            spool,
            "a repeat writes nothing"
        );
        case.finish();
    }
}

mod sv_27_the_start_line_follows_the_settled_start {
    use super::*;

    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    #[test]
    fn a_start_that_cannot_spawn_the_writer_returns_failure() {
        for (name, references) in [
            ("serve-writer-wired", support::references()),
            ("serve-writer-unwired", support::unwired()),
        ] {
            let case = Case::new(name);
            let ran = limited(&case, 10, &references);
            assert_eq!(ran.status.code(), Some(1), "{name}: {ran:?}");
            let (status, reason) = support::status(&case.layout());
            assert_eq!(
                (status.as_str(), reason.as_str()),
                ("unhealthy", Some("listener")),
                "{name}"
            );
            let out = String::from_utf8(ran.stdout).expect("UTF-8");
            let marks = marks(&out);
            assert_eq!(marks.first().map(String::as_str), Some("fit 8"), "{out}");
            assert_eq!(
                marks[1..marks.len() - 1],
                ["written starting none", "written unhealthy listener"],
                "{name}: the workers and the writer start ahead of the settled write: {out}"
            );
            for absent in ["written healthy", "written unhealthy gate", "@stepped"] {
                assert!(!out.contains(absent), "{name}: {out}");
            }
            assert!(!out.contains(tod::serve::STARTED), "{name}: {out}");
            case.finish();
        }
    }

    #[test]
    fn the_start_line_follows_the_settled_write_and_precedes_the_first_step() {
        let case = Case::new("serve-start-line");
        assert_eq!(tod::serve::STARTED, "tod serve: started on");
        let output = support::spawn("child", "ready", case.root(), &LINE);
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        let out = String::from_utf8(output.stdout).expect("UTF-8");
        let marks: Vec<String> = out
            .lines()
            .filter_map(|line| match line.split_once('@') {
                Some((_, mark)) => Some(format!("@{mark}")),
                None => line.contains(tod::serve::STARTED).then(|| {
                    let address = support::started(line).map(|address| address.to_string());
                    let whole = format!("{} {}", tod::serve::STARTED, address.unwrap_or_default());
                    if line == whole {
                        tod::serve::STARTED.to_owned()
                    } else {
                        line.to_owned()
                    }
                }),
            })
            .collect();
        assert_eq!(
            marks,
            [
                "@written starting",
                "@written healthy",
                tod::serve::STARTED,
                "@stepped healthy"
            ],
            "{out}"
        );
        let (ahead, behind) = out.split_once('@').expect("a first mark");
        assert!(!ahead.contains("serve"), "ahead of the first mark: {out}");
        let address = out.lines().find_map(support::started);
        let address = address.expect("the start line's address");
        let whole = format!(
            "written starting\n@written healthy\n{} {address}\n@stepped healthy\n",
            tod::serve::STARTED
        );
        assert_eq!(behind, whole, "the four lines and no other: {out}");
        case.finish();
    }

    #[test]
    fn a_settled_line_that_is_written_and_then_fails_its_rename_prints_no_start_line() {
        let case = Case::new("serve-start-unpublished");
        let output = support::spawn("child", "unpublished", case.root(), &LINE);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let out = String::from_utf8(output.stdout).expect("UTF-8");
        let (_, behind) = out.split_once('@').expect("a first mark");
        assert_eq!(
            behind, "written starting\n@written healthy\n",
            "no start line and no step: {out}"
        );
        assert!(case.layout().health().is_dir(), "the planted directory");
        case.finish();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn at_starting_the_random_device_is_closed_and_var_tod_holds_the_file_alone() {
        let case = Case::new("serve-start-order");
        let output = support::spawn("child", "order", case.root(), &LINE);
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        let out = String::from_utf8(output.stdout).expect("UTF-8");
        let marks = out.lines().filter_map(|line| line.split_once('@'));
        let marks: Vec<&str> = marks.map(|(_, mark)| mark).collect();
        assert_eq!(
            marks,
            [
                "starting 0 health.json",
                "stepped 1 client,data,health.json,health.json.next"
            ],
            "the descriptors on the random device and the names of var/tod: {out}"
        );
        case.finish();
    }

    #[cfg(target_os = "linux")]
    fn stalled(case: &Case) -> (support::Child, std::io::PipeReader, usize, support::StandIn) {
        use std::process::Stdio;
        use support::ERR;
        let (reader, writer) = std::io::pipe().expect("a pipe");
        let mut command = support::rerun("child", "stalled", case.root(), &LINE);
        command
            .stdin(Stdio::piped())
            .stdout(writer)
            .stderr(Stdio::piped());
        let stand_in = support::StandIn::serving(&support::keys());
        support::give(&mut command, &stand_in, &support::references());
        let mut child = support::Child::start(command, "stalled");
        let filled = child.line(ERR, "@filled ");
        let filled: usize = filled["@filled ".len()..].parse().expect("a count");
        assert!(filled > 0, "the child filled its standard output");
        assert_eq!(child.line(ERR, "@waited "), "@waited 2");
        support::delivered(&case.layout(), &StoreClock::at(START), &["a"]);
        (child, reader, filled, stand_in)
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_pending_start_line_at_exit_returns_failure() {
        let case = Case::new("serve-stalled-exit");
        let (mut child, reader, _, _stand_in) = stalled(&case);
        child.close_input();
        let ran = child.ended();
        assert_eq!(ran.status.code(), Some(1), "{ran:?}");
        drop(reader);
        case.finish();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_pending_start_line_at_exit_is_named_on_standard_error() {
        let case = Case::new("serve-stalled-named");
        let (mut child, reader, _, _stand_in) = stalled(&case);
        child.close_input();
        let ran = child.ended();
        assert_eq!(ran.status.code(), Some(1), "{ran:?}");
        let err = stderr(&ran);
        let line = "tod serve: root: standard output: the start line was not written inside 100 ms";
        assert_eq!(err.lines().last(), Some(line), "{err}");
        assert!(err.ends_with('\n'), "{err}");
        let lines = err.lines().filter(|line| line.starts_with("tod serve"));
        assert_eq!(lines.count(), 1, "{err}");
        drop(reader);
        case.finish();
    }

    #[cfg(target_os = "linux")]
    fn shared(role: &str, words: &[&str], health: (String, serde_json::Value)) {
        let case = Case::new(&format!("serve-{}", role.replace(' ', "-")));
        let (reader, writer) = std::io::pipe().expect("a pipe");
        let shared = writer.try_clone().expect("a second handle of the pipe");
        let mut command = support::rerun("child", role, case.root(), words);
        command.stdout(writer).stderr(shared);
        let stand_in = support::StandIn::serving(&support::keys());
        support::give(&mut command, &stand_in, &support::references());
        let ran = support::Child::start(command, role).ended();
        assert_eq!(ran.status.code(), Some(1), "{role}: {ran:?}");
        assert_eq!(support::status(&case.layout()), health, "{role}");
        drop(reader);
        case.finish();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_late_start_line_on_one_blocked_stream_of_both_outputs_ends_the_child_at_status_1() {
        shared("clean shared", &LINE, support::healthy());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_late_fault_line_on_one_blocked_stream_of_both_outputs_ends_the_child_at_status_1() {
        shared("fault shared", &LINE, support::unhealthy("stores"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_refused_start_on_one_blocked_stream_of_both_outputs_ends_the_child_at_status_1() {
        let taken = std::net::TcpListener::bind("127.0.0.1:0").expect("a port on loopback");
        let port = taken.local_addr().expect("the port").port().to_string();
        let words = line_with("--port", &port);
        shared("bind shared", &words, support::unhealthy("listener"));
        drop(taken);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_standard_output_that_blocks_holds_the_start_line_and_not_the_worker() {
        use support::OUT;
        let case = Case::new("serve-stalled-out");
        let (mut child, reader, filled, _stand_in) = stalled(&case);
        child.attach(OUT, reader, filled + support::CAPTURE);
        let started = child.line(OUT, tod::serve::STARTED);
        let address = support::started(&started).expect("the start line's address");
        assert_eq!(started, format!("{} {address}", tod::serve::STARTED));
        child.close_input();
        let ran = child.ended();
        assert_eq!(ran.status.code(), Some(0), "{}", ran.status);
        let out = String::from_utf8(ran.stdout).expect("UTF-8");
        let lines = out.lines().filter(|line| support::started(line).is_some());
        assert_eq!(lines.count(), 1, "the start line, once");
        let body = out.strip_suffix(&format!("{started}\n"));
        let body = body.expect("the start line ends standard output");
        let run = body.len() - body.trim_end_matches('\n').len();
        assert_eq!(
            run, filled,
            "the line ends ahead of the start line are the whole fill"
        );
        case.finish();
    }
}

mod sv_10_the_start_reads_the_registration_it_set_up {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use tod_core::ports::blob_store::BlobStore;
    use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
    use tod_core::records::{
        Authority, CompartmentId, Key, Position, Scope, ScopeId, SourceCursor, Timestamp,
    };

    fn refused(case: &Case) {
        refused_with(case, "stores");
    }

    fn refused_with(case: &Case, reason: &str) {
        let before = support::listing(case.layout().data());
        let (stops, written) = support::written();
        let clock = StoreClock::at(START);
        let rows = support::versioned(&support::open_records(&case.layout(), &clock));
        let host = support::host(&clock, support::done_at_first_wait(), stops);
        assert_eq!(support::entry(support::line(), case.root(), host), 1);
        assert_eq!(support::words_of(&written), ["starting", "unhealthy"]);
        let (status, found) = support::status(&case.layout());
        assert_eq!(
            (status.as_str(), found.as_str()),
            ("unhealthy", Some(reason))
        );
        assert_eq!(
            support::listing(case.layout().data()),
            before,
            "data is not rebuilt"
        );
        assert_eq!(
            support::versioned(&support::open_records(&case.layout(), &clock)),
            rows,
            "the refused start leaves each record at its version"
        );
    }

    fn compartment_file(case: &Case, clock: &StoreClock) -> std::path::PathBuf {
        let records = support::open_records(&case.layout(), clock);
        let compartment = CompartmentId::of(support::registered(&records));
        let hex: String = compartment
            .scope()
            .to_bytes()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        case.layout().data().join("blobs").join(format!("{hex}.db"))
    }

    #[test]
    fn a_registered_compartment_that_does_not_open_ends_the_start_unhealthy() {
        let case = Case::new("serve-compartment-mode");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        let file = compartment_file(&case, &clock);
        let mode = |bits| std::fs::set_permissions(&file, std::fs::Permissions::from_mode(bits));
        mode(0o640).expect("a group bit on the compartment's file");
        refused(&case);
        mode(0o600).expect("the compartment's file at mode 0600");
        assert_eq!(start(&case), 0);
        assert_eq!(support::status(&case.layout()), support::healthy());
        case.finish();
    }

    #[test]
    fn a_compartment_file_with_a_group_bit_is_named_by_the_registration_s_read() {
        let case = Case::new("serve-compartment-named");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        let file = compartment_file(&case, &clock);
        let mode = |bits| std::fs::set_permissions(&file, std::fs::Permissions::from_mode(bits));
        mode(0o640).expect("a group bit on the compartment's file");
        let ran = support::spawn("child", CHILD, case.root(), &LINE);
        assert_eq!(ran.status.code(), Some(1), "{ran:?}");
        let blobs = case.layout().data().join("blobs");
        let found =
            "the blob of no bytes does not read back: refused: the compartment's file: ModeBits";
        let line = format!("tod serve: stores: {}: {found}\n", blobs.display());
        assert_eq!(stderr(&ran), line);
        assert_eq!(
            support::status(&case.layout()),
            support::unhealthy("stores")
        );
        mode(0o600).expect("the compartment's file at mode 0600");
        case.finish();
    }

    #[test]
    fn a_registered_compartment_without_its_empty_blob_ends_the_start_unhealthy() {
        let case = Case::new("serve-compartment-absent");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        let file = compartment_file(&case, &clock);
        std::fs::rename(&file, case.root().join("compartment.db")).expect("the file moves away");
        refused(&case);
        assert!(!file.exists(), "the start puts no blob of its own");
        case.finish();
    }

    #[test]
    fn a_registered_compartment_whose_file_holds_no_empty_blob_ends_the_start_unhealthy() {
        let case = Case::new("serve-compartment-payload");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        let file = compartment_file(&case, &clock);
        let connection = rusqlite::Connection::open(&file).expect("the compartment opens");
        let removed = connection.execute("DELETE FROM blob WHERE length(data) = 0", []);
        assert_eq!(removed.expect("the delete"), 1, "the blob of no bytes");
        drop(connection);
        refused(&case);
        let opened = tod::stores::open_on(case.layout().data(), clock.host());
        let opened = opened.expect("the stores open");
        let compartment = CompartmentId::of(support::registered(&opened.records));
        let empty = tod_core::records::ContentHash::of(&[]);
        assert_eq!(
            opened.blobs.get(compartment, &empty),
            Ok(None),
            "the refused start puts no blob of its own"
        );
        opened
            .blobs
            .put(compartment, &[])
            .expect("the blob of no bytes");
        drop(opened);
        assert_eq!(
            start(&case),
            0,
            "the control: with the blob the start opens"
        );
        assert_eq!(support::status(&case.layout()), support::healthy());
        case.finish();
    }

    fn replanted(
        case: &Case,
        clock: &StoreClock,
        change: impl FnOnce(&mut tod_core::records::Scope),
    ) {
        let records = support::open_records(&case.layout(), clock);
        let id = support::registered(&records);
        let row = records
            .get(&Key::Scope(id))
            .expect("a read")
            .expect("the scope");
        let version = row.version();
        let Record::Scope(mut scope) = row.into_record() else {
            panic!("a scope")
        };
        change(&mut scope);
        records
            .commit(Transaction::new().put(Record::Scope(scope), Expect::Version(version)))
            .expect("the planted scope");
    }

    #[test]
    fn a_registered_scope_with_a_parent_ends_the_start_unhealthy() {
        let case = Case::new("serve-scope-parent");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        let absent = ScopeId::mint(Timestamp::from_millis(START), 99).expect("a scope id");
        replanted(&case, &clock, |scope| scope.parent = Some(absent));
        let rows = support::rows(
            &support::open_records(&case.layout(), &clock),
            tod_core::ports::record_store::RecordKind::Scope,
        );
        refused(&case);
        let after = support::rows(
            &support::open_records(&case.layout(), &clock),
            tod_core::ports::record_store::RecordKind::Scope,
        );
        assert_eq!(rows, after, "the scope stays as planted");
        case.finish();
    }

    #[test]
    fn a_registered_scope_placed_under_another_scope_ends_the_start_unhealthy() {
        let case = Case::new("serve-scope-placement");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        let other = ScopeId::mint(Timestamp::from_millis(START), 98).expect("a scope id");
        replanted(&case, &clock, |scope| scope.scope = other);
        refused(&case);
        case.finish();
    }

    fn recursored(case: &Case, clock: &StoreClock, change: impl FnOnce(&mut SourceCursor)) {
        let records = support::open_records(&case.layout(), clock);
        let key = Key::SourceCursor(support::source());
        let row = records.get(&key).expect("a read").expect("the cursor");
        let version = row.version();
        let Record::SourceCursor(mut cursor) = row.into_record() else {
            panic!("a cursor")
        };
        change(&mut cursor);
        records
            .commit(Transaction::new().put(Record::SourceCursor(cursor), Expect::Version(version)))
            .expect("the planted cursor");
    }

    fn stored(case: &Case, clock: &StoreClock) -> Position {
        let records = support::open_records(&case.layout(), clock);
        let key = Key::SourceCursor(support::source());
        let row = records.get(&key).expect("a read").expect("the cursor");
        let Record::SourceCursor(cursor) = row.into_record() else {
            panic!("a cursor")
        };
        cursor.position
    }

    #[test]
    fn a_cursor_above_the_spools_last_position_ends_the_start_unhealthy_with_spool() {
        let case = Case::new("serve-cursor-above");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        let held = stored(&case, &clock);
        support::append(&case.layout(), &["a"]);
        let spool = case.layout().data().join(tod::serve::layout::SPOOL);
        let spool = tod_intake_spool::IntakeSpool::open(&spool).expect("the case's spool handle");
        let last = spool.last(&support::source()).expect("the last position");
        drop(spool);
        let above = Position::new(last.get() + 1).expect("a position");
        recursored(&case, &clock, |cursor| cursor.position = above);
        refused_with(&case, "spool");
        let (stood, at) = (above.get(), last.get());
        refused_line(
            &case,
            &format!("the stored cursor {stood} stands past the last position {at}"),
        );
        #[cfg(target_os = "linux")]
        assert_eq!(
            sv_27_the_listeners_rows::watched(
                &case,
                "bound",
                &support::StandIn::serving(&support::keys())
            ),
            sv_27_the_listeners_rows::unbound(0, "spool"),
            "the refused start reads no reference and holds no listening socket"
        );
        recursored(&case, &clock, |cursor| cursor.position = last);
        refused_with(&case, "spool");
        recursored(&case, &clock, |cursor| cursor.position = held);
        assert_eq!(start(&case), 0, "the start takes the delivery in");
        assert_eq!(stored(&case, &clock), last);
        assert_eq!(start(&case), 0, "at the last position the start goes on");
        assert_eq!(support::status(&case.layout()), support::healthy());
        case.finish();
    }

    type Kept = Vec<(std::path::PathBuf, std::path::PathBuf)>;

    fn kept(case: &Case, part: &str) -> Kept {
        let dir = case.layout().data().join(part);
        let copy = case.root().join(format!("kept-{part}"));
        std::fs::create_dir(&copy).expect("a directory of the case");
        let entries = std::fs::read_dir(&dir).expect("a listing of the part");
        let copied = entries.map(|entry| {
            let at = entry.expect("an entry").path();
            let kept = copy.join(at.file_name().expect("a file's name"));
            std::fs::copy(&at, &kept).expect("a copy of the file");
            (at, kept)
        });
        copied.collect()
    }

    fn put_back(kept: &Kept) {
        for (at, copy) in kept {
            std::fs::copy(copy, at).expect("the kept file is written back");
        }
    }

    fn spool_handle(case: &Case) -> tod_intake_spool::IntakeSpool {
        let spool = case.layout().data().join(tod::serve::layout::SPOOL);
        tod_intake_spool::IntakeSpool::open(&spool).expect("the case's spool handle")
    }

    fn acked(case: &Case) -> Position {
        let acked = spool_handle(case).acked(&support::source());
        acked.expect("the acknowledged position")
    }

    fn refused_line(case: &Case, found: &str) {
        let ran = support::spawn("child", CHILD, case.root(), &LINE);
        assert_eq!(ran.status.code(), Some(1), "{ran:?}");
        let spool = case.layout().data().join(tod::serve::layout::SPOOL);
        let line = format!("tod serve: spool: {}: {found}\n", spool.display());
        assert_eq!(stderr(&ran), line);
    }

    #[test]
    fn an_older_spool_main_file_laid_beside_the_empty_log_of_a_newer_life_refuses_the_start() {
        let clock = StoreClock::at(START);
        let case = Case::new("serve-older-main-newer-log");
        drop(support::wired(&case, &clock));
        support::append(&case.layout(), &["a", "b"]);
        let copies = kept(&case, tod::serve::layout::SPOOL);
        assert_eq!(start(&case), 0);
        support::append(&case.layout(), &["c"]);
        assert_eq!(start(&case), 0);
        support::delivered(&case.layout(), &clock, &["a", "b", "c"]);
        let cursor = stored(&case, &clock);
        let spool = case.layout().data().join(tod::serve::layout::SPOOL);
        let main = spool.join(tod_intake_spool::FILE_NAME);
        let log = spool.join(format!("{}-wal", tod_intake_spool::FILE_NAME));
        let newer = std::fs::read(&main).expect("the newer life's main file");
        let (_, older) = copies
            .iter()
            .find(|(at, _)| *at == main)
            .expect("the kept main file");
        let older = std::fs::read(older).expect("the older life's main file");
        let logged = std::fs::metadata(&log).map(|log| log.len() > 32);
        assert_eq!(
            (newer != older, logged.ok()),
            (true, Some(false)),
            "the kept main file differs from the newer life's, whose log holds no frame"
        );
        std::fs::write(&main, &older).expect("the older main file is laid beside the newer log");
        let (stood, at) = (cursor.get(), cursor.get() - 1);
        refused_line(
            &case,
            &format!("the stored cursor {stood} stands past the last position {at}"),
        );
        case.finish();
    }

    #[test]
    fn an_older_spool_main_file_laid_beside_the_log_of_a_killed_newer_life_and_then_a_start() {
        use std::os::unix::process::ExitStatusExt;
        use std::process::Stdio;
        use tod_core::ports::intake::Intake;
        let (clock, source) = (StoreClock::at(START), support::source());
        let case = Case::new("serve-older-main-killed-log");
        drop(support::wired(&case, &clock));
        support::append(&case.layout(), &["a", "b"]);
        let copies = kept(&case, tod::serve::layout::SPOOL);
        assert_eq!(start(&case), 0);
        support::append(&case.layout(), &["c"]);
        let mut command = support::rerun("child", "hold", case.root(), &LINE);
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let stand_in = support::StandIn::serving(&support::keys());
        support::give(&mut command, &stand_in, &support::references());
        let mut newer_life = support::Child::start(command, "hold").keeping(stand_in);
        newer_life.line(support::OUT, "@waiting");
        let killed = newer_life.kill();
        assert_eq!(killed.status.signal(), Some(9), "{killed:?}");
        support::delivered(&case.layout(), &clock, &["a", "b", "c"]);
        let cursor = stored(&case, &clock);
        let spool = case.layout().data().join(tod::serve::layout::SPOOL);
        let main = spool.join(tod_intake_spool::FILE_NAME);
        let log = spool.join(format!("{}-wal", tod_intake_spool::FILE_NAME));
        let newer = std::fs::read(&main).expect("the newer life's main file");
        let (_, older) = copies
            .iter()
            .find(|(at, _)| *at == main)
            .expect("the kept main file");
        let older = std::fs::read(older).expect("the older life's main file");
        let logged = std::fs::metadata(&log).map(|log| log.len() > 32);
        assert_eq!(
            (newer != older, logged.ok()),
            (true, Some(true)),
            "the kept main file differs from the newer life's, whose log holds frames"
        );
        std::fs::write(&main, &older).expect("the older main file is laid beside the newer log");
        assert_eq!(start(&case), 0, "the start's status");
        assert_eq!(
            support::status(&case.layout()),
            support::healthy(),
            "the health document's word"
        );
        let ran = support::spawn("child", CHILD, case.root(), &LINE);
        let out = String::from_utf8_lossy(&ran.stdout).into_owned();
        let lines: Vec<&str> = out
            .lines()
            .filter(|line| line.contains("tod serve:"))
            .collect();
        let named = lines.first().and_then(|line| support::started(line));
        assert_eq!(
            (
                ran.status.code(),
                stderr(&ran),
                lines.len(),
                named.is_some()
            ),
            (Some(0), String::new(), 1, true),
            "a second start prints the start line alone: {out}"
        );
        let handle = spool_handle(&case);
        let read = handle.read(&source, Position::START, 8);
        assert_eq!(
            (
                handle.last(&source),
                handle.acked(&source),
                read.map(|batch| batch.arrivals().len())
            ),
            (Ok(cursor), Ok(cursor), Ok(0)),
            "the spool reads the newer life's positions and no delivery"
        );
        drop(handle);
        support::delivered(&case.layout(), &clock, &["a", "b", "c"]);
        case.finish();
    }

    #[test]
    fn an_older_record_store_beside_a_spool_that_acknowledged_past_it_ends_the_start_unhealthy_with_spool()
     {
        let case = Case::new("serve-older-records");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        let cursor = stored(&case, &clock);
        let copies = kept(&case, tod::stores::RECORDS);
        support::append(&case.layout(), &["a", "b", "c"]);
        assert_eq!(start(&case), 0);
        support::delivered(&case.layout(), &clock, &["a", "b", "c"]);
        put_back(&copies);
        assert_eq!(stored(&case, &clock), cursor, "the older cursor");
        let acked = acked(&case);
        assert_eq!(
            acked.get(),
            cursor.get() + 3,
            "the spool acknowledged three"
        );
        refused_with(&case, "spool");
        let (acked, cursor) = (acked.get(), cursor.get());
        let found =
            format!("the acknowledged position {acked} stands above the stored cursor {cursor}");
        refused_line(&case, &found);
        case.finish();
    }

    #[test]
    fn an_older_record_store_beside_a_full_drained_spool_ends_the_start_unhealthy_with_spool() {
        let case = Case::new("serve-older-records-full");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        let cursor = stored(&case, &clock);
        let full = cursor.get() + (1 << 20);
        let ceiling = i64::try_from(full).expect("a position");
        let filled = support::spool_file(&case.layout()).execute(
            "INSERT INTO source (name, last, acked) VALUES (?1, ?2, ?2)",
            rusqlite::params![support::source().as_str().as_bytes(), ceiling],
        );
        assert_eq!(filled.expect("the source's row"), 1, "a full source");
        let (spool, source) = (spool_handle(&case), support::source());
        let acked = spool.acked(&source).expect("the acknowledged position");
        assert_eq!(acked.get(), full, "each position is acknowledged");
        assert_eq!(spool.left(&source).ok(), Some(0), "no position is left");
        drop(spool);
        refused_with(&case, "spool");
        let stood = cursor.get();
        let found =
            format!("the acknowledged position {full} stands above the stored cursor {stood}");
        refused_line(&case, &found);
        recursored(&case, &clock, |cursor| cursor.position = acked);
        assert_eq!(start(&case), 0, "a cursor at the acknowledged position");
        case.finish();
    }

    #[test]
    fn an_older_spool_put_back_and_appended_past_the_cursor_ends_the_start_unhealthy_with_spool() {
        use tod_core::ports::intake::Intake;
        use tod_core::records::{DeliveryId, DeliveryKey};
        let (clock, source) = (StoreClock::at(START), support::source());
        let case = Case::new("serve-older-spool-admitted");
        drop(support::wired(&case, &clock));
        support::append(&case.layout(), &["a", "b"]);
        let copies = kept(&case, tod::serve::layout::SPOOL);
        assert_eq!(start(&case), 0);
        support::delivered(&case.layout(), &clock, &["a", "b"]);
        put_back(&copies);
        let cursor = stored(&case, &clock);
        assert_eq!(
            acked(&case).get() + 2,
            cursor.get(),
            "an acknowledgement that did not land"
        );
        assert_eq!(start(&case), 0, "both deliveries have their events");
        assert_eq!(support::status(&case.layout()), support::healthy());
        assert_eq!(
            acked(&case),
            cursor,
            "the acknowledged position reaches the cursor"
        );
        case.finish();

        let case = Case::new("serve-older-spool");
        assert_eq!(start(&case), 0);
        let copies = kept(&case, tod::serve::layout::SPOOL);
        support::append(&case.layout(), &["a", "b", "c"]);
        assert_eq!(start(&case), 0);
        support::delivered(&case.layout(), &clock, &["a", "b", "c"]);
        put_back(&copies);
        refused_with(&case, "spool");
        let stood = stored(&case, &clock).get();
        let at = spool_handle(&case)
            .last(&source)
            .expect("the last position");
        let at = at.get();
        refused_line(
            &case,
            &format!("the stored cursor {stood} stands past the last position {at}"),
        );
        let later = ["d", "e", "f", "g"];
        support::append(&case.layout(), &later);
        let (cursor, before) = (stored(&case, &clock), acked(&case));
        let last = spool_handle(&case)
            .last(&source)
            .expect("the last position");
        assert_eq!(
            last.get(),
            cursor.get() + 1,
            "the last position stands one above the cursor"
        );
        assert_eq!(
            cursor.get(),
            before.get() + 3,
            "the cursor stands three above"
        );
        refused_with(&case, "spool");
        let (first, stood) = (before.get() + 1, cursor.get());
        let found = format!(
            "the delivery at position {first}, under the stored cursor {stood}, has no event"
        );
        refused_line(&case, &found);
        assert_eq!(
            acked(&case),
            before,
            "the acknowledged position stands where it stood"
        );
        let read = spool_handle(&case).read(&source, Position::START, 30);
        let read = read.expect("a read of the spool");
        let keys: Vec<&str> = read
            .arrivals()
            .iter()
            .map(|arrival| arrival.key().as_str())
            .collect();
        assert_eq!(keys, later, "the four deliveries read back from the spool");
        let records = support::open_records(&case.layout(), &clock);
        for key in later {
            let key = DeliveryKey::new(key).expect("a delivery key");
            let found = records.event_by_delivery(&DeliveryId::new(source.clone(), key));
            assert_eq!(
                found.expect("a lookup"),
                None,
                "no event holds the delivery"
            );
        }
        drop(records);
        case.finish();
    }

    pub(super) fn admitted(
        case: &Case,
        clock: &StoreClock,
        appended: &[&str],
        taken: &[&str],
    ) -> Position {
        drop(support::wired(case, clock));
        support::append(&case.layout(), appended);
        let copies = kept(case, tod::serve::layout::SPOOL);
        assert_eq!(start(case), 0);
        support::delivered(&case.layout(), clock, taken);
        put_back(&copies);
        let cursor = stored(case, clock);
        let gap = u64::try_from(appended.len()).expect("a count of keys");
        assert_eq!(
            acked(case).get() + gap,
            cursor.get(),
            "the gap under the cursor"
        );
        cursor
    }

    const KEYS: [&str; 8] = ["k0", "k1", "k2", "k3", "k4", "k5", "k6", "k7"];

    fn cycled(count: usize) -> Vec<&'static str> {
        KEYS.into_iter().cycle().take(count).collect()
    }

    #[test]
    fn a_check_of_more_deliveries_than_one_read_holds_reads_on_from_the_first_reads_position() {
        use tod_core::ports::intake::{COMMIT_BOUND, Intake};
        use tod_core::records::{DeliveryId, DeliveryKey};
        let (clock, source) = (StoreClock::at(START), support::source());
        let bound = u64::try_from(COMMIT_BOUND).expect("the bound");
        let names = cycled(COMMIT_BOUND + 2);

        let case = Case::new("serve-held-two-reads-admitted");
        let cursor = admitted(&case, &clock, &names[..=COMMIT_BOUND], &KEYS);
        assert_eq!(acked(&case).get() + bound + 1, cursor.get(), "two reads");
        assert_eq!(start(&case), 0, "each delivery of both reads has its event");
        assert_eq!(support::status(&case.layout()), support::healthy());
        assert_eq!(
            acked(&case),
            cursor,
            "the acknowledged position reaches the cursor"
        );
        case.finish();

        let case = Case::new("serve-held-two-reads");
        assert_eq!(start(&case), 0);
        let copies = kept(&case, tod::serve::layout::SPOOL);
        support::append(&case.layout(), &names);
        assert_eq!(start(&case), 0);
        support::delivered(&case.layout(), &clock, &KEYS);
        put_back(&copies);
        support::append(&case.layout(), &names[..=COMMIT_BOUND]);
        support::append(&case.layout(), &["new"]);
        let (cursor, before) = (stored(&case, &clock), acked(&case));
        assert_eq!(before.get() + bound + 2, cursor.get(), "two reads");
        let last = spool_handle(&case).last(&source);
        assert_eq!(last.expect("the last position"), cursor);
        refused_with(&case, "spool");
        let stood = cursor.get();
        let found = format!(
            "the delivery at position {stood}, under the stored cursor {stood}, has no event"
        );
        refused_line(&case, &found);
        assert_eq!(
            acked(&case),
            before,
            "the acknowledged position stands where it stood"
        );
        let spool = spool_handle(&case);
        let first = spool.read(&source, Position::START, COMMIT_BOUND);
        let first = first.expect("the first read of the spool");
        let second = spool.read(&source, first.position(), COMMIT_BOUND);
        let second = second.expect("the second read of the spool");
        let read: Vec<&str> = second
            .arrivals()
            .iter()
            .map(|arrival| arrival.key().as_str())
            .collect();
        assert_eq!(
            read,
            [names[COMMIT_BOUND], "new"],
            "a delivery with its event ahead"
        );
        let records = support::open_records(&case.layout(), &clock);
        let new = DeliveryKey::new("new").expect("a delivery key");
        let found = records.event_by_delivery(&DeliveryId::new(source, new));
        assert_eq!(
            found.expect("a lookup"),
            None,
            "no event holds the delivery"
        );
        drop(records);
        drop(spool);
        case.finish();
    }

    #[test]
    fn a_check_of_ten_reads_writes_each_tenth_once_and_settles_healthy() {
        use tod_core::ports::intake::COMMIT_BOUND;
        let clock = StoreClock::at(START);
        let case = Case::new("serve-held-tenths");
        let cursor = admitted(&case, &clock, &cycled(10 * COMMIT_BOUND), &KEYS);
        assert_eq!(acked(&case).get() + 300, cursor.get(), "a gap of 300");
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (layout, log) = (case.layout(), Arc::clone(&seen));
        let stops = support::stops(move |stop| {
            if let Stop::Cleared = stop {
                let status = support::status(&layout);
                log.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(status);
            }
        });
        let host = support::host(&clock, support::done_at_first_wait(), stops);
        assert_eq!(support::entry(support::line(), case.root(), host), 0);
        let starting = |reason| ("starting".to_owned(), reason);
        let tenths = (0..=10).map(|n| starting(format!("spool-check-{n}-of-10").into()));
        let mut expected = vec![support::healthy(), starting(serde_json::Value::Null)];
        expected.extend(tenths);
        let seen = seen.lock().unwrap_or_else(PoisonError::into_inner).clone();
        assert_eq!(seen, expected);
        assert_eq!(support::status(&case.layout()), support::healthy());
        assert_eq!(
            acked(&case),
            cursor,
            "the acknowledged position reaches the cursor"
        );
        case.finish();

        let names = cycled(COMMIT_BOUND + 2);
        let case = Case::new("serve-held-tenths-refused");
        assert_eq!(start(&case), 0);
        let copies = kept(&case, tod::serve::layout::SPOOL);
        support::append(&case.layout(), &names);
        assert_eq!(start(&case), 0);
        support::delivered(&case.layout(), &clock, &KEYS);
        put_back(&copies);
        support::append(&case.layout(), &names[..=COMMIT_BOUND]);
        support::append(&case.layout(), &["new"]);
        let gap = stored(&case, &clock).get() - acked(&case).get();
        assert_eq!(gap, 32, "a second read whose last delivery has no event");
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (layout, log) = (case.layout(), Arc::clone(&seen));
        let stops = support::stops(move |stop| {
            if let Stop::Cleared = stop {
                let status = support::status(&layout);
                log.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(status);
            }
        });
        let host = support::host(&clock, support::done_at_first_wait(), stops);
        assert_eq!(support::entry(support::line(), case.root(), host), 1);
        let judged =
            ["spool-check-0-of-10", "spool-check-9-of-10"].map(|text| starting(text.into()));
        let mut expected = vec![support::healthy(), starting(serde_json::Value::Null)];
        expected.extend(judged);
        let seen = seen.lock().unwrap_or_else(PoisonError::into_inner).clone();
        assert_eq!(seen, expected, "no progress behind the refused read");
        let unhealthy = ("unhealthy".to_owned(), serde_json::Value::from("spool"));
        assert_eq!(support::status(&case.layout()), unhealthy);
        let observed = |case: &Case, fails: usize| {
            let seen = Arc::new(Mutex::new(Vec::new()));
            let (layout, log) = (case.layout(), Arc::clone(&seen));
            let stops = support::stops(move |stop| {
                if let Stop::Cleared = stop {
                    let mut log = log.lock().unwrap_or_else(PoisonError::into_inner);
                    log.push(support::status(&layout));
                    if log.len() == fails {
                        std::fs::write(layout.health_new(), "planted\n")
                            .expect("an entry at the temporary name");
                    }
                }
            });
            let host = support::host(&clock, support::done_at_first_wait(), stops);
            let code = support::entry(support::line(), case.root(), host);
            let seen = seen.lock().unwrap_or_else(PoisonError::into_inner).clone();
            (code, seen)
        };
        let below = i64::try_from(stored(&case, &clock).get() - 1).expect("a position");
        let removed = support::spool_file(&case.layout())
            .execute("DELETE FROM delivery WHERE position = ?1", [below]);
        assert_eq!(removed.expect("the delete"), 1, "a row of the second read");
        expected[0] = unhealthy.clone();
        let ran = observed(&case, 0);
        assert_eq!(ran, (1, expected), "no progress behind the failed read");
        assert_eq!(support::status(&case.layout()), unhealthy);
        let first = i64::try_from(acked(&case).get() + 1).expect("the first position to read");
        let removed = support::spool_file(&case.layout())
            .execute("DELETE FROM delivery WHERE position = ?1", [first]);
        assert_eq!(removed.expect("the delete"), 1, "a row of the first read");
        let expected = vec![
            unhealthy.clone(),
            starting(serde_json::Value::Null),
            starting("spool-check-0-of-10".into()),
        ];
        assert_eq!(observed(&case, 0), (1, expected), "a failed first read");
        assert_eq!(support::status(&case.layout()), unhealthy);
        case.finish();

        let case = Case::new("serve-held-tenths-dropped");
        let cursor = admitted(&case, &clock, &KEYS, &KEYS);
        let null = starting(serde_json::Value::Null);
        let ten = starting("spool-check-10-of-10".into());
        let expected = vec![support::healthy(), null.clone(), null, ten];
        let ran = observed(&case, 2);
        assert_eq!(ran, (0, expected), "the failed write of tenth 0 is dropped");
        assert_eq!(support::status(&case.layout()), support::healthy());
        assert_eq!(
            acked(&case),
            cursor,
            "the acknowledged position reaches the cursor"
        );
        case.finish();
    }

    #[test]
    fn a_failed_read_of_the_deliveries_under_the_cursor_ends_the_start_unhealthy_with_spool() {
        let clock = StoreClock::at(START);
        let case = Case::new("serve-held-unread");
        let cursor = admitted(&case, &clock, &["a", "b"], &["a", "b"]);
        let below = i64::try_from(cursor.get() - 1).expect("a position");
        let removed = support::spool_file(&case.layout())
            .execute("DELETE FROM delivery WHERE position = ?1", [below]);
        assert_eq!(removed.expect("the delete"), 1, "the first delivery's row");
        let (spool, source) = (spool_handle(&case), support::source());
        assert_eq!(spool.last(&source).expect("the last position"), cursor);
        assert_eq!(
            spool
                .acked(&source)
                .expect("the acknowledged position")
                .get()
                + 2,
            cursor.get()
        );
        assert!(
            spool.left(&source).is_ok(),
            "the count of positions left reads"
        );
        drop(spool);
        refused_with(&case, "spool");
        refused_line(
            &case,
            "unavailable: the source's stored deliveries are damaged",
        );
        case.finish();
    }

    #[test]
    fn a_failed_read_of_the_spools_positions_ends_the_start_unhealthy_with_spool() {
        let case = Case::new("serve-positions-unread");
        assert_eq!(start(&case), 0);
        drop(support::orphan(&case.layout()));
        let read = spool_handle(&case).last(&support::source());
        assert!(read.is_err(), "the last position does not read");
        refused_with(&case, "spool");
        refused_line(
            &case,
            "unavailable: the source's stored deliveries are damaged",
        );
        case.finish();
    }

    #[test]
    fn a_failed_lookup_of_an_event_under_the_cursor_ends_the_start_unhealthy_with_stores() {
        use tod_core::ports::record_store::RecordKind;
        let clock = StoreClock::at(START);
        let case = Case::new("serve-held-lookup");
        admitted(&case, &clock, &["a", "b"], &["a", "b"]);
        let records = case.layout().data().join(tod::stores::RECORDS);
        let file = records.join(tod_store_sqlite::FILE_NAME);
        let connection = rusqlite::Connection::open(file).expect("a connection of the case");
        let damaged = connection.execute(
            "UPDATE record SET body = x'00' WHERE kind = ?1",
            [RecordKind::Event.code()],
        );
        assert_eq!(damaged.expect("the update"), 2, "the two events' bodies");
        drop(connection);
        let (stops, written) = support::written();
        let host = support::host(&clock, support::done_at_first_wait(), stops);
        assert_eq!(support::entry(support::line(), case.root(), host), 1);
        assert_eq!(support::words_of(&written), ["starting", "unhealthy"]);
        assert_eq!(
            support::status(&case.layout()),
            support::unhealthy("stores")
        );
        let ran = support::spawn("child", CHILD, case.root(), &LINE);
        assert_eq!(ran.status.code(), Some(1), "{ran:?}");
        let line = format!(
            "tod serve: stores: {}: unavailable: a stored record is damaged\n",
            records.display()
        );
        assert_eq!(stderr(&ran), line);
        case.finish();
    }

    #[test]
    fn each_refused_read_of_the_registration_is_named_on_standard_error() {
        let clock = StoreClock::at(START);
        let named = |case: &Case, word: &str, part: &str, found: &str| {
            let ran = support::spawn("child", CHILD, case.root(), &LINE);
            assert_eq!(ran.status.code(), Some(1), "{found}: {ran:?}");
            let at = case.layout().data().join(part);
            let line = format!("tod serve: {word}: {}: {found}\n", at.display());
            assert_eq!(stderr(&ran), line);
            let health = support::status(&case.layout());
            assert_eq!(health, support::unhealthy(word), "{found}");
        };
        let built = |name: &str| {
            let case = Case::new(name);
            assert_eq!(start(&case), 0, "{name}: a first start");
            case
        };

        let case = built("serve-registration-parent");
        let absent = ScopeId::mint(Timestamp::from_millis(START), 99).expect("a scope id");
        replanted(&case, &clock, |scope| scope.parent = Some(absent));
        let found = "the cursor of intake or its scope does not read as a root scope";
        named(&case, "stores", "records", found);
        case.finish();

        let case = built("serve-registration-grant");
        replanted(&case, &clock, |scope| scope.authority = Authority::empty());
        let found = "the registration names another compartment, grant or publish set";
        named(&case, "stores", "records", found);
        case.finish();

        let case = built("serve-registration-second");
        let records = support::open_records(&case.layout(), &clock);
        let key = Key::SourceCursor(support::source());
        let row = records.get(&key).expect("a read").expect("the cursor");
        let Record::SourceCursor(mut second) = row.into_record() else {
            panic!("a cursor")
        };
        second.source = tod_core::records::SourceId::new("second").expect("a source's name");
        records
            .commit(Transaction::new().put(Record::SourceCursor(second), Expect::Absent))
            .expect("a second cursor");
        drop(records);
        let found = "the store holds another count of source cursors than one";
        named(&case, "stores", "records", found);
        case.finish();

        let case = built("serve-registration-above");
        support::append(&case.layout(), &["a"]);
        let spool = case.layout().data().join(tod::serve::layout::SPOOL);
        let spool = tod_intake_spool::IntakeSpool::open(&spool).expect("the case's spool handle");
        let last = spool.last(&support::source()).expect("the last position");
        let last = last.get();
        drop(spool);
        let above = Position::new(last + 1).expect("a position");
        recursored(&case, &clock, |cursor| cursor.position = above);
        let stored = last + 1;
        let found = format!("the stored cursor {stored} stands past the last position {last}");
        named(&case, "spool", "spool", &found);
        case.finish();

        let case = built("serve-registration-blob");
        let file = compartment_file(&case, &clock);
        let connection = rusqlite::Connection::open(&file).expect("the compartment opens");
        let removed = connection.execute("DELETE FROM blob WHERE length(data) = 0", []);
        assert_eq!(removed.expect("the delete"), 1, "the blob of no bytes");
        drop(connection);
        let found = "the blob of no bytes does not read back: absent";
        named(&case, "stores", "blobs", found);
        case.finish();

        let case = built("serve-registration-orphan");
        drop(support::orphan(&case.layout()));
        named(
            &case,
            "spool",
            "spool",
            "unavailable: the source's stored deliveries are damaged",
        );
        support::repaired(&case.layout());
        case.finish();
    }

    #[test]
    fn a_registered_scope_with_no_read_grant_ends_the_start_unhealthy() {
        let case = Case::new("serve-scope-grant");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        replanted(&case, &clock, |scope| scope.authority = Authority::empty());
        refused(&case);
        case.finish();
    }

    #[test]
    fn shadow_reopen_accepts_an_additional_read_grant() {
        let case = Case::new("serve-scope-additional-read");
        let clock = StoreClock::at(START);
        drop(support::wired(&case, &clock));
        let other = ScopeId::mint(Timestamp::from_millis(START), 99).expect("a scope id");
        replanted(&case, &clock, |scope| {
            assert_ne!(scope.id, other);
            scope.authority = scope.authority.clone().with_read(CompartmentId::of(other));
        });
        assert_eq!(start(&case), 0);
        assert_eq!(support::status(&case.layout()), support::healthy());
        case.finish();
    }

    #[test]
    fn shadow_reopen_refuses_a_registered_publish_grant() {
        let case = Case::new("serve-scope-publish");
        let clock = StoreClock::at(START);
        drop(support::wired(&case, &clock));
        replanted(&case, &clock, |scope| {
            let destination =
                tod_core::records::DestinationId::new("other").expect("a destination");
            scope.authority = scope.authority.clone().with_publish(destination);
        });
        refused(&case);
        case.finish();
    }

    #[test]
    fn shadow_reopen_refuses_a_missing_producer_lock() {
        let case = Case::new("serve-spool-lock");
        drop(support::wired(&case, &StoreClock::at(START)));
        let lock = case
            .layout()
            .data()
            .join(tod::serve::layout::SPOOL)
            .join(tod_intake_spool::LOCK_FILE);
        let saved = case.root().join("saved.lock");
        std::fs::rename(&lock, &saved).expect("move the lock while the spool is closed");
        assert_eq!(start(&case), 1);
        let (status, reason) = support::status(&case.layout());
        assert_eq!(
            (status.as_str(), reason.as_str()),
            ("unhealthy", Some("spool"))
        );
        assert!(!lock.exists());
        std::fs::rename(saved, lock).expect("restore the lock");
        assert_eq!(start(&case), 0);
        case.finish();
    }

    #[test]
    fn a_registered_scope_of_another_compartment_ends_the_start_unhealthy() {
        let case = Case::new("serve-scope-compartment");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        let other = ScopeId::mint(Timestamp::from_millis(START), 97).expect("a scope id");
        replanted(&case, &clock, |scope| {
            scope.compartment = CompartmentId::of(other);
        });
        refused(&case);
        case.finish();
    }

    #[test]
    fn a_cursor_of_another_compartment_than_its_scopes_ends_the_start_unhealthy() {
        let case = Case::new("serve-cursor-compartment");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        let other = ScopeId::mint(Timestamp::from_millis(START), 96).expect("a scope id");
        recursored(&case, &clock, |cursor| {
            cursor.compartment = CompartmentId::of(other);
        });
        refused(&case);
        case.finish();
    }

    #[test]
    fn a_cursor_that_names_the_stores_own_scope_ends_the_start_unhealthy() {
        let case = Case::new("serve-cursor-store");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        let own = CompartmentId::of(ScopeId::STORE);
        let mut row = Scope::store(Timestamp::from_millis(START));
        row.authority = Authority::empty().with_read(own);
        let opened = tod::stores::open_on(case.layout().data(), clock.host());
        let opened = opened.expect("the stores open");
        opened
            .records
            .commit(Transaction::new().put(Record::Scope(row), Expect::Absent))
            .expect("the planted row of the store's own scope");
        opened.blobs.put(own, &[]).expect("the blob of no bytes");
        drop(opened);
        recursored(&case, &clock, |cursor| {
            (cursor.scope, cursor.compartment) = (ScopeId::STORE, own);
        });
        refused(&case);
        case.finish();
    }

    #[test]
    fn a_second_registered_source_ends_the_start_unhealthy_until_its_cursor_is_removed() {
        use tod_core::ports::record_store::RecordKind;
        use tod_core::records::{SourceCursor, SourceId};
        let case = Case::new("serve-second-source");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        let records = support::open_records(&case.layout(), &clock);
        let scope = support::registered(&records);
        let other = SourceId::new("other").expect("a source");
        let (compartment, at) = (CompartmentId::of(scope), Timestamp::from_millis(START));
        let cursor = SourceCursor::new(other.clone(), 60_000, scope, compartment, at);
        records
            .commit(Transaction::new().put(Record::SourceCursor(cursor), Expect::Absent))
            .expect("the planted cursor");
        let rows =
            |records: &dyn RecordStore| RecordKind::ALL.map(|kind| support::rows(records, kind));
        let planted = rows(&records);
        let cursors = support::rows(&records, RecordKind::SourceCursor);
        assert_eq!(cursors.len(), 2, "the intake's cursor and the planted one");
        drop(records);
        refused(&case);
        let records = support::open_records(&case.layout(), &clock);
        assert_eq!(
            rows(&records),
            planted,
            "the refused start writes no record"
        );
        drop(records);
        let file = case.layout().data().join("records");
        let connection = rusqlite::Connection::open(file.join(tod_store_sqlite::FILE_NAME));
        let removed = connection.expect("a connection of the case").execute(
            "DELETE FROM record WHERE kind = ?1 AND key = ?2",
            rusqlite::params![
                RecordKind::SourceCursor.code(),
                Key::SourceCursor(other).to_bytes()
            ],
        );
        assert_eq!(removed.expect("the delete"), 1, "the planted cursor's row");
        assert_eq!(start(&case), 0);
        assert_eq!(support::status(&case.layout()), support::healthy());
        case.finish();
    }
}

mod the_guard_of_a_test_child {
    use super::*;
    use std::os::unix::process::ExitStatusExt;
    use std::process::{Command, Stdio};
    use std::time::Duration;
    use support::{Child, OUT};

    fn role(case: &Case, role: &str) -> Command {
        let mut command = support::rerun("guarded", role, case.root(), &[]);
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    #[test]
    fn the_case_name_has_the_scratch_timestamp_and_counter() {
        assert!(support::case_name("child-role-42-120-0", "42"));
        for (time, count) in [
            ("", "0"),
            ("12", ""),
            ("x", "0"),
            ("12", "a"),
            ("+12", "0"),
            ("012", "0"),
            ("12", "18446744073709551616"),
        ] {
            let name = format!("child-role-42-{time}-{count}");
            assert!(!support::case_name(&name, "42"), "{name}");
        }
    }

    #[test]
    fn a_parked_fixture_exits_when_its_parents_input_closes() {
        let case = Case::new("guard-parent-end");
        let mut child = Child::start(role(&case, "park"), "park");
        assert_eq!(child.line(support::ERR, "@park"), "@park");
        child.close_input();
        let ran = child.ended();
        assert_eq!(ran.status.code(), Some(0), "{ran:?}");
        case.finish();
    }

    #[test]
    fn a_buffered_line_is_refused_at_expiry() {
        let case = Case::new("guard-buffered");
        let mut command = role(&case, "park");
        command.stdout(Stdio::null());
        let mut child = Child::start(command, "park");
        child.attach(OUT, &b"@one\n@two\n"[..], support::CAPTURE);
        assert_eq!(child.line(OUT, "@one"), "@one");
        child.expire();
        let stopped = child
            .read_line(OUT, "@two")
            .expect_err("the deadline passed");
        assert!(stopped.why.contains("ran past its deadline"), "{stopped:?}");
        case.finish();
    }

    #[test]
    fn a_queued_line_is_refused_at_expiry() {
        use std::io::Read;
        struct End(std::sync::mpsc::Sender<()>);
        impl Read for End {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                self.0.send(()).expect("the test receives the fence");
                Ok(0)
            }
        }
        let case = Case::new("guard-queued");
        let mut command = role(&case, "park");
        command.stdout(Stdio::null());
        let mut child = Child::start(command, "park");
        let (send, queued) = std::sync::mpsc::channel();
        child.attach(OUT, (&b"@queued\n"[..]).chain(End(send)), support::CAPTURE);
        queued
            .recv_timeout(support::DEADLINE)
            .expect("the line is queued");
        child.expire();
        let stopped = child
            .read_line(OUT, "@queued")
            .expect_err("the deadline passed");
        assert!(stopped.why.contains("ran past its deadline"), "{stopped:?}");
        case.finish();
    }

    #[test]
    fn a_child_that_writes_past_a_pipes_bound_is_killed_and_reaped() {
        let case = Case::new("guard-bound");
        let mut child = Child::start(role(&case, "flood out"), "flood out");
        let stopped = child
            .read_line(OUT, "@")
            .expect_err("a read past the bound");
        assert!(stopped.why.contains("past the bound of pipe 0"));
        assert_eq!(stopped.status.signal(), Some(9), "{}", stopped.status);
        let child = Child::start(role(&case, "flood err"), "flood err");
        let stopped = child.settled().expect_err("a capture past the bound");
        assert!(stopped.why.contains("past the bound of pipe 1"));
        assert_eq!(stopped.status.signal(), Some(9), "{}", stopped.status);
        for (role, pipe) in [("pour out", "pipe 0"), ("pour err", "pipe 1")] {
            let child = Child::start(self::role(&case, role), role);
            let stopped = child.settled().expect_err("a capture past the bound");
            assert!(stopped.why.contains(pipe), "{stopped:?}");
            assert_eq!(
                stopped.status.signal(),
                Some(9),
                "{role}: a child that writes on is killed, and its pipe stays open until then"
            );
        }
        case.finish();
    }

    struct Flood {
        child: u32,
        alive_at_drop: Arc<Mutex<Option<bool>>>,
    }

    impl std::io::Read for Flood {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            out.fill(b'x');
            Ok(out.len())
        }
    }

    impl Drop for Flood {
        fn drop(&mut self) {
            let alive = support::signal(self.child, 0);
            *self
                .alive_at_drop
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(alive);
        }
    }

    #[test]
    fn a_pipe_past_its_bound_stays_open_until_the_child_is_reaped() {
        let case = Case::new("guard-held");
        let mut command = role(&case, "park");
        command.stdout(Stdio::null()).stderr(Stdio::piped());
        let mut child = Child::start(command, "park");
        let alive_at_drop = Arc::new(Mutex::new(None));
        let flood = Flood {
            child: child.id(),
            alive_at_drop: Arc::clone(&alive_at_drop),
        };
        child.attach(OUT, flood, 1);
        let stopped = child.settled().expect_err("a stream past its bound");
        assert!(stopped.why.contains("past the bound of pipe 0"));
        assert_eq!(stopped.status.signal(), Some(9), "{}", stopped.status);
        let alive = *alive_at_drop.lock().unwrap_or_else(PoisonError::into_inner);
        assert_eq!(
            alive,
            Some(false),
            "the guard closes the stream once the child is reaped, so no child meets a closed pipe"
        );
        case.finish();
    }

    #[test]
    fn a_child_at_its_deadline_is_killed_and_reaped_while_another_writer_holds_its_pipe() {
        let case = Case::new("guard-deadline");
        let (reader, writer) = std::io::pipe().expect("a pipe");
        let kept = writer.try_clone().expect("a second writer");
        let mut command = role(&case, "park");
        command.stdout(writer).stderr(Stdio::piped());
        let mut child = Child::within(command, "park", Duration::ZERO);
        child.attach(OUT, reader, support::CAPTURE);
        let stopped = child.settled().expect_err("a child past its deadline");
        assert!(stopped.why.contains("ran past its deadline"), "{stopped:?}");
        assert_eq!(stopped.status.signal(), Some(9), "{}", stopped.status);
        drop(kept);
        case.finish();
    }

    #[test]
    fn a_child_that_outlives_its_pipes_returns_its_exit_code() {
        let shells = ["/bin/sh", "/usr/bin/sh"].map(Path::new);
        let shell = shells.into_iter().find(|shell| shell.is_file());
        let mut command = Command::new(shell.expect("a shell stands at a fixed system path"));
        command
            .args(["-c", "exec >&- 2>&-; read hold; exit 23"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let ran = Child::start(command, "mute").ended();
        assert_eq!(ran.status.code(), Some(23), "{ran:?}");
        assert_eq!((ran.stdout.len(), ran.stderr.len()), (0, 0), "{ran:?}");
    }

    #[test]
    fn a_child_alive_behind_its_pipes_at_its_deadline_is_stopped() {
        let shells = ["/bin/sh", "/usr/bin/sh"].map(Path::new);
        let shell = shells.into_iter().find(|shell| shell.is_file());
        let mut command = Command::new(shell.expect("a shell stands at a fixed system path"));
        command
            .args(["-c", "exec >&- 2>&-; read hold; exit 23"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = Child::start(command, "mute");
        child.drained().expect("both pipes end");
        child.expire();
        let stopped = child
            .settled()
            .expect_err("the deadline passed behind the pipes' end");
        assert!(stopped.why.contains("ran past its deadline"), "{stopped:?}");
    }

    #[test]
    fn a_wait_for_a_state_ends_at_the_child_s_deadline_as_a_failed_case() {
        let case = Case::new("guard-until");
        let mut child = Child::within(role(&case, "park"), "park", Duration::ZERO);
        let waited = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            child.until("a state that never comes", || false);
        }));
        let refused = waited.expect_err("the deadline ends the wait");
        let message = refused
            .downcast_ref::<String>()
            .cloned()
            .unwrap_or_default();
        assert!(
            message.contains("ran past its deadline")
                && message.ends_with(" before a state that never comes"),
            "{message}"
        );
        drop(child);
        let mut child = Child::within(role(&case, "park"), "park", Duration::ZERO);
        let stopped = child
            .reached(|| false)
            .expect_err("the deadline ends the wait");
        assert!(stopped.why.contains("ran past its deadline"), "{stopped:?}");
        drop(child);
        let mut child = Child::within(role(&case, "park"), "park", Duration::ZERO);
        let mut asked = false;
        let late = child.reached(|| {
            asked = true;
            true
        });
        let stopped = late.expect_err("a state past the deadline ends the wait");
        assert!(stopped.why.contains("ran past its deadline"), "{stopped:?}");
        assert!(!asked, "the wait asks for no state past the deadline");
        drop(child);
        case.finish();
    }

    #[test]
    fn a_wait_for_a_state_ends_at_the_child_s_end_as_a_failed_case() {
        let mut command = shell("echo gone >&2; exit 7");
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = Child::start(command, "gone");
        let stopped = child
            .reached(|| false)
            .expect_err("the child's end ends the wait");
        assert_eq!(
            stopped.why, "the child of the role gone ended",
            "{stopped:?}"
        );
        assert_eq!(stopped.status.code(), Some(7), "{stopped:?}");
        assert!(
            !child.signal(0),
            "the guard sends no signal behind the child's end"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_signal_for_a_child_that_ended_and_stands_unreaped_is_not_sent() {
        let mut command = shell("exit 7");
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = Child::start(command, "gone");
        child.drained().expect("both pipes end");
        child.wait_for_zombie().expect("an unreaped child");
        assert!(
            !child.signal(0),
            "the guard sends no signal behind the child's end"
        );
        let ran = child.ended();
        assert_eq!(ran.status.code(), Some(7), "{ran:?}");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_wait_for_a_state_takes_a_state_that_stands_behind_the_child_s_end() {
        let case = Case::new("guard-behind");
        let made = case.root().join("made");
        let mut command = shell("touch \"$0\"");
        command
            .arg(&made)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = Child::start(command, "made");
        child.wait_for_zombie().expect("an unreaped child");
        let mut first = true;
        let waited = child.reached(|| {
            if std::mem::take(&mut first) {
                return false;
            }
            made.exists()
        });
        waited.expect("a state that stands behind the child's end");
        drop(child);
        case.finish();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn waiting_for_a_zombie_obeys_the_child_deadline() {
        let mut command = shell("read line");
        command.stdin(Stdio::piped());
        let mut child = Child::start(command, "reading");
        child.expire_in(Duration::from_millis(25));
        let stopped = child
            .wait_for_zombie()
            .expect_err("the live child times out");
        assert!(stopped.why.contains("ran past its deadline"), "{stopped:?}");
        assert_eq!(stopped.status.signal(), Some(9));
    }

    fn shell(script: &str) -> Command {
        let shells = ["/bin/sh", "/usr/bin/sh"].map(Path::new);
        let shell = shells.into_iter().find(|shell| shell.is_file());
        let mut command = Command::new(shell.expect("a shell stands at a fixed system path"));
        command.args(["-c", script]);
        command
    }

    fn refusal(panicked: Box<dyn std::any::Any + Send>) -> String {
        let formatted = panicked.downcast_ref::<String>().cloned();
        let fixed = panicked
            .downcast_ref::<&str>()
            .map(|text| (*text).to_owned());
        formatted.or(fixed).unwrap_or_default()
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_fill_of_a_regular_file_is_refused_ahead_of_its_first_write() {
        let case = Case::new("guard-fill");
        let path = case.root().join("kept");
        std::fs::write(&path, "kept\n").expect("a regular file");
        let file = std::fs::OpenOptions::new().append(true).open(&path);
        let file = file.expect("the file opens for appending");
        let filled = std::panic::catch_unwind(|| support::fill(&file));
        let refused = refusal(filled.expect_err("the fill refuses a regular file"));
        assert!(refused.ends_with(" names a pipe"), "{refused}");
        assert_eq!(std::fs::read(&path).expect("the file reads"), b"kept\n");
        drop(file);
        let null = std::fs::OpenOptions::new().write(true).open("/dev/null");
        let null = null.expect("the null device opens");
        let filled = std::panic::catch_unwind(|| support::fill(&null));
        let refused = refusal(filled.expect_err("the fill refuses a character device"));
        assert!(refused.ends_with(" names a pipe"), "{refused}");
        case.finish();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_fill_of_a_full_pipe_or_past_its_budget_is_refused() {
        use std::io::Read;
        use std::os::fd::AsFd;
        let (mut reader, writer) = std::io::pipe().expect("a pipe");
        let filled = support::fill(&writer);
        let again = std::panic::catch_unwind(|| support::fill(&writer));
        let refused = refusal(again.expect_err("a full pipe takes no byte"));
        assert!(refused.ends_with(" takes a byte"), "{refused}");
        let mut bytes = vec![0; filled];
        reader
            .read_exact(&mut bytes)
            .expect("the filled bytes read");
        let budget = std::panic::catch_unwind(|| support::fill_within(writer.as_fd(), 8));
        let refused = refusal(budget.expect_err("the budget ends the fill"));
        assert!(refused.ends_with(" fills within 8 bytes"), "{refused}");
        drop(writer);
        let mut rest = Vec::new();
        reader
            .read_to_end(&mut rest)
            .expect("the pipe reads to its end");
        assert_eq!(rest, b"\n".repeat(8), "the budget's bytes alone");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_child_started_inside_a_watch_holds_no_descriptor_of_its_queue() {
        let case = Case::new("guard-watch-queue");
        let mut command = shell("for fd in /proc/$$/fd/*; do readlink \"$fd\"; done");
        command.stdin(Stdio::null());
        let end = case.root().join("watch-end");
        let (ran, _) = support::watch::during(&end, &[], support::watch::OPEN, || {
            support::ran(command, "listing")
        });
        let out = String::from_utf8_lossy(&ran.stdout);
        assert!(!out.is_empty() && !out.contains("inotify"), "{ran:?}");
        case.finish();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_watch_record_of_a_queue_overflow_fails_the_watch() {
        let record: Vec<u8> = [u32::MAX, 0x4000, 0, 0]
            .iter()
            .flat_map(|word| word.to_ne_bytes())
            .collect();
        let decoded = std::panic::catch_unwind(|| {
            support::watch::decode(&record, &[], &[], &mut Vec::new());
        });
        let refused = decoded.expect_err("an overflow record fails the watch");
        assert_eq!(
            refusal(refused),
            "the inotify queue overflowed and lost events"
        );
    }

    #[test]
    fn an_unread_stdin_stops_the_write_at_the_childs_deadline() {
        let (reader, release) = std::io::pipe().expect("a separate control pipe");
        let mut command = Command::new("/bin/sh");
        command
            .args(["-c", "read hold <&2"])
            .stderr(reader)
            .stdin(Stdio::piped());
        let mut child = Child::within(command, "ignore stdin", Duration::ZERO);
        let pid = child.id();
        let (send, recv) = std::sync::mpsc::channel();
        let writer = std::thread::spawn(move || {
            let _ = send.send(child.write_input(&vec![b'x'; 4 * 1024 * 1024]));
        });
        let stopped = recv.recv_timeout(support::DEADLINE);
        drop(release);
        writer
            .join()
            .expect("the writer ends when the control pipe closes");
        let stopped = stopped
            .expect("the guard responded")
            .expect_err("the write must time out");
        assert!(stopped.why.contains("ran past its deadline"));
        assert_eq!(stopped.status.signal(), Some(9));
        assert!(!support::signal(pid, 0), "the guard reaps the child");
    }

    #[test]
    fn a_write_that_is_pending_when_a_live_deadline_expires_stops_at_the_deadline() {
        let (reader, release) = std::io::pipe().expect("a separate control pipe");
        let mut command = Command::new("/bin/sh");
        command
            .args(["-c", "read first; echo \"@read $first\"; read hold <&2"])
            .stderr(reader)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        let mut child = Child::start(command, "stop reading");
        let pid = child.id();
        child.feed(b"taken\n");
        assert_eq!(child.line(OUT, "@read "), "@read taken");
        let (send, recv) = std::sync::mpsc::channel();
        let writer = std::thread::spawn(move || {
            child.expire_in(Duration::from_millis(500));
            let _ = send.send(child.write_input(&vec![b'x'; 4 * 1024 * 1024]));
        });
        let stopped = recv.recv_timeout(support::DEADLINE);
        drop(release);
        writer
            .join()
            .expect("the writer ends when the control pipe closes");
        let stopped = stopped
            .expect("the guard responded")
            .expect_err("the write must time out");
        assert!(stopped.why.contains("ran past its deadline"), "{stopped:?}");
        assert_eq!(stopped.status.signal(), Some(9));
        assert!(!support::signal(pid, 0), "the guard reaps the child");
    }
}

fn line_with<'a>(option: &str, value: &'a str) -> Vec<&'a str> {
    let mut words = LINE.to_vec();
    let at = words.iter().position(|word| *word == option);
    words[at.expect("the option's word") + 1] = value;
    words
}

fn admitted_form() -> Vec<Vec<u8>> {
    let body = r#"{"v":1,"feed":"mail","id":"a"}"#;
    let principal = "x-tod-principal: arn:case:iam::role/front";
    vec![
        format!("POST /v1/intake HTTP/1.1\r\nHost: localhost\r\n{principal}\r\nContent-Length: {}\r\n\r\n{body}", body.len())
            .into_bytes(),
        format!("GET /v1/health HTTP/1.1\r\nHost: localhost\r\n{principal}\r\n\r\n").into_bytes(),
    ]
}

/// `limited` runs the role `stacks` in a child under an address-space limit of `stacks` stacks of 1 GiB each.
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
fn limited(case: &Case, stacks: usize, references: &tod::serve::References) -> support::Ran {
    let stand_in = support::StandIn::serving(&support::keys());
    let command = stack_command(case, stacks, &stand_in, references);
    support::ran_with(command, "stacks", "")
}

#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
fn stack_command(
    case: &Case,
    stacks: usize,
    stand_in: &support::StandIn,
    references: &tod::serve::References,
) -> std::process::Command {
    use std::process::{Command, Stdio};
    const STACK: usize = 1 << 30;
    let mut child = support::rerun("child", "stacks", case.root(), &LINE);
    support::give(&mut child, stand_in, references);
    let limit = format!("ulimit -v {} && exec \"$0\" \"$@\"", stacks * STACK / 1024);
    let mut limited = Command::new("/bin/sh");
    limited
        .args(["-c", &limit])
        .arg(child.get_program())
        .args(child.get_args())
        .envs(
            child
                .get_envs()
                .filter_map(|(name, value)| Some((name, value?))),
        )
        .env("RUST_MIN_STACK", STACK.to_string())
        .current_dir(case.root())
        .stdin(Stdio::null());
    limited
}

#[cfg(target_os = "linux")]
fn marks(out: &str) -> Vec<String> {
    let marks = out.lines().filter_map(|line| line.split_once('@'));
    marks.map(|(_, mark)| mark.to_owned()).collect()
}

mod sv_27_the_listeners_rows {
    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    #[test]
    fn a_held_root_is_reported_without_a_spare_thread() {
        let case = Case::new("serve-held-no-writer");
        let layout = case.layout();
        layout.make().unwrap();
        let lock = tod::stores::lock(layout.tod()).unwrap();
        let ran = limited(&case, 2, &support::references());
        assert_eq!(ran.status.code(), Some(1), "{ran:?}");
        assert!(
            String::from_utf8_lossy(&ran.stdout).contains("@fit 0"),
            "{ran:?}"
        );
        assert_eq!(stderr(&ran), "tod serve: another process holds the root\n");
        drop(lock);
        case.finish();
    }

    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    #[test]
    fn a_failed_listener_spawn_returns_with_a_full_stderr_pipe() {
        let case = Case::new("serve-full-spawn");
        let stand_in = support::StandIn::serving(&support::keys());
        let mut child = stack_command(&case, 10, &stand_in, &support::references());
        let (reader, writer) = std::io::pipe().unwrap();
        support::fill(&writer);
        child.stderr(writer).stdout(std::process::Stdio::piped());
        let ran = support::Child::start(child, "stacks").ended();
        assert_eq!(ran.status.code(), Some(1), "{ran:?}");
        assert_eq!(
            support::status(&case.layout()),
            support::unhealthy("listener")
        );
        drop(reader);
        case.finish();
    }

    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    #[test]
    fn a_held_root_is_reported_on_a_socket_without_a_spare_thread() {
        held_on_a_socket("serve-held-socket", 2, "fit 0");
    }

    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    #[test]
    fn a_held_root_is_reported_on_a_socket_with_a_spare_thread() {
        held_on_a_socket("serve-held-socket-thread", 10, "fit 8");
    }

    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    fn held_on_a_socket(name: &str, stacks: usize, fit: &str) {
        let case = Case::new(name);
        let layout = case.layout();
        layout.make().unwrap();
        let lock = tod::stores::lock(layout.tod()).unwrap();
        let stand_in = support::StandIn::serving(&support::keys());
        let mut command = stack_command(&case, stacks, &stand_in, &support::references());
        let (end, peer) = std::os::unix::net::UnixStream::pair().unwrap();
        command
            .stderr(std::os::fd::OwnedFd::from(end))
            .stdout(std::process::Stdio::piped());
        let mut child = support::Child::start(command, "stacks");
        child.attach(support::ERR, peer, support::CAPTURE);
        let ran = child.ended();
        assert_eq!(ran.status.code(), Some(1), "{ran:?}");
        let out = String::from_utf8_lossy(&ran.stdout);
        let first = marks(&out).into_iter().next();
        assert_eq!(first.as_deref(), Some(fit), "{ran:?}");
        assert_eq!(stderr(&ran), "tod serve: another process holds the root\n");
        drop(lock);
        case.finish();
    }

    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    #[test]
    fn a_held_root_ends_at_status_1_on_a_socket_whose_peer_closed() {
        let case = Case::new("serve-held-socket-closed");
        let layout = case.layout();
        layout.make().unwrap();
        let lock = tod::stores::lock(layout.tod()).unwrap();
        let stand_in = support::StandIn::serving(&support::keys());
        let mut command = stack_command(&case, 2, &stand_in, &support::references());
        let (end, peer) = std::os::unix::net::UnixStream::pair().unwrap();
        drop(peer);
        command
            .stderr(std::os::fd::OwnedFd::from(end))
            .stdout(std::process::Stdio::piped());
        let ran = support::Child::start(command, "stacks").ended();
        assert_eq!(ran.status.code(), Some(1), "{ran:?}");
        let out = String::from_utf8_lossy(&ran.stdout);
        let first = marks(&out).into_iter().next();
        assert_eq!(first.as_deref(), Some("fit 0"), "{ran:?}");
        drop(lock);
        case.finish();
    }

    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    #[test]
    fn a_held_root_is_reported_in_a_regular_file_without_a_spare_thread() {
        held_in_a_file("serve-held-file", 2, "fit 0");
    }

    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    #[test]
    fn a_held_root_is_reported_in_a_regular_file_with_a_spare_thread() {
        held_in_a_file("serve-held-file-thread", 10, "fit 8");
    }

    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    fn held_in_a_file(name: &str, stacks: usize, fit: &str) {
        let case = Case::new(name);
        let layout = case.layout();
        layout.make().unwrap();
        let lock = tod::stores::lock(layout.tod()).unwrap();
        let stand_in = support::StandIn::serving(&support::keys());
        let mut command = stack_command(&case, stacks, &stand_in, &support::references());
        let path = case.root().join("stderr");
        let mut file = std::fs::File::create_new(&path).unwrap();
        let ahead = "an earlier line\n";
        std::io::Write::write_all(&mut file, ahead.as_bytes()).unwrap();
        let kept = file.try_clone().unwrap();
        let read = std::fs::File::open(&path).unwrap();
        command.stderr(file).stdout(std::process::Stdio::piped());
        let ran = support::Child::start(command, "stacks").ended();
        assert_eq!(ran.status.code(), Some(1), "{ran:?}");
        let out = String::from_utf8_lossy(&ran.stdout);
        let first = marks(&out).into_iter().next();
        assert_eq!(first.as_deref(), Some(fit), "{ran:?}");
        let line = "tod serve: another process holds the root\n";
        let mut written = String::new();
        let bound = u64::try_from(ahead.len() + line.len() + 1).unwrap();
        std::io::Read::read_to_string(&mut std::io::Read::take(read, bound), &mut written).unwrap();
        let (earlier, behind) = written
            .split_at_checked(ahead.len())
            .unwrap_or((&written, ""));
        assert_eq!(earlier, ahead);
        assert_eq!(behind, line);
        let at = std::io::Seek::stream_position(&mut &kept).unwrap();
        assert_eq!(at, bound - 1);
        drop(lock);
        case.finish();
    }

    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    #[test]
    fn a_failed_listener_spawn_returns_with_a_full_stderr_socket() {
        use std::io::Write;
        let case = Case::new("serve-full-socket");
        let stand_in = support::StandIn::serving(&support::keys());
        let mut child = stack_command(&case, 10, &stand_in, &support::references());
        let (mut end, peer) = std::os::unix::net::UnixStream::pair().unwrap();
        end.set_nonblocking(true).unwrap();
        let mut filled = 0;
        let full = loop {
            match end.write(&[b'\n'; 4096]) {
                Ok(count) => filled += count,
                Err(error) => break error.kind(),
            }
        };
        assert_eq!(full, std::io::ErrorKind::WouldBlock, "{filled} bytes");
        end.set_nonblocking(false).unwrap();
        let kept = end.try_clone().unwrap();
        let flags = || {
            let at = std::os::fd::AsRawFd::as_raw_fd(&kept);
            let info = std::fs::read_to_string(format!("/proc/self/fdinfo/{at}")).unwrap();
            let flags = info.lines().find_map(|line| line.strip_prefix("flags:"));
            flags.expect("a flags line").trim().to_owned()
        };
        let before = flags();
        child
            .stderr(std::os::fd::OwnedFd::from(end))
            .stdout(std::process::Stdio::piped());
        let ran = support::Child::start(child, "stacks").ended();
        assert_eq!(ran.status.code(), Some(1), "{ran:?}");
        assert_eq!(
            support::status(&case.layout()),
            support::unhealthy("listener")
        );
        assert_eq!(flags(), before);
        drop(peer);
        case.finish();
    }

    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    #[test]
    fn a_held_root_returns_status_1_with_no_thread_and_stderr_at_the_file_limit() {
        let case = Case::new("serve-held-file-limit");
        let layout = case.layout();
        layout.make().unwrap();
        let lock = tod::stores::lock(layout.tod()).unwrap();
        let stand_in = support::StandIn::serving(&support::keys());
        let stacks = stack_command(&case, 2, &stand_in, &support::references());
        let path = case.root().join("stderr");
        let file = std::fs::OpenOptions::new()
            .create_new(true)
            .append(true)
            .open(&path)
            .unwrap();
        file.set_len(1024).unwrap();
        let mut command = std::process::Command::new("/bin/sh");
        command
            .args(["-c", "ulimit -c 0 && ulimit -f 1 && exec \"$0\" \"$@\""])
            .arg(stacks.get_program())
            .args(stacks.get_args())
            .current_dir(case.root())
            .envs(
                stacks
                    .get_envs()
                    .filter_map(|(key, value)| Some((key, value?))),
            )
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(file);
        let ran = support::Child::start(command, "stacks").ended();
        assert_eq!(
            marks(&String::from_utf8_lossy(&ran.stdout))
                .first()
                .map(String::as_str),
            Some("fit 0"),
            "{ran:?}"
        );
        assert_eq!(ran.status.code(), Some(1), "{ran:?}");
        assert_eq!(std::fs::metadata(path).unwrap().len(), 1024);
        drop(lock);
        case.finish();
    }
    use std::os::unix::fs::MetadataExt;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use tod::serve::References;
    use tod_reference_reader::{Ended, Wait as ReadWait};

    use super::*;
    use support::StandIn;

    fn through(
        case: &Case,
        words: &[&str],
        stand_in: &StandIn,
        references: References,
        read_wait: ReadWait,
    ) -> (u8, Vec<&'static str>) {
        let deadline = tod::serve::READ_DEADLINE;
        through_by(case, words, stand_in, references, (deadline, read_wait))
    }

    fn through_by(
        case: &Case,
        words: &[&str],
        stand_in: &StandIn,
        references: References,
        (read_deadline, read_wait): (Duration, ReadWait),
    ) -> (u8, Vec<&'static str>) {
        let (stops, written) = support::written();
        let clock = StoreClock::at(START);
        let mut host = support::host(&clock, support::done_at_first_wait(), stops);
        host.read_wait = read_wait;
        host.read_deadline = read_deadline;
        let program = stand_in.program();
        let status = tod::serve::entry(
            support::words(words),
            case.root(),
            host,
            references,
            program,
            Default::default(),
        );
        (status, support::words_of(&written))
    }

    fn written_by(case: &Case, words: &[&str], stand_in: &StandIn) -> (u8, Vec<&'static str>) {
        through(
            case,
            words,
            stand_in,
            support::references(),
            support::guarded_read(),
        )
    }

    type Deadlines = Arc<Mutex<Vec<Duration>>>;

    #[test]
    fn an_expired_read_guard_fails_the_case() {
        let case = Case::new("serve-read-guard");
        let stand_in = StandIn::serving(&support::keys());
        let expired: ReadWait = Box::new(|ended, _| support::read_within(ended, Duration::ZERO));
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            through(&case, &LINE, &stand_in, support::references(), expired)
        }));
        case.finish();
        let panic = result.expect_err("guard expiry must not produce a service outcome");
        assert_eq!(
            panic.downcast_ref::<&str>(),
            Some(&"the reference read exceeded the hang guard")
        );
    }

    fn counted() -> (ReadWait, Deadlines) {
        let seen = Deadlines::default();
        let given = Arc::clone(&seen);
        let wait: ReadWait = Box::new(move |ended: &Ended, deadline| {
            given
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(deadline);
            support::read_within(ended, support::DEADLINE)
        });
        (wait, seen)
    }

    fn calls(seen: &Deadlines) -> Vec<Duration> {
        seen.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    type Kept = Arc<Mutex<Option<std::fs::File>>>;

    /// On call `late`, the wait returns `false` after the stand-in opens `hold`'s pipe. `Kept` holds that
    /// pipe's write end from then on.
    fn hung_at(late: usize, hold: support::Hold) -> (ReadWait, Arc<AtomicUsize>, Kept) {
        let calls = Arc::new(AtomicUsize::new(0));
        let kept = Kept::default();
        let (count, slot) = (Arc::clone(&calls), Arc::clone(&kept));
        let wait: ReadWait = Box::new(move |ended: &Ended, _| {
            if count.fetch_add(1, Ordering::SeqCst) + 1 != late {
                return support::read_within(ended, support::DEADLINE);
            }
            *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(hold.reached());
            false
        });
        (wait, calls, kept)
    }

    fn settled(case: &Case, outcome: (u8, Vec<&'static str>), reason: &str) {
        let refused = (1, vec!["starting", "unhealthy"]);
        assert_eq!(outcome, refused, "no version reads healthy");
        assert_eq!(support::status(&case.layout()), support::unhealthy(reason));
        assert!(
            case.layout().data().is_dir(),
            "the reads stand behind the open of data"
        );
    }

    fn answered(key: &str, chain: &str, anchor: &str) -> StandIn {
        let mut stand_in = StandIn::new();
        stand_in.answer(support::KEY, &support::answer("SecureString", key));
        stand_in.answer(support::CHAIN, &support::answer("String", chain));
        stand_in.answer(support::ANCHOR, &support::answer("String", anchor));
        stand_in
    }

    #[test]
    fn a_key_or_chain_that_the_tls_library_refuses_ends_unhealthy_with_listener_at_status_1() {
        let (keys, other) = (support::keys(), support::keys());
        let junk =
            "-----BEGIN CERTIFICATE-----\nbm90IGEgY2VydGlmaWNhdGU=\n-----END CERTIFICATE-----\n";
        let refused = [
            (other.key_pem.clone(), keys.chain_pem.clone()),
            ("not a key".to_owned(), keys.chain_pem.clone()),
            (keys.key_pem.clone(), String::new()),
            (keys.key_pem.clone(), "not a chain".to_owned()),
            (keys.key_pem.clone(), format!("{junk}{}", keys.chain_pem)),
            (keys.key_pem.clone(), format!("{}{junk}", keys.chain_pem)),
        ];
        for (key_pem, chain_pem) in refused {
            let case = Case::new("serve-row-key");
            let stand_in = answered(&key_pem, &chain_pem, &keys.front_pem);
            settled(&case, written_by(&case, &LINE, &stand_in), "listener");
            let order = [support::KEY, support::CHAIN, support::ANCHOR];
            assert_eq!(
                stand_in.order(),
                order,
                "the library's refusal stands behind the three reads"
            );
            case.finish();
        }
        let case = Case::new("serve-row-key-control");
        let stand_in = answered(&keys.key_pem, &keys.chain_pem, &keys.front_pem);
        assert_eq!(
            written_by(&case, &LINE, &stand_in),
            (0, vec!["starting", "healthy"]),
            "the control: the matching key and chain settle healthy"
        );
        case.finish();
    }

    #[test]
    fn a_key_or_chain_reference_that_is_absent_unresolved_or_late_ends_unhealthy_with_listener() {
        let keys = support::keys();
        for absent in ["key", "chain"] {
            let case = Case::new("serve-row-absent");
            let stand_in = StandIn::serving(&keys);
            let mut references = support::references();
            match absent {
                "key" => references.key = None,
                _ => references.chain = None,
            }
            let wait = support::guarded_read();
            settled(
                &case,
                through(&case, &LINE, &stand_in, references, wait),
                "listener",
            );
            let started = stand_in.order();
            assert_eq!(
                started,
                Vec::<String>::new(),
                "an absent {absent} starts no child"
            );
            case.finish();
        }
        for (unresolved, late) in [(support::KEY, 1), (support::CHAIN, 2)] {
            let case = Case::new("serve-row-unresolved");
            let mut stand_in = StandIn::new();
            for reference in [support::KEY, support::CHAIN, support::ANCHOR] {
                if reference != unresolved {
                    let value = match reference {
                        support::KEY => &keys.key_pem,
                        support::CHAIN => &keys.chain_pem,
                        _ => &keys.front_pem,
                    };
                    stand_in.answer(reference, &support::answer("SecureString", value));
                }
            }
            settled(&case, written_by(&case, &LINE, &stand_in), "listener");
            let attempted = if unresolved == support::KEY {
                vec![support::KEY]
            } else {
                vec![support::KEY, support::CHAIN]
            };
            assert_eq!(
                stand_in.order(),
                attempted,
                "no read behind the one that failed"
            );
            case.finish();

            let case = Case::new("serve-row-late");
            let mut stand_in = StandIn::new();
            if unresolved == support::CHAIN {
                let sealed = support::answer("SecureString", &keys.key_pem);
                stand_in.answer(support::KEY, &sealed);
            }
            let hold = stand_in.hold(unresolved);
            let references = support::references();
            let (wait, calls, kept) = hung_at(late, hold.clone());
            let outcome = through(&case, &LINE, &stand_in, references, wait);
            settled(&case, outcome, "listener");
            assert_eq!(
                calls.load(Ordering::SeqCst),
                late,
                "the late read is the last"
            );
            assert_eq!(stand_in.order(), attempted, "the late read's stand-in ran");
            assert!(
                !support::signal(hold.pid(), 0),
                "the late read's stand-in is killed and reaped while its pipe's write end stays open"
            );
            drop(kept);
            case.finish();
        }
    }

    #[test]
    fn a_reference_that_is_set_and_names_no_value_settles_in_its_row_with_no_child_started_for_it()
    {
        let keys = support::keys();
        let rows = [
            ("key", "listener", Vec::new()),
            ("chain", "listener", vec![support::KEY]),
            ("anchor", "gate", vec![support::KEY, support::CHAIN]),
        ];
        for (set, reason, started) in rows {
            for name in ["", "--version"] {
                let case = Case::new("serve-row-unnamed");
                let stand_in = StandIn::serving(&keys);
                let mut references = support::references();
                let name = Some(name.to_owned());
                match set {
                    "key" => references.key = name,
                    "chain" => references.chain = name,
                    _ => references.anchor = name,
                }
                let wait = support::guarded_read();
                let outcome = through(&case, &LINE, &stand_in, references, wait);
                settled(&case, outcome, reason);
                assert_eq!(
                    stand_in.order(),
                    started,
                    "{set}: a reference outside the grammar starts no child"
                );
                case.finish();
            }
        }
    }

    #[test]
    fn a_var_tod_that_others_can_write_behind_the_open_of_data_starts_no_child() {
        let case = Case::new("serve-row-home-parent");
        let stand_in = StandIn::serving(&support::keys());
        let (inner, written) = support::written();
        let tod = case.layout().tod().to_path_buf();
        let stops = support::stops(move |stop| {
            if matches!(stop, Stop::Registered) {
                let open = std::os::unix::fs::PermissionsExt::from_mode(0o777);
                std::fs::set_permissions(&tod, open).expect("a mode");
            }
            inner(stop);
        });
        let clock = StoreClock::at(START);
        let host = support::host(&clock, support::done_at_first_wait(), stops);
        let status = tod::serve::entry(
            support::words(&LINE),
            case.root(),
            host,
            support::references(),
            stand_in.program(),
            Default::default(),
        );
        assert_eq!(
            (status, support::words_of(&written)),
            (1, vec!["starting"]),
            "no version reads healthy"
        );
        assert_eq!(
            stand_in.order(),
            Vec::<String>::new(),
            "no child runs in a home below a directory that others can write"
        );
        case.finish();
    }

    #[test]
    fn a_key_held_in_clear_ends_unhealthy_with_listener() {
        let keys = support::keys();
        let case = Case::new("serve-row-clear");
        let mut stand_in = StandIn::new();
        stand_in.answer(support::KEY, &support::answer("String", &keys.key_pem));
        stand_in.answer(support::CHAIN, &support::answer("String", &keys.chain_pem));
        stand_in.answer(support::ANCHOR, &support::answer("String", &keys.front_pem));
        settled(&case, written_by(&case, &LINE, &stand_in), "listener");
        assert_eq!(stand_in.order(), [support::KEY], "the key's read alone");
        case.finish();
    }

    #[test]
    fn a_trust_anchor_that_is_unresolved_late_empty_or_refused_ends_unhealthy_with_gate() {
        let keys = support::keys();
        let junk =
            "-----BEGIN CERTIFICATE-----\nbm90IGEgY2VydGlmaWNhdGU=\n-----END CERTIFICATE-----\n";
        let end = "-----END CERTIFICATE-----\n";
        let (_, authority) = keys
            .chain_pem
            .split_once(end)
            .expect("a leaf and its issuer");
        for anchor in [
            None,
            Some(""),
            Some("no certificate"),
            Some(junk),
            Some(authority),
        ] {
            let case = Case::new("serve-row-anchor");
            let mut stand_in = StandIn::new();
            stand_in.answer(
                support::KEY,
                &support::answer("SecureString", &keys.key_pem),
            );
            stand_in.answer(support::CHAIN, &support::answer("String", &keys.chain_pem));
            if let Some(anchor) = anchor {
                stand_in.answer(support::ANCHOR, &support::answer("String", anchor));
            }
            settled(&case, written_by(&case, &LINE, &stand_in), "gate");
            let order = [support::KEY, support::CHAIN, support::ANCHOR];
            assert_eq!(stand_in.order(), order, "the anchor's read is the third");
            case.finish();
        }
        let case = Case::new("serve-row-anchor-late");
        let mut stand_in = StandIn::new();
        stand_in.answer(
            support::KEY,
            &support::answer("SecureString", &keys.key_pem),
        );
        stand_in.answer(support::CHAIN, &support::answer("String", &keys.chain_pem));
        let hold = stand_in.hold(support::ANCHOR);
        let (wait, calls, kept) = hung_at(3, hold.clone());
        let outcome = through(&case, &LINE, &stand_in, support::references(), wait);
        settled(&case, outcome, "gate");
        assert_eq!(
            calls.load(Ordering::SeqCst),
            3,
            "the anchor's read is the third"
        );
        let order = [support::KEY, support::CHAIN, support::ANCHOR];
        assert_eq!(stand_in.order(), order, "the anchor's stand-in ran");
        assert!(
            !support::signal(hold.pid(), 0),
            "the anchor's stand-in is killed and reaped while its pipe's write end stays open"
        );
        drop(kept);
        case.finish();
    }

    #[test]
    fn a_start_whose_data_does_not_open_makes_no_read_and_a_failed_read_leaves_data_built() {
        let keys = support::keys();
        let case = Case::new("serve-row-no-read");
        assert_eq!(start(&case), 0);
        let sink = case.layout().data().join(tod::serve::layout::SINK);
        std::fs::remove_file(&sink).expect("the sink is removed");
        std::fs::create_dir(&sink).expect("a directory at the sink's name");
        let stand_in = StandIn::serving(&keys);
        let (wait, seen) = counted();
        let outcome = through(&case, &LINE, &stand_in, support::references(), wait);
        assert_eq!(outcome, (1, vec!["starting", "unhealthy"]));
        assert_eq!(support::status(&case.layout()), support::unhealthy("sink"));
        assert_eq!(calls(&seen), Vec::<Duration>::new(), "no read");
        assert_eq!(stand_in.order(), Vec::<String>::new(), "no child started");
        case.finish();

        let case = Case::new("serve-row-read-after-data");
        let stand_in = StandIn::new();
        let (wait, seen) = counted();
        let outcome = through(&case, &LINE, &stand_in, support::references(), wait);
        settled(&case, outcome, "listener");
        assert_eq!(calls(&seen).len(), 1, "the key's read alone");
        assert_eq!(stand_in.order(), [support::KEY], "the key's child alone");
        case.finish();
    }

    #[test]
    fn each_read_takes_the_hosts_deadline_and_runs_its_child_in_the_clients_home() {
        let keys = support::keys();
        let case = Case::new("serve-row-read-wiring");
        let stand_in = StandIn::serving(&keys);
        let (wait, seen) = counted();
        let deadline = Duration::from_millis(4_321);
        let references = support::references();
        let outcome = through_by(&case, &LINE, &stand_in, references, (deadline, wait));
        assert_eq!(outcome, (0, vec!["starting", "healthy"]));
        assert_eq!(calls(&seen), [deadline; 3], "each of the three reads");
        let order = [support::KEY, support::CHAIN, support::ANCHOR];
        assert_eq!(
            stand_in.order(),
            order,
            "the key, the chain and the anchor in that order"
        );
        let home = case.layout().client().to_path_buf();
        let mode = std::fs::metadata(&home).expect("the client's home").mode();
        assert_eq!(mode & 0o777, 0o700, "the client's home is private");
        let home = home.to_str().expect("a UTF-8 home").to_owned();
        for reference in [support::KEY, support::CHAIN, support::ANCHOR] {
            let report = stand_in.report(reference);
            let null = "/dev/null".to_owned();
            let ([held, directory, input, error], rest) = report.split_at(4) else {
                panic!("the report of {reference}: {report:?}");
            };
            assert_eq!([held, directory], [&home, &home], "{reference}");
            assert_eq!([input, error], [&null, &null], "{reference}");
            let tail = ["--region", "test-1", "--name", reference].map(str::to_owned);
            assert!(rest.ends_with(&tail), "{reference}: {rest:?}");
            assert!(rest.contains(&"--with-decryption".to_owned()), "{rest:?}");
        }
        case.finish();
    }

    #[test]
    fn a_client_home_that_the_layout_refuses_ends_unhealthy_with_listener_and_starts_no_child() {
        let keys = support::keys();
        for planted in ["file", "link", "group", "others"] {
            let case = Case::new("serve-row-home");
            assert_eq!(start(&case), 0, "{planted}: a first start");
            assert_eq!(support::status(&case.layout()), support::healthy());
            let home = case.layout().client().to_path_buf();
            std::fs::remove_dir(&home).expect("the first start's home is removed");
            let private = |dir: &Path, mode: u32| {
                std::fs::create_dir(dir).expect("a home");
                let mode = std::os::unix::fs::PermissionsExt::from_mode(mode);
                std::fs::set_permissions(dir, mode).expect("a mode");
            };
            match planted {
                "file" => std::fs::write(&home, "a file").expect("a file at the home"),
                "link" => std::os::unix::fs::symlink(case.layout().data(), &home)
                    .expect("a link at the home"),
                "group" => private(&home, 0o770),
                _ => private(&home, 0o707),
            }
            let stand_in = StandIn::serving(&keys);
            let (wait, seen) = counted();
            let outcome = through(&case, &LINE, &stand_in, support::references(), wait);
            settled(&case, outcome, "listener");
            assert_eq!(calls(&seen), Vec::<Duration>::new(), "{planted}: no read");
            assert_eq!(
                stand_in.order(),
                Vec::<String>::new(),
                "{planted}: no child"
            );
            case.finish();
        }
        let case = Case::new("serve-row-home-masked");
        assert_eq!(start(&case), 0, "a first start");
        let home = case.layout().client().to_path_buf();
        let masked = std::os::unix::fs::PermissionsExt::from_mode(0o300);
        std::fs::set_permissions(&home, masked).expect("a mode");
        let stand_in = StandIn::serving(&keys);
        assert_eq!(
            written_by(&case, &LINE, &stand_in),
            (0, vec!["starting", "healthy"]),
            "the control: a home that lacks an owner bit is given it"
        );
        let mode = std::fs::metadata(&home).expect("the client's home").mode();
        assert_eq!(mode & 0o777, 0o700);
        case.finish();
    }

    #[test]
    fn a_bind_that_fails_ends_unhealthy_with_listener_at_status_1() {
        let case = Case::new("serve-row-bind");
        let taken = std::net::TcpListener::bind("127.0.0.1:0").expect("a port on loopback");
        let port = taken.local_addr().expect("the port").port().to_string();
        let words = line_with("--port", &port);
        let stand_in = StandIn::serving(&support::keys());
        settled(&case, written_by(&case, &words, &stand_in), "listener");
        let order = [support::KEY, support::CHAIN, support::ANCHOR];
        assert_eq!(stand_in.order(), order, "the bind follows the three reads");
        drop(taken);
        case.finish();
    }

    #[test]
    fn a_taken_port_is_named_with_the_bind_s_error() {
        let case = Case::new("serve-row-bind-named");
        let taken = std::net::TcpListener::bind("127.0.0.1:0").expect("a port on loopback");
        let port = taken.local_addr().expect("the port").port().to_string();
        let words = line_with("--port", &port);
        let ran = support::spawn(CHILD, CHILD, case.root(), &words);
        assert_eq!(ran.status.code(), Some(1), "{ran:?}");
        let line = format!("tod serve: listener: 127.0.0.1:{port}: Bind(AddrInUse)\n");
        assert_eq!(stderr(&ran), line);
        assert_eq!(
            support::status(&case.layout()),
            support::unhealthy("listener")
        );
        drop(taken);
        case.finish();
    }

    #[test]
    fn a_refused_start_writes_unhealthy_ahead_of_its_line() {
        let case = Case::new("serve-row-bind-order");
        let taken = std::net::TcpListener::bind("127.0.0.1:0").expect("a port on loopback");
        let port = taken.local_addr().expect("the port").port().to_string();
        let words = line_with("--port", &port);
        let (mut reader, writer) = std::io::pipe().expect("a pipe");
        let shared = writer.try_clone().expect("a second handle of the pipe");
        let mut command = support::rerun("child", "ready", case.root(), &words);
        command.stdout(writer).stderr(shared);
        let stand_in = support::StandIn::serving(&support::keys());
        support::give(&mut command, &stand_in, &support::references());
        let ran = support::Child::start(command, "ready").ended();
        assert_eq!(ran.status.code(), Some(1), "{ran:?}");
        let mut both = String::new();
        std::io::Read::read_to_string(&mut reader, &mut both).expect("both streams' bytes");
        let line = format!("tod serve: listener: 127.0.0.1:{port}: Bind(AddrInUse)\n");
        let (_, behind) = both.split_once('@').expect("a first mark");
        let written = "written starting\n@written unhealthy\n";
        assert_eq!(behind, format!("{written}{line}"), "{both}");
        drop(taken);
        case.finish();
    }

    #[test]
    fn an_unwired_gate_s_taken_port_is_named_at_the_address_of_its_bind() {
        let case = Case::new("serve-row-bind-unwired");
        let taken = std::net::TcpListener::bind("127.0.0.1:0").expect("a port on loopback");
        let port = taken.local_addr().expect("the port").port().to_string();
        let mut words = line_with("--port", &port);
        let at = words.iter().position(|word| *word == "--bind");
        words[at.expect("the option's word") + 1] = "127.0.0.2";
        let mut command = support::rerun(CHILD, CHILD, case.root(), &words);
        let stand_in = support::StandIn::serving(&support::keys());
        support::give(&mut command, &stand_in, &support::unwired());
        let ran = support::ran_with(command, CHILD, "");
        assert_eq!(ran.status.code(), Some(1), "{ran:?}");
        let line = format!("tod serve: listener: 127.0.0.1:{port}: Bind(AddrInUse)\n");
        assert_eq!(stderr(&ran), line);
        assert_eq!(
            support::status(&case.layout()),
            support::unhealthy("listener")
        );
        drop(taken);
        case.finish();
    }

    #[test]
    fn a_key_of_another_pair_than_the_chain_s_leaf_is_named_by_a_fixed_entry() {
        let case = Case::new("serve-row-key-mismatched");
        let keys = support::keys();
        let other = support::keys();
        let mismatched = support::Keys {
            key_pem: other.key_pem,
            ..keys
        };
        let words = line_with("--bind", "127.0.0.2");
        let mut command = support::rerun(CHILD, CHILD, case.root(), &words);
        let stand_in = support::StandIn::serving(&mismatched);
        support::give(&mut command, &stand_in, &support::references());
        let ran = support::ran_with(command, CHILD, "");
        assert_eq!(ran.status.code(), Some(1), "{ran:?}");
        let line = "tod serve: listener: the key and the chain's leaf: Key\n";
        assert_eq!(stderr(&ran), line);
        assert_eq!(
            support::status(&case.layout()),
            support::unhealthy("listener")
        );
        case.finish();
    }

    #[test]
    fn a_reference_that_is_absent_or_does_not_read_is_named_with_its_fault() {
        let keys = support::keys();
        let sealed = support::answer("SecureString", &keys.key_pem);
        let chain = support::answer("String", &keys.chain_pem);
        let clear = support::answer("String", &keys.key_pem);
        let text = serde_json::Value::from("a text").to_string();
        let (key, cert, anchor) = (support::KEY, support::CHAIN, support::ANCHOR);
        let whole = support::references;
        let no_key = tod::serve::References {
            key: None,
            ..whole()
        };
        let no_chain = tod::serve::References {
            chain: None,
            ..whole()
        };
        let rows = [
            ("listener", "the key reference: absent", no_key, vec![]),
            ("listener", "the chain reference: absent", no_chain, vec![]),
            (
                "listener",
                "the key reference: clear",
                whole(),
                vec![(key, &clear)],
            ),
            (
                "listener",
                "the chain reference: answer",
                whole(),
                vec![(key, &sealed), (cert, &text)],
            ),
            (
                "gate",
                "the anchor reference: answer",
                whole(),
                vec![(key, &sealed), (cert, &chain), (anchor, &text)],
            ),
        ];
        for (word, found, references, answers) in rows {
            let case = Case::new("serve-row-reference-named");
            let mut stand_in = support::StandIn::new();
            for (reference, answer) in answers {
                stand_in.answer(reference, answer);
            }
            let mut command = support::rerun(CHILD, CHILD, case.root(), &LINE);
            support::give(&mut command, &stand_in, &references);
            let ran = support::ran_with(command, CHILD, "");
            assert_eq!(ran.status.code(), Some(1), "{found}: {ran:?}");
            assert_eq!(stderr(&ran), format!("tod serve: {word}: {found}\n"));
            assert_eq!(
                support::status(&case.layout()),
                support::unhealthy(word),
                "{found}"
            );
            case.finish();
        }
    }

    #[test]
    fn a_wired_gate_s_taken_port_is_named_at_the_address_of_its_bind() {
        let case = Case::new("serve-row-bind-wired");
        let taken = std::net::TcpListener::bind("127.0.0.2:0").expect("a port on 127.0.0.2");
        let port = taken.local_addr().expect("the port").port().to_string();
        let mut words = line_with("--port", &port);
        let at = words.iter().position(|word| *word == "--bind");
        words[at.expect("the option's word") + 1] = "127.0.0.2";
        let ran = support::spawn(CHILD, CHILD, case.root(), &words);
        assert_eq!(ran.status.code(), Some(1), "{ran:?}");
        let line = format!("tod serve: listener: 127.0.0.2:{port}: Bind(AddrInUse)\n");
        assert_eq!(stderr(&ran), line);
        assert_eq!(
            support::status(&case.layout()),
            support::unhealthy("listener")
        );
        drop(taken);
        case.finish();
    }

    #[cfg(target_os = "linux")]
    pub(super) fn watched(
        case: &Case,
        role: &str,
        stand_in: &StandIn,
    ) -> (Option<i32>, Vec<String>) {
        let mut child = support::rerun(CHILD, role, case.root(), &LINE);
        support::give(&mut child, stand_in, &support::references());
        let output = support::ran_with(child, role, "");
        let out = String::from_utf8(output.stdout).expect("UTF-8");
        (output.status.code(), marks(&out))
    }

    #[cfg(target_os = "linux")]
    pub(super) fn unbound(reads: usize, reason: &str) -> (Option<i32>, Vec<String>) {
        let mut marks = vec!["held 0".to_owned(), "written starting none 0".to_owned()];
        marks.extend(std::iter::repeat_n("read 0".to_owned(), reads));
        marks.push(format!("written unhealthy {reason} 0"));
        (Some(1), marks)
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_process_holds_no_listening_socket_at_a_read_or_beside_a_data_that_does_not_open() {
        let keys = support::keys();
        let case = Case::new("serve-row-bound-sink");
        assert_eq!(start(&case), 0, "a first start builds data");
        let sink = case.layout().data().join(tod::serve::layout::SINK);
        std::fs::remove_file(&sink).expect("the sink is removed");
        std::fs::create_dir(&sink).expect("a directory at the sink's name");
        assert_eq!(
            watched(&case, "bound", &StandIn::serving(&keys)),
            unbound(0, "sink"),
            "a data that does not open"
        );
        case.finish();

        let rows = [
            (support::KEY, 1, "listener"),
            (support::CHAIN, 2, "listener"),
            (support::ANCHOR, 3, "gate"),
        ];
        for (unresolved, reads, reason) in rows {
            let case = Case::new("serve-row-bound-unresolved");
            let mut stand_in = StandIn::new();
            let values = [
                (support::KEY, "SecureString", &keys.key_pem),
                (support::CHAIN, "String", &keys.chain_pem),
                (support::ANCHOR, "String", &keys.front_pem),
            ];
            for (reference, kind, value) in values {
                if reference != unresolved {
                    stand_in.answer(reference, &support::answer(kind, value));
                }
            }
            assert_eq!(
                watched(&case, "bound", &stand_in),
                unbound(reads, reason),
                "{unresolved} unresolved"
            );
            case.finish();

            let case = Case::new("serve-row-bound-late");
            let role = format!("bound {reads}");
            assert_eq!(
                watched(&case, &role, &StandIn::serving(&keys)),
                unbound(reads, reason),
                "{unresolved} late"
            );
            case.finish();
        }

        let case = Case::new("serve-row-bound-control");
        let settled = [
            "held 0",
            "written starting none 0",
            "read 0",
            "read 0",
            "read 0",
            "written healthy none 1",
            "stepped 1",
        ];
        assert_eq!(
            watched(&case, "bound", &StandIn::serving(&keys)),
            (Some(0), settled.map(str::to_owned).to_vec()),
            "the control: the listener's socket is counted from the settled write on"
        );
        case.finish();
    }

    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    #[test]
    fn a_listener_whose_threads_do_not_start_is_named_on_standard_error() {
        let again = std::io::Error::from_raw_os_error(11).to_string();
        let rows = [
            ("serve-row-workers-named", 5, "Spawn(WouldBlock)"),
            ("serve-row-announcer-named", 10, again.as_str()),
            ("serve-row-losses-named", 11, again.as_str()),
        ];
        for (name, stacks, found) in rows {
            let case = Case::new(name);
            let output = limited(&case, stacks, &support::references());
            assert_eq!(output.status.code(), Some(1), "{output:?}");
            let err = stderr(&output);
            let behind = err.strip_prefix("tod serve: listener: 127.0.0.1:");
            let (port, rest) = behind
                .and_then(|behind| behind.split_once(": "))
                .expect(&err);
            assert!(port.parse::<u16>().is_ok_and(|port| port != 0), "{err}");
            assert_eq!(rest, format!("{found}\n"), "{name}");
            assert_eq!(
                support::status(&case.layout()),
                support::unhealthy("listener")
            );
            case.finish();
        }
    }

    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    #[test]
    fn worker_or_announcer_spawn_failure_ends_unhealthy_with_listener_and_releases_workers() {
        let fits = Case::new("serve-row-workers-fit");
        let output = support::spawn("child", "stacks", fits.root(), &LINE);
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        let out = String::from_utf8(output.stdout).expect("UTF-8");
        assert_eq!(
            marks(&out),
            [
                "fit 9",
                "written starting none",
                "written healthy none",
                "stepped",
                "released 9"
            ],
            "{out}"
        );
        assert!(out.contains(tod::serve::STARTED), "{out}");
        assert_eq!(support::status(&fits.layout()), support::healthy());
        fits.finish();

        for (name, stacks) in [("serve-row-workers", 5), ("serve-row-announcer", 10)] {
            let case = Case::new(name);
            let output = limited(&case, stacks, &support::references());
            assert_eq!(output.status.code(), Some(1), "{output:?}");
            let out = String::from_utf8(output.stdout).expect("UTF-8");
            let marks = marks(&out);
            let fit = marks.first().and_then(|mark| mark.strip_prefix("fit "));
            let fit: usize = fit
                .and_then(|fit| fit.parse().ok())
                .expect("the child's count");
            if name == "serve-row-announcer" {
                assert_eq!(fit, 8, "all workers fit, but the announcer cannot: {out}");
            } else {
                assert!(fit < 8, "{fit} stacks fit, so a worker is refused: {out}");
            }
            assert_eq!(marks.last(), Some(&format!("released {fit}")), "{out}");
            assert_eq!(
                marks[1..marks.len() - 1],
                ["written starting none", "written unhealthy listener"],
                "no version reads healthy: {out}"
            );
            assert!(!out.contains(tod::serve::STARTED), "{out}");
            assert_eq!(
                support::status(&case.layout()),
                support::unhealthy("listener")
            );
            case.finish();
        }
    }

    #[test]
    fn the_unwired_start_writes_starting_then_unhealthy_with_gate_and_no_version_reads_healthy() {
        let case = Case::new("serve-row-unwired");
        let stand_in = StandIn::serving(&support::keys());
        let wait = support::guarded_read();
        let words = line_with("--bind", "127.0.0.2");
        let outcome = through(&case, &words, &stand_in, support::unwired(), wait);
        assert_eq!(outcome, (0, vec!["starting", "unhealthy"]));
        assert_eq!(support::status(&case.layout()), support::gate());
        let order = [support::KEY, support::CHAIN];
        assert_eq!(stand_in.order(), order, "no read of an anchor");
        case.finish();
    }

    #[test]
    fn the_unwired_gate_binds_127_0_0_1_refuses_every_request_and_the_process_stays_up() {
        let case = Case::new("serve-row-gate");
        let keys = support::keys();
        let stand_in = StandIn::serving(&keys);
        let words = line_with("--bind", "127.0.0.2");
        let mut up = support::Up::given(CHILD, case.root(), &words, &stand_in, &support::unwired());
        let address = up.address().expect("the child's start line");
        assert_eq!(
            address.ip(),
            std::net::Ipv4Addr::LOCALHOST,
            "--bind 127.0.0.2 binds 127.0.0.1"
        );
        assert_ne!(address.port(), 0);
        assert_eq!(support::status(&case.layout()), support::gate());
        let (direct, certified) = (support::client(&keys, false), support::client(&keys, true));
        for probe in support::probes() {
            let answer = support::exchange(address, &direct, &probe);
            assert!(
                support::refused(&answer),
                "{:?}: {answer:?}",
                String::from_utf8_lossy(&probe)
            );
        }
        for request in admitted_form() {
            let answer = support::exchange(address, &certified, &request);
            assert!(
                support::refused(&answer),
                "{:?}: {answer:?}",
                String::from_utf8_lossy(&request)
            );
        }
        assert!(up.running(), "the process stays up");
        assert_eq!(support::status(&case.layout()), support::gate());
        assert_eq!(up.finish().status.code(), Some(0));
        case.finish();
    }

    #[test]
    fn the_wired_gate_binds_127_0_0_2_admits_the_unwired_rows_request_and_refuses_each_probe() {
        let case = Case::new("serve-row-wired");
        let keys = support::keys();
        let stand_in = StandIn::serving(&keys);
        let words = line_with("--bind", "127.0.0.2");
        let mut up = support::Up::start(CHILD, case.root(), &words, &stand_in);
        let address = up.address().expect("the child's start line");
        assert_eq!(address.ip(), std::net::Ipv4Addr::new(127, 0, 0, 2));
        assert_ne!(address.port(), 0);
        assert_eq!(support::status(&case.layout()), support::healthy());
        let (direct, certified) = (support::client(&keys, false), support::client(&keys, true));
        for probe in support::probes() {
            let answer = support::exchange(address, &direct, &probe);
            assert!(
                support::refused(&answer),
                "{:?}: {answer:?}",
                String::from_utf8_lossy(&probe)
            );
        }
        let [intake, health] = &admitted_form()[..] else {
            panic!("the two admitted requests");
        };
        let answer = support::exchange(address, &certified, intake);
        let accepted = b"HTTP/1.1 202 Accepted\r\nContent-Length: 7\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{\"v\":1}";
        assert_eq!(answer, accepted, "the admitted event's answer");
        let document = support::document(&support::exchange(address, &certified, health));
        assert_eq!(document["status"], "healthy", "the admitted read's answer");
        assert!(up.running(), "the process stays up");
        assert_eq!(support::status(&case.layout()), support::healthy());
        assert_eq!(up.finish().status.code(), Some(0));
        case.finish();
    }

    #[test]
    fn a_client_that_sends_an_upload_of_the_admitted_size_reads_the_endpoints_answer() {
        let case = Case::new("serve-row-upload");
        let keys = support::keys();
        let stand_in = StandIn::serving(&keys);
        let mut up = support::Up::start(CHILD, case.root(), &LINE, &stand_in);
        let address = up.address().expect("the child's start line");
        let size = usize::try_from(tod_listener_https::Action::Intake.bound()).expect("a size");
        assert_eq!(size, 1_048_576, "the greatest upload that the gate admits");
        let principal = "x-tod-principal: arn:case:iam::role/front";
        let head = format!(
            "POST /v1/intake HTTP/1.1\r\nHost: localhost\r\n{principal}\r\nContent-Length: {size}\r\n\r\n"
        );
        let request = [head.as_bytes(), &vec![b'a'; size]].concat();
        let certified = support::client(&keys, true);
        let (answer, ended) = support::ended_by(address, &certified, &request);
        let refused = b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
        assert_eq!(
            (answer.as_slice(), ended.map(|error| error.kind())),
            (&refused[..], None),
            "the upload is written whole, and the intake's refusal ends with the listener's close alert"
        );

        use std::io::{ErrorKind, Read, Write};
        let name = rustls::pki_types::ServerName::try_from("localhost").expect("a name");
        let tls = rustls::ClientConnection::new(certified.clone(), name).expect("a client");
        let socket = std::net::TcpStream::connect(address).expect("a connection");
        socket
            .set_write_timeout(Some(support::DEADLINE))
            .expect("the case's hang guard");
        let mut stream = rustls::StreamOwned::new(tls, socket);
        stream.write_all(head.as_bytes()).expect("the head");
        let written = stream.write_all(&vec![b'a'; size - 1]);
        written
            .and_then(|()| stream.flush())
            .expect("the upload less its last byte");
        let beside = support::exchange(address, &certified, &support::admitted());
        let document = support::document(&beside);
        assert_eq!(
            (&document["status"], &document["reason"]),
            (&"healthy".into(), &serde_json::Value::Null),
            "a second request's whole exchange beside the unfinished upload"
        );
        stream
            .sock
            .set_nonblocking(true)
            .expect("a read that waits for nothing");
        let mut answer = Vec::new();
        let early = stream
            .read_to_end(&mut answer)
            .map_err(|error| error.kind());
        assert_eq!(
            (answer.as_slice(), early),
            (&b""[..], Err(ErrorKind::WouldBlock)),
            "no answer and no close ahead of the upload's last byte"
        );
        stream
            .sock
            .set_nonblocking(false)
            .expect("a blocking socket");
        stream
            .sock
            .set_read_timeout(Some(support::DEADLINE))
            .expect("the case's hang guard");
        let written = stream.write_all(b"a");
        written
            .and_then(|()| stream.flush())
            .expect("the last byte");
        let ended = stream
            .read_to_end(&mut answer)
            .map_err(|error| error.kind());
        assert_eq!(
            (answer.as_slice(), ended.map(|_| ())),
            (&refused[..], Ok(())),
            "the intake's refusal and the listener's close alert"
        );
        assert!(up.running(), "the process stays up");
        assert_eq!(up.finish().status.code(), Some(0));
        case.finish();
    }

    fn outside_the_range_of_port_zero() -> std::net::TcpListener {
        let range = std::fs::read_to_string("/proc/sys/net/ipv4/ip_local_port_range")
            .expect("the range of ports that the system gives a bind at port 0");
        let ends: Vec<u16> = range
            .split_whitespace()
            .map(|end| end.parse().expect("a port"))
            .collect();
        let [low, high] = ends[..] else {
            panic!("the range's two ends: {range}");
        };
        let outside: Vec<u16> = (1024..=u16::MAX)
            .filter(|port| !(low..=high).contains(port))
            .collect();
        assert!(!outside.is_empty(), "a port outside {low} to {high}");
        let first = usize::try_from(std::process::id()).expect("a process id") % outside.len();
        let free = (0..outside.len())
            .map(|at| outside[(first + at) % outside.len()])
            .find_map(|port| std::net::TcpListener::bind(("127.0.0.1", port)).ok());
        free.expect("a free port outside the range of a bind at port 0")
    }

    #[test]
    fn an_explicit_nonzero_port_serves_at_the_requested_address() {
        let case = Case::new("serve-explicit-port");
        let keys = support::keys();
        let stand_in = StandIn::serving(&keys);
        let reserved = outside_the_range_of_port_zero();
        let requested = reserved.local_addr().expect("the reserved address");
        assert_ne!(requested.port(), 0);
        let port = requested.port().to_string();
        let words = line_with("--port", &port);
        drop(reserved);
        let mut up = support::Up::start(CHILD, case.root(), &words, &stand_in);
        assert_eq!(up.address().expect("the start line"), requested);
        let answer = support::exchange(
            requested,
            &support::client(&keys, true),
            &support::admitted(),
        );
        let document = support::document(&answer);
        assert_eq!(document["status"], "healthy", "the admitted read's answer");
        assert_eq!(up.finish().status.code(), Some(0));
        case.finish();
    }
}

mod jn_4_the_deployments_reads {
    use super::*;

    #[test]
    fn the_health_read_the_address_and_the_eight_probes_each_with_its_failing_control() {
        let case = Case::new("serve-deployment-reads");
        let keys = support::keys();
        let stand_in = support::StandIn::serving(&keys);
        let mut up = support::Up::start(CHILD, case.root(), &LINE, &stand_in);
        let address = up.address().expect("the child's start line");
        assert_eq!(address.ip(), std::net::Ipv4Addr::LOCALHOST);
        let text = std::fs::read_to_string(case.layout().health()).expect("the health file");
        let pasted = text.lines().collect::<Vec<_>>().join(" ");
        let read: serde_json::Value =
            serde_json::from_str(&pasted).expect("the pasted line parses");
        assert_eq!(
            (&read["status"], &read["reason"]),
            (&"healthy".into(), &serde_json::Value::Null)
        );
        let two = format!("{text}{text}");
        let pasted = two.lines().collect::<Vec<_>>().join(" ");
        assert!(
            serde_json::from_str::<serde_json::Value>(&pasted).is_err(),
            "a file of two lines fails the paste"
        );
        let probes = support::probes();
        assert_eq!(probes.len(), 8);
        let client = support::client(&keys, false);
        for probe in probes {
            let answer = support::exchange(address, &client, &probe);
            assert!(
                support::refused(&answer),
                "{:?}: {answer:?}",
                String::from_utf8_lossy(&probe)
            );
        }
        let stand_ins = [
            &b"HTTP/1.1 403 Forbidden\r\nContent-Length: 2\r\nConnection: close\r\n\r\nno"[..],
            b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\nx",
            b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            b"",
        ];
        for stand_in in stand_ins {
            assert!(
                !support::refused(stand_in),
                "the probe's reader fails {stand_in:?}"
            );
        }
        let certified = support::client(&keys, true);
        let answer = support::exchange(address, &certified, &support::admitted());
        let document = support::document(&answer);
        assert_eq!(
            (&document["status"], &document["reason"]),
            (&"healthy".into(), &serde_json::Value::Null),
            "the admitted request's answer"
        );
        let mut other = support::keys();
        (other.front_pem, other.front_key_pem) = support::front("another front");
        let control = support::presenting(&keys, Some(&other));
        let (plain, ended) = support::ended_by(address, &control, &support::admitted());
        assert_eq!(plain, b"", "the control: no plaintext before the alert");
        let ended = ended.expect("the control: the exchange ends in an error");
        let alert = ended
            .get_ref()
            .and_then(|inner| inner.downcast_ref::<rustls::Error>());
        assert_eq!(
            alert,
            Some(&rustls::Error::AlertReceived(
                rustls::AlertDescription::UnknownCA
            )),
            "the control: a certificate of another front reads the listener's alert: {ended:?}"
        );
        assert_eq!(up.finish().status.code(), Some(0));
        case.finish();
    }
}

mod ep_14_no_request_text_and_no_key {
    use std::io::{Read, Write};

    use rustls::pki_types::PrivateKeyDer;
    use rustls::pki_types::pem::PemObject;

    use super::*;
    use support::{base64, found, hex, scanned, spellings};

    const MARKER: &str = "marker-3a9d61f0-request-text";

    fn needles(key_pem: &str) -> Vec<Vec<u8>> {
        let der = PrivateKeyDer::from_pem_slice(key_pem.as_bytes()).expect("the key");
        let der = der.secret_der().to_vec();
        let mut needles = spellings(MARKER.as_bytes());
        needles.push(der.clone());
        needles.push(hex(&der).into_bytes());
        needles.push(hex(&der).to_ascii_uppercase().into_bytes());
        let body = key_pem.lines().filter(|line| !line.starts_with("-----"));
        for line in body.filter(|line| line.len() >= 16) {
            needles.push(line.as_bytes().to_vec());
            needles.push(hex(line.as_bytes()).into_bytes());
            needles.push(hex(line.as_bytes()).to_ascii_uppercase().into_bytes());
        }
        needles
    }

    fn leaking_stream(output: &support::Ran, searched: &[Vec<u8>]) -> Option<&'static str> {
        [("stdout", &output.stdout), ("stderr", &output.stderr)]
            .into_iter()
            .find_map(|(name, bytes)| found(bytes, searched).then_some(name))
    }

    #[test]
    fn the_stdout_scan_finds_a_binary_needle_through_the_child_guard() {
        let mut command = std::process::Command::new("/bin/sh");
        command.args(["-c", r"printf 'prefix\377\000\r\n'"]);
        let up = support::Up::guard(command, "binary stdout", "");
        let ran = up.finish();
        assert!(ran.status.success());
        let searched = [b"\xff\0\r\n".to_vec()];
        assert_eq!(leaking_stream(&ran, &searched), Some("stdout"));
    }

    fn files_holding(root: &Path, needles: &[Vec<u8>]) -> Vec<std::path::PathBuf> {
        let mut files = Vec::new();
        support::files_under(root, &mut files);
        assert!(files.len() > 5, "the start wrote its files: {files:?}");
        scanned(root, needles).unwrap_or_else(|refused| panic!("{refused}"))
    }

    #[test]
    fn the_marker_and_the_key_stand_in_no_output_and_no_file_under_the_root() {
        let case = Case::new("serve-marker");
        let keys = support::keys();
        let mut searched = needles(&keys.key_pem);
        let stand_in = support::StandIn::serving(&keys);
        let mut up = support::Up::start(CHILD, case.root(), &LINE, &stand_in);
        let address = up.address().expect("the child's start line");
        let certified = support::client(&keys, true);
        let principal = format!("GET /v1/health HTTP/1.1\r\nx-tod-principal: {MARKER}\r\n\r\n");
        let answer = support::exchange(address, &certified, principal.as_bytes());
        assert_eq!(
            support::document(&answer)["status"],
            "healthy",
            "the marker's request is admitted"
        );
        assert!(
            !found(&answer, &searched),
            "the health answer holds no marker"
        );
        let duplicate = format!(
            "GET /v1/health HTTP/1.1\r\nx-tod-principal: {MARKER}\r\nx-tod-principal: {MARKER}\r\n\r\n"
        );
        let answer = support::exchange(address, &certified, duplicate.as_bytes());
        assert!(
            support::refused(&answer),
            "two marked principals are refused"
        );
        assert!(!found(&answer, &searched));
        let direct = support::client(&keys, false);
        let answer = support::exchange(address, &direct, principal.as_bytes());
        assert!(
            support::refused(&answer),
            "a direct caller's principal is refused"
        );
        let mut plain = std::net::TcpStream::connect(address).expect("a connection");
        let _ = write!(plain, "GET /v1/health HTTP/1.1\r\nX-Note: {MARKER}\r\n\r\n");
        let _ = plain.read_to_end(&mut Vec::new());
        let client = support::client(&keys, false);
        let unparsed =
            format!("GET /v1/health HTTP/1.1\r\nX-Note: {MARKER}\r\nX {MARKER}: v\r\n\r\n");
        assert!(support::exchange(address, &client, unparsed.as_bytes()).is_empty());
        let refused = format!(
            "POST /v1/intake HTTP/1.1\r\nX-Note: {MARKER}\r\nAuthorization: {MARKER}\r\nContent-Length: {}\r\n\r\n{MARKER}",
            MARKER.len()
        );
        let answer = support::exchange(address, &client, refused.as_bytes());
        assert!(support::refused(&answer), "expected an empty refusal");
        assert!(!found(&answer, &searched), "the refusal holds no marker");
        let wal = case
            .layout()
            .data()
            .join("records")
            .join(format!("{}-wal", tod_store_sqlite::FILE_NAME));
        assert!(
            wal.is_file(),
            "the live scan includes the record store's WAL"
        );
        assert!(
            files_holding(case.root(), &searched).is_empty(),
            "live files hold a marker or key"
        );
        let output = up.finish();
        assert_eq!(output.status.code(), Some(0));
        assert_eq!(leaking_stream(&output, &searched), None);
        assert_eq!(
            files_holding(case.root(), &searched),
            Vec::<std::path::PathBuf>::new()
        );

        let other = support::keys();
        searched.extend(needles(&other.key_pem));
        let refused_key = Case::new("serve-marker-key");
        let mut refusing = support::StandIn::new();
        let sealed = support::answer("SecureString", &other.key_pem);
        refusing.answer(support::KEY, &sealed);
        refusing.answer(support::CHAIN, &support::answer("String", &keys.chain_pem));
        refusing.answer(support::ANCHOR, &support::answer("String", &keys.front_pem));
        let mut command = support::rerun(CHILD, CHILD, refused_key.root(), &LINE);
        support::give(&mut command, &refusing, &support::references());
        let output = support::ran_with(command, CHILD, "");
        assert_eq!(output.status.code(), Some(1), "a refused key");
        assert_eq!(
            support::status(&refused_key.layout()),
            support::unhealthy("listener"),
            "the TLS library refuses the key behind its three reads"
        );
        let order = [support::KEY, support::CHAIN, support::ANCHOR].map(str::to_owned);
        assert_eq!(refusing.order(), order, "the start read all three");
        assert_eq!(leaking_stream(&output, &searched), None);
        assert_eq!(
            files_holding(refused_key.root(), &searched),
            Vec::<std::path::PathBuf>::new()
        );

        let quoted = serde_json::Value::from(other.key_pem.as_str()).to_string();
        let faults = [
            ("clear", support::answer("String", &other.key_pem)),
            (
                "twice",
                format!(
                    "{{\"Parameter\":{{\"Type\":\"SecureString\",\"Value\":{quoted},\"Value\":{quoted}}}}}"
                ),
            ),
            ("text", quoted.clone()),
            (
                "long",
                support::answer(
                    "SecureString",
                    &format!("{}{}", other.key_pem, "x".repeat(16 * 1024)),
                ),
            ),
        ];
        for (row, text) in faults {
            let faulted = Case::new(&format!("serve-marker-{row}"));
            let mut failing = support::StandIn::new();
            failing.answer(support::KEY, &text);
            let mut command = support::rerun(CHILD, CHILD, faulted.root(), &LINE);
            support::give(&mut command, &failing, &support::references());
            let output = support::ran_with(command, CHILD, "");
            assert_eq!(
                output.status.code(),
                Some(1),
                "{row}: a key's read that fails"
            );
            assert_eq!(
                support::status(&faulted.layout()),
                support::unhealthy("listener"),
                "{row}"
            );
            assert_eq!(
                failing.order(),
                [support::KEY],
                "{row}: the start ends at the key's read"
            );
            assert_eq!(leaking_stream(&output, &searched), None, "{row}");
            assert_eq!(
                files_holding(faulted.root(), &searched),
                Vec::<std::path::PathBuf>::new(),
                "{row}"
            );
            faulted.finish();
        }

        let control = case.layout().tod().join("control");
        std::fs::write(&control, MARKER).expect("the control's file");
        assert_eq!(
            files_holding(case.root(), &searched),
            std::slice::from_ref(&control)
        );
        let line = keys.key_pem.lines().nth(1).expect("a body line");
        assert!(
            found(line.as_bytes(), &searched),
            "the control: the key's base64 is found"
        );
        for digits in [
            hex(line.as_bytes()),
            hex(line.as_bytes()).to_ascii_uppercase(),
        ] {
            assert!(
                found(digits.as_bytes(), &searched),
                "the control: the hexadecimal digits of a line of the key's text are found"
            );
        }
        for lead in 0..3 {
            let note = format!("{}{MARKER}\r\n\r\n", "x".repeat(lead));
            let shown = hex(note.as_bytes());
            for shown in [shown.to_ascii_uppercase(), shown] {
                assert!(
                    found(shown.as_bytes(), &searched),
                    "the control: the marker's hexadecimal digits are found"
                );
            }
            let encoded = base64(&note.as_bytes()[..note.len() / 3 * 3]);
            assert!(
                found(encoded.as_bytes(), &searched),
                "the control: the marker's base64 is found behind {lead} bytes"
            );
        }
        refused_key.finish();
        case.finish();
    }

    const MKFIFO: [&str; 2] = ["/usr/bin/mkfifo", "/bin/mkfifo"];

    #[test]
    fn a_link_and_a_fifo_under_the_root_each_fail_the_scan_with_the_path_and_the_kind() {
        let (case, outside) = (Case::new("serve-scan"), Case::new("serve-scan-outside"));
        let needles = vec![MARKER.as_bytes().to_vec()];
        let (kept, target) = (case.root().join("kept"), outside.root().join("target"));
        std::fs::write(&kept, MARKER).expect("a file under the root");
        std::fs::write(&target, MARKER).expect("a file outside the root");
        let scan = |planted: &Path, kind: &str| {
            let (root, needles) = (case.root().to_path_buf(), needles.clone());
            let (done, scans) = std::sync::mpsc::channel();
            std::thread::spawn(move || done.send(scanned(&root, &needles)));
            let scan = scans.recv_timeout(support::DEADLINE);
            let refused = format!(
                "{}: {kind}, where the scan reads regular files alone",
                planted.display()
            );
            assert_eq!(scan.expect("the scan returns"), Err(refused));
            std::fs::remove_file(planted).expect("the planted entry is removed");
        };
        let held = std::slice::from_ref(&kept);
        assert_eq!(scanned(case.root(), &needles).as_deref(), Ok(held));
        let link = case.root().join("link");
        std::os::unix::fs::symlink(&target, &link).expect("a link out of the root");
        scan(&link, "a link");
        let fifo = case.root().join("fifo");
        let mkfifo = MKFIFO
            .into_iter()
            .find(|program| Path::new(program).is_file());
        let mkfifo = mkfifo.expect("mkfifo stands at a fixed system path");
        let made = std::process::Command::new(mkfifo).arg(&fifo).status();
        assert!(
            made.expect("mkfifo runs").success(),
            "mkfifo makes the FIFO"
        );
        scan(&fifo, "a FIFO");
        assert_eq!(scanned(case.root(), &needles).as_deref(), Ok(held));
        outside.finish();
        case.finish();
    }
}

#[test]
fn a_dropped_up_reaps_a_child_that_never_reaches_its_start_line() {
    use std::io::Write;
    let case = Case::new("serve-up-dropped");
    let mut stand_in = support::StandIn::new();
    let hold = stand_in.hold(support::KEY);
    let mut command = support::rerun(CHILD, "held", case.root(), &LINE);
    support::give(&mut command, &stand_in, &support::references());
    let mut up = support::Up::guard(command, "held", "");
    let pid = up.id();
    let mut kept = hold.reached();
    assert_eq!(
        stand_in.order(),
        [support::KEY],
        "the key's read started its stand-in"
    );
    assert!(
        support::signal(pid, 0) && up.running() && support::signal(hold.pid(), 0),
        "the child runs, blocked on the read of its key, and the key's stand-in holds its pipe open"
    );
    drop(up);
    assert!(!support::signal(pid, 0), "the child is reaped");
    let closed = loop {
        if let Err(error) = kept.write(b"x") {
            break error.kind();
        }
    };
    assert_eq!(
        closed,
        std::io::ErrorKind::BrokenPipe,
        "the key's stand-in ends at its first write, whose reader the drop ended, and closes its pipe"
    );
    case.finish();
}

#[test]
fn an_up_whose_child_writes_past_a_pipes_bound_ends_with_the_guards_failure() {
    use std::os::unix::process::ExitStatusExt;
    let case = Case::new("serve-up-flood");
    for (role, pipe) in [("flood out", "pipe 0"), ("flood err", "pipe 1")] {
        let command = support::rerun("guarded", role, case.root(), &[]);
        let mut up = support::Up::guard(command, role, "");
        let stopped = up.address().expect_err("a capture past the bound");
        let bound = format!("wrote past the bound of {pipe}");
        assert!(stopped.why.contains(&bound), "{role}: {}", stopped.why);
        assert_eq!(
            stopped.status.signal(),
            Some(9),
            "{role}: {}",
            stopped.status
        );
    }
    case.finish();
}

mod the_stand_in_of_the_client {
    use std::fs;
    use std::io::ErrorKind;
    use std::panic::{self, AssertUnwindSafe};

    use super::support::{self, StandIn};

    #[cfg(target_os = "linux")]
    #[test]
    fn fifo_mode_is_private_even_under_a_restrictive_umask() {
        let case = support::Case::new("serve-fifo-mode");
        let command = support::rerun("guarded", "fifo mode", case.root(), &[]);
        let ran = support::ran_with(command, "fifo mode", "");
        assert!(
            ran.status.success(),
            "{}",
            String::from_utf8_lossy(&ran.stderr)
        );
        let out = String::from_utf8(ran.stdout).expect("UTF-8");
        assert_eq!(
            super::marks(&out),
            [super::FIFO_MODE_CHECKED],
            "the `fifo mode` arm of `guarded` ran to its last check: {out}"
        );
        case.finish();
    }

    #[test]
    fn a_dropped_stand_in_unlinks_its_own_names_and_enters_no_directory_it_did_not_make() {
        let keys = support::keys();
        let stand_in = StandIn::serving(&keys);
        let root = stand_in.root().to_path_buf();
        let pipe = stand_in.pipe(support::KEY);
        assert!(
            root.join("client").is_file() && pipe.parent() == Some(root.as_path()),
            "the script and a pipe stand directly under the stand-in's directory"
        );
        drop(stand_in);
        assert!(
            !root.exists(),
            "the drop removes the directory with its script and its pipes"
        );

        let stand_in = StandIn::serving(&keys);
        let root = stand_in.root().to_path_buf();
        let foreign = root.join("foreign");
        fs::create_dir(&foreign).expect("a directory that the stand-in did not make");
        fs::write(foreign.join("kept"), "kept").expect("a file in it");
        let dropped = panic::catch_unwind(AssertUnwindSafe(|| drop(stand_in)));
        assert!(
            dropped.is_err(),
            "the drop names the entry that keeps the directory"
        );
        assert_eq!(
            fs::read_to_string(foreign.join("kept")).expect("the file"),
            "kept",
            "a directory that the stand-in did not make is not entered"
        );
        assert!(
            !root.join("client").exists() && !pipe.exists(),
            "the stand-in's own names are unlinked"
        );
        fs::remove_file(foreign.join("kept")).expect("the file removed");
        for dir in [foreign, root] {
            fs::remove_dir(dir).expect("an empty directory removed");
        }

        let stand_in = StandIn::new();
        let root = stand_in.root().to_path_buf();
        let aside = root.with_extension("aside");
        fs::rename(&root, &aside).expect("the directory moved aside");
        fs::create_dir(&root).expect("another directory at the name");
        fs::write(root.join("client"), "kept").expect("a file at a name the stand-in owns");
        let dropped = panic::catch_unwind(AssertUnwindSafe(|| drop(stand_in)));
        assert!(dropped.is_err(), "the drop refuses another directory");
        assert_eq!(
            fs::read_to_string(root.join("client")).expect("the file"),
            "kept",
            "a directory replaced under its name keeps its entry"
        );
        fs::remove_file(root.join("client")).expect("the file removed");
        fs::remove_file(aside.join("client")).expect("the script removed");
        for dir in [root, aside] {
            fs::remove_dir(dir).expect("an empty directory removed");
        }
    }

    #[test]
    fn a_stand_ins_answer_goes_to_the_pipe_it_made_and_to_no_other_file_at_its_name() {
        let mut stand_in = StandIn::new();
        stand_in.hold(support::KEY);
        let pipe = stand_in.pipe(support::KEY);
        let aside = stand_in.root().join("aside");
        let mut refused = |row: &str| {
            let written = stand_in.write(support::KEY, "an answer");
            let written = written.map_err(|error| error.kind());
            assert_eq!(written, Err(ErrorKind::InvalidInput), "{row}");
        };
        fs::rename(&pipe, &aside).expect("the pipe moved aside");
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.expect("mkfifo runs").success(), "another pipe");
        refused("another pipe at the pipe's name");
        fs::remove_file(&pipe).expect("the other pipe removed");

        fs::write(&pipe, "kept").expect("a file at the pipe's name");
        refused("a file at the pipe's name");
        assert_eq!(
            fs::read_to_string(&pipe).expect("the file"),
            "kept",
            "the file takes no byte"
        );
        fs::remove_file(&pipe).expect("the file removed");

        std::os::unix::fs::symlink(&aside, &pipe).expect("a link at the pipe's name");
        refused("a link to the pipe at the pipe's name");
        fs::remove_file(&pipe).expect("the link removed");

        fs::rename(&aside, &pipe).expect("the pipe moved back");
        stand_in.answer(support::KEY, "an answer");
        assert_eq!(
            fs::read_to_string(&pipe).expect("the pipe's reader"),
            "an answer",
            "the control: the pipe that the stand-in made takes the answer"
        );
    }
}

/// CQ-17 of the catalog of `tod serve`: a root has one owning process. A holder is the entry in a child of this
/// binary that holds its root at its wait or at a stop point of its set-up; a second process is the built binary
/// for the four commands and the entry in a second child for a second start.
#[cfg(target_os = "linux")]
mod cq_17_a_root_has_one_owning_process {
    use super::*;
    use std::os::unix::fs::DirBuilderExt;
    use std::os::unix::process::ExitStatusExt;
    use std::panic::catch_unwind;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};
    use support::watch::{self, Event};
    use support::{Child, OUT, Ran};
    use tod::stores;
    use tod_core::ports::record_store::{Record, RecordStore, Versioned};
    use tod_core::records::{EventStatus, Key, ScopeId};

    /// Linux assigns SIGSTOP 19 and SIGCONT 18 on x86, arm, aarch64, and riscv.
    const SIGSTOP_SIGCONT: (i32, i32) = match std::env::consts::ARCH.as_bytes() {
        [b'm', b'i', b'p', b's', ..] => (23, 25),
        b"sparc" | b"sparc64" => (17, 19),
        _ => (19, 18),
    };
    const SIGSTOP: i32 = SIGSTOP_SIGCONT.0;
    const SIGCONT: i32 = SIGSTOP_SIGCONT.1;
    const TASK: &str = "0123456789abcdef0123456789abcdef";
    const ALONE: &str = "TOD_SERVE_CQ17_ALONE";
    const ENTERED: &str = "@cq17 alone";

    pub(super) fn holder(case: &Case, role: &str) -> Child {
        let mut command = support::rerun("child", role, case.root(), &LINE);
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let stand_in = support::StandIn::serving(&support::keys());
        support::give(&mut command, &stand_in, &support::references());
        Child::start(command, role).keeping(stand_in)
    }

    pub(super) fn released(mut holder: Child) {
        holder.close_input();
        let ran = holder.ended();
        assert_eq!(ran.status.code(), Some(0), "the released holder: {ran:?}");
    }

    fn command(word: &str, root: &Path) -> Ran {
        let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
        command.arg(word).arg(root).stdin(Stdio::null());
        if word == "cancel" {
            command.arg(TASK);
        }
        support::ran(command, word)
    }

    fn refused(ran: &Ran, word: &str) {
        assert_eq!(ran.status.code(), Some(3), "{word}: {ran:?}");
        let err = String::from_utf8_lossy(&ran.stderr);
        assert_eq!(
            err,
            format!("tod {word}: another process holds the root, and no front is named for it\n")
        );
        assert!(ran.stdout.is_empty(), "{word}: {ran:?}");
    }

    fn succeeded(ran: &Ran, what: &str) {
        assert_eq!(ran.status.code(), Some(0), "{what}: {ran:?}");
    }

    pub(super) fn queue(case: &Case, beside: &[&Path]) -> watch::Queue {
        let data = case.layout().data().to_path_buf();
        let parts = ["records", "blobs", "spool"].map(|part| data.join(part));
        let mut dirs: Vec<PathBuf> = beside.iter().map(|dir| dir.to_path_buf()).collect();
        dirs.push(data);
        dirs.extend(parts);
        watch::Queue::new(dirs, watch::ALL_EVENTS)
    }

    fn watched<T>(case: &Case, beside: &[&Path], run: impl FnOnce() -> T) -> (T, Vec<Event>) {
        let mut queue = queue(case, beside);
        (run(), queue.drain())
    }

    fn reran_alone(name: &str) -> bool {
        let (_, module) = module_path!().split_once("::").expect("the case's module");
        let name = format!("{module}::{name}");
        let thread = std::thread::current();
        let caller = thread.name().expect("the test case's name");
        let flags = ["--include-ignored", "--nocapture", "--test-threads=1"];
        let exact = ["--exact", caller].into_iter().chain(flags);
        if let Ok(parent) = std::env::var(ALONE)
            && std::env::args_os().skip(1).eq(exact)
        {
            assert_eq!(parent, caller, "the guard names its own case");
            assert_eq!(name, caller, "the guard names its own case");
            println!("\n{ENTERED}");
            return false;
        }
        let ran = Command::new(std::env::current_exe().expect("the test binary's path"))
            .args(["--exact", &name])
            .args(flags)
            .env(ALONE, caller)
            .output()
            .expect("the isolated case runs");
        let out = String::from_utf8_lossy(&ran.stdout);
        let err = String::from_utf8_lossy(&ran.stderr);
        let entered = out.lines().filter(|line| *line == ENTERED).count();
        assert_eq!(
            (ran.status.code(), entered),
            (Some(0), 1),
            "{name}: {}\n{out}\n{err}",
            ran.status
        );
        eprint!("{err}");
        true
    }

    fn failed(ran: std::thread::Result<bool>, texts: &[&str]) {
        let payload = ran.expect_err("the guard fails its case");
        let message = *payload.downcast::<String>().expect("a formatted panic");
        assert!(texts.iter().all(|text| message.contains(text)), "{message}");
    }

    #[test]
    fn a_guard_fails_a_red_body_and_another_case_s_name() {
        let ran = catch_unwind(|| reran_alone("a_guard_fails_a_red_body_and_another_case_s_name"));
        match ran {
            Ok(false) => panic!("a red body"),
            ran => failed(ran, &["left: (Some(101), 1)", "a red body"]),
        }
        let other = || reran_alone("a_command_meets_the_lease_of_its_own_root_alone");
        failed(catch_unwind(other), &["the guard names its own case"]);
        let missing = catch_unwind(|| reran_alone("a_case_of_no_name"));
        failed(missing, &["left: (Some(0), 0)", "right: (Some(0), 1)"]);
    }

    #[test]
    fn a_guard_fails_a_child_that_enters_its_body_twice() {
        let ran = catch_unwind(|| reran_alone("a_guard_fails_a_child_that_enters_its_body_twice"));
        match ran {
            Ok(false) => println!("\n{ENTERED}"),
            ran => failed(ran, &["left: (Some(0), 2)"]),
        }
    }

    fn second_start(case: &Case, file: &Path) -> Ran {
        let mode = |file: &Path| {
            let found = std::fs::symlink_metadata(file).expect("the health file's metadata");
            std::os::unix::fs::MetadataExt::mode(&found)
        };
        let (var, end) = ([case.root().join("var")], case.root().join("watch-end"));
        let before = mode(file);
        let (second, named) = watch::during(&end, &var, watch::NAMES, || {
            support::spawn("child", CHILD, case.root(), &LINE)
        });
        assert_eq!(
            named,
            Vec::new(),
            "the second start makes and removes no entry of var"
        );
        assert_eq!(
            mode(file),
            before,
            "the second start leaves the health file's mode"
        );
        second
    }

    fn second_refused(ran: &Ran) {
        assert_eq!(ran.status.code(), Some(1), "{ran:?}");
        let err = String::from_utf8_lossy(&ran.stderr);
        assert_eq!(err, "tod serve: another process holds the root\n");
        let out = String::from_utf8_lossy(&ran.stdout);
        assert!(!out.contains(tod::serve::STARTED), "{out}");
    }

    /// Before the first start creates `data`, `staging` returns the path to the sole empty directory named
    /// `setup-` followed by 32 lowercase hexadecimal digits under `var/tod`.
    fn staging(case: &Case) -> PathBuf {
        let layout = case.layout();
        let (tod, data) = (layout.tod(), layout.data());
        let found = std::fs::symlink_metadata(data).map_err(|error| error.kind());
        assert_eq!(found.err(), Some(std::io::ErrorKind::NotFound), "no data");
        let names: Vec<String> = support::listing(tod)
            .into_iter()
            .map(|(name, _)| name)
            .filter(|name| name.starts_with("setup-"))
            .collect();
        let [name] = &names[..] else {
            panic!("one staging directory: {names:?}")
        };
        let hex = &name["setup-".len()..];
        let lower = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
        assert!(hex.len() == 32 && hex.bytes().all(lower), "{name}");
        let path = tod.join(name);
        let kind = std::fs::symlink_metadata(&path).expect("the staging directory");
        assert!(
            kind.is_dir() && support::listing(&path).is_empty(),
            "{name}"
        );
        path
    }

    fn paused(records: &dyn RecordStore) -> bool {
        let row = records.get(&Key::Scope(ScopeId::STORE));
        let row = row.expect("the store's scope row reads");
        matches!(row.map(Versioned::into_record), Some(Record::Scope(scope)) if scope.paused_at.is_some())
    }

    #[test]
    fn each_command_beside_a_live_holder_ends_at_status_3_and_opens_no_entry_of_the_data_directory()
    {
        if reran_alone(
            "each_command_beside_a_live_holder_ends_at_status_3_and_opens_no_entry_of_the_data_directory",
        ) {
            return;
        }

        let case = Case::new("serve-own-commands");
        let data = case.layout().data().to_path_buf();
        let mut holder = holder(&case, "hold");
        holder.line(OUT, "@waiting");
        let mut queue = queue(&case, &[]);
        for part in ["records", "blobs", "spool"] {
            let path = data.join(part);
            let mode = std::fs::metadata(&path)
                .expect("a store directory")
                .permissions();
            std::fs::set_permissions(&path, mode).expect("reapply its mode");
            let mask = watch::ATTRIB | watch::IS_DIR;
            let mut control = queue.drain();
            control.sort();
            assert_eq!(
                control,
                [
                    (data.clone(), mask, part.to_owned()),
                    (path, mask, String::new())
                ]
            );
        }
        for word in ["status", "pause", "resume", "cancel"] {
            let refusal = command(word, &data);
            let events = queue.drain();
            refused(&refusal, word);
            assert_eq!(
                events,
                watch::looked(&data),
                "{word}: the lease's look alone"
            );
        }
        released(holder);
        let teardown = queue.drain();
        assert!(
            teardown.contains(&(
                data.clone(),
                watch::CLOSE_NOWRITE | watch::IS_DIR,
                String::new()
            )),
            "the holder's lease closes: {teardown:?}"
        );
        let control = command("status", &data);
        let events = queue.drain();
        succeeded(&control, "the control");
        let records = data.join("records");
        assert!(
            events.iter().any(|(path, mask, name)| *path == records
                && mask & watch::OPEN != 0
                && name == tod_store_sqlite::FILE_NAME),
            "the control: the watch sees the open of the record store's file: {events:?}"
        );
        let closes = watch::CLOSE_WRITE | watch::CLOSE_NOWRITE;
        let engine = events.iter().rposition(|(path, mask, name)| {
            *path == records && name == tod_store_sqlite::FILE_NAME && mask & closes != 0
        });
        let lease = events
            .iter()
            .rposition(|(path, mask, name)| *path == data && name.is_empty() && mask & closes != 0);
        assert!(
            matches!((engine, lease), (Some(engine), Some(lease)) if engine < lease),
            "the control: the record store closes ahead of the lease: {events:?}"
        );
        case.finish();
    }

    #[test]
    fn a_second_start_beside_a_live_holder_ends_at_status_1_and_writes_and_opens_nothing() {
        if reran_alone(
            "a_second_start_beside_a_live_holder_ends_at_status_1_and_writes_and_opens_nothing",
        ) {
            return;
        }

        let case = Case::new("serve-own-second");
        let layout = case.layout();
        let mut holder = holder(&case, "hold");
        holder.line(OUT, "@waiting");
        let health = std::fs::read(layout.health()).expect("the holder's health file");
        let listed = support::listing(layout.tod());
        let (second, events) = watched(&case, &[layout.tod()], || {
            second_start(&case, layout.health())
        });
        second_refused(&second);
        assert_eq!(
            std::fs::read(layout.health()).expect("the holder's health file"),
            health,
            "the holder's health file keeps its bytes"
        );
        assert_eq!(support::status(&layout), support::healthy());
        assert_eq!(support::listing(layout.tod()), listed, "names with inodes");
        assert_eq!(
            events,
            watch::looked(layout.tod()),
            "the second start's lock of var/tod alone"
        );
        let scope = support::registered(&support::open_records(&layout, &StoreClock::at(START)));
        let ((), events) = watched(&case, &[layout.tod()], || released(holder));
        closed_in_order(&events, layout.tod(), layout.data(), scope);
        case.finish();
    }

    #[test]
    fn a_pause_the_binary_commits_on_a_stopped_root_holds_the_next_arrival_until_a_resume() {
        if reran_alone(
            "a_pause_the_binary_commits_on_a_stopped_root_holds_the_next_arrival_until_a_resume",
        ) {
            return;
        }

        let case = Case::new("serve-own-stopped");
        let (layout, clock) = (case.layout(), StoreClock::at(START));
        let data = layout.data().to_path_buf();
        let mut first = holder(&case, "hold");
        first.line(OUT, "@waiting");
        released(first);
        let pause = command("pause", &data);
        succeeded(&pause, "the pause");
        let line = String::from_utf8_lossy(&pause.stdout);
        assert!(
            line.starts_with("status at_ms=")
                && line.contains(" paused=yes paused_at_ms=")
                && line.ends_with(" sources=-\n"),
            "{line}"
        );
        support::append(&layout, &["a"]);
        let mut paused_service = holder(&case, "hold");
        paused_service.line(OUT, "@waiting");
        let records = support::open_records(&layout, &clock);
        let events = support::events(&records);
        let delivery = tod_core::records::DeliveryId::new(
            support::source(),
            tod_core::records::DeliveryKey::new("a").expect("a delivery key"),
        );
        assert!(
            matches!(&events[..], [event] if event.delivery_id == delivery && event.status == EventStatus::Pending && event.task.is_none()),
            "{events:?}"
        );
        assert!(
            support::tasks(&records).is_empty(),
            "no task under the pause"
        );
        drop(records);
        released(paused_service);
        succeeded(&command("resume", &data), "the resume");
        assert_eq!(start(&case), 0);
        support::delivered(&layout, &clock, &["a"]);
        case.finish();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_status_of_a_killed_service_names_its_process_as_gone() {
        if reran_alone("the_status_of_a_killed_service_names_its_process_as_gone") {
            return;
        }

        let case = Case::new("serve-own-gone");
        let data = case.layout().data().to_path_buf();
        let mut first = holder(&case, "hold");
        first.line(OUT, "@waiting");
        let id = first.id();
        let killed = first.kill();
        assert_eq!(killed.status.signal(), Some(9), "{killed:?}");
        let ran = command("status", &data);
        succeeded(&ran, "behind the kill");
        let out = String::from_utf8_lossy(&ran.stdout);
        let lines: Vec<&str> = out.lines().collect();
        let named: Vec<&str> = lines
            .iter()
            .copied()
            .filter(|line| line.starts_with("service "))
            .collect();
        assert_eq!(named.len(), 1, "one service line: {out}");
        assert_eq!(lines.last(), named.first(), "the last line: {out}");
        let field = |line: &str, name: &str| {
            let prefix = format!("{name}=");
            let mut values = line
                .split(' ')
                .filter_map(|word| word.strip_prefix(&prefix));
            values.next().map(str::to_owned)
        };
        let service = named[0];
        let read: Vec<Option<String>> = ["status", "reason", "pid", "process"]
            .iter()
            .map(|name| field(service, name))
            .collect();
        let held: Vec<Option<String>> = ["healthy", "-", &id.to_string(), "gone"]
            .iter()
            .map(|value| Some((*value).to_owned()))
            .collect();
        assert_eq!(read, held, "{service}");
        let mut relative = Command::new(env!("CARGO_BIN_EXE_tod"));
        let tod = data.parent().expect("var/tod");
        relative
            .args(["status", "data"])
            .current_dir(tod)
            .stdin(Stdio::null());
        let again = support::ran(relative, "status");
        succeeded(&again, "a root named from var/tod");
        let again = String::from_utf8_lossy(&again.stdout);
        let again = again.lines().find(|line| line.starts_with("service "));
        let again = again.expect("a service line for a root named from var/tod");
        let fields =
            |line: &str| ["status", "reason", "pid", "process"].map(|name| field(line, name));
        assert_eq!(fields(again), fields(service), "{again}");
        let alias = command("status", &data.join("../data"));
        succeeded(&alias, "the same data directory through ..");
        let alias = String::from_utf8_lossy(&alias.stdout);
        let last = alias.lines().last().expect("status output");
        assert_eq!(fields(last), fields(service), "{alias}");
        let age = field(service, "at_age_ms").expect("an age");
        assert!(age.parse::<u64>().is_ok(), "{service}");
        let host = field(lines[0], "host_ms").expect("the header's host_ms");
        assert!(host.parse::<u64>().is_ok(), "{}", lines[0]);
        assert_eq!(
            field(lines[0], "store_ahead_ms").as_deref(),
            Some("0"),
            "{}",
            lines[0]
        );
        case.finish();
    }

    #[test]
    fn a_killed_holder_leaves_its_lease_to_the_next_process_and_a_stopped_holder_keeps_it() {
        if reran_alone(
            "a_killed_holder_leaves_its_lease_to_the_next_process_and_a_stopped_holder_keeps_it",
        ) {
            return;
        }

        let case = Case::new("serve-own-kill");
        let data = case.layout().data().to_path_buf();
        let mut first = holder(&case, "hold");
        first.line(OUT, "@waiting");
        refused(&command("status", &data), "status");
        let killed = first.kill();
        assert_eq!(killed.status.signal(), Some(9), "{killed:?}");
        succeeded(&command("status", &data), "behind the kill");
        assert_eq!(start(&case), 0, "the next start takes both locks");
        assert_eq!(support::status(&case.layout()), support::healthy());
        let mut stopped = holder(&case, "hold");
        stopped.line(OUT, "@waiting");
        let id = stopped.id();
        assert!(stopped.signal(SIGSTOP), "the stop signal is sent");
        stopped
            .reached_alive(|| support::process_state(id) == 'T')
            .unwrap_or_else(|failed| panic!("{} before the holder's stop", failed.why));
        refused(&command("status", &data), "status");
        assert_eq!(
            support::process_state(id),
            'T',
            "the holder is still stopped"
        );
        assert!(stopped.signal(SIGCONT), "the signal to go on is sent");
        released(stopped);
        succeeded(&command("status", &data), "behind the holder's end");
        case.finish();
    }

    #[test]
    fn a_word_beside_a_process_that_holds_the_record_stores_file_does_not_open_the_stores() {
        if reran_alone(
            "a_word_beside_a_process_that_holds_the_record_stores_file_does_not_open_the_stores",
        ) {
            return;
        }

        let case = Case::new("serve-own-file");
        let data = case.layout().data().to_path_buf();
        let mut first = holder(&case, "hold");
        first.line(OUT, "@waiting");
        let killed = first.kill();
        assert_eq!(killed.status.signal(), Some(9), "{killed:?}");
        let log = format!("{}-wal", tod_store_sqlite::FILE_NAME);
        let log = std::fs::metadata(data.join("records").join(log));
        let length = log.expect("the record store's log").len();
        assert!(length > 0, "the killed holder leaves bytes in the log");
        let mut file = holder(&case, "file");
        file.line(OUT, "@opened");
        let beside = command("status", &data);
        assert_eq!(beside.status.code(), Some(1), "{beside:?}");
        let err = String::from_utf8_lossy(&beside.stderr);
        let main = data.join("records").join(tod_store_sqlite::FILE_NAME);
        let held = format!("no sole lease stood on {} or its log", main.display());
        let refusal = format!("stores: {}: {held}", main.display());
        assert_eq!(
            err,
            format!("tod status: the stores did not open: {refusal}\n")
        );
        let ended = file.kill();
        assert_eq!(ended.status.signal(), Some(9), "{ended:?}");
        let behind = command("status", &data);
        succeeded(&behind, "behind the holder's kill");
        assert!(behind.stderr.is_empty(), "{behind:?}");
        case.finish();
    }

    #[test]
    fn a_word_beside_a_process_that_holds_a_stores_file_names_the_file_and_the_cause() {
        if reran_alone(
            "a_word_beside_a_process_that_holds_a_stores_file_names_the_file_and_the_cause",
        ) {
            return;
        }

        let case = Case::new("serve-own-file-cause");
        let data = case.layout().data().to_path_buf();
        let mut first = holder(&case, "hold");
        first.line(OUT, "@waiting");
        let killed = first.kill();
        assert_eq!(killed.status.signal(), Some(9), "{killed:?}");
        let log = format!("{}-wal", tod_store_sqlite::FILE_NAME);
        let log = std::fs::metadata(data.join("records").join(log));
        let length = log.expect("the record store's log").len();
        assert!(length > 0, "the killed holder leaves bytes in the log");
        let mut file = holder(&case, "file");
        file.line(OUT, "@opened");
        let beside = command("pause", &data);
        assert_eq!(beside.status.code(), Some(1), "{beside:?}");
        assert!(beside.stdout.is_empty(), "{beside:?}");
        let main = data.join("records").join(tod_store_sqlite::FILE_NAME);
        let held = format!("no sole lease stood on {} or its log", main.display());
        assert_eq!(
            String::from_utf8_lossy(&beside.stderr),
            format!("tod pause: the stores did not open: {held}\n")
        );
        let ended = file.kill();
        assert_eq!(ended.status.signal(), Some(9), "{ended:?}");
        let log = format!("{}-wal", tod_store_sqlite::FILE_NAME);
        let log = std::fs::metadata(data.join("records").join(log));
        let length = log.expect("the record store's log").len();
        assert!(length > 0, "the log holds bytes ahead of the second pause");
        let behind = command("pause", &data);
        succeeded(&behind, "the pause behind the holder's kill");
        assert!(behind.stderr.is_empty(), "{behind:?}");
        case.finish();

        let case = Case::new("serve-link-restoring");
        let layout = case.layout();
        assert_eq!(start(&case), 0);
        let data = layout.data().to_path_buf();
        let alias = case.root().join("alias");
        std::os::unix::fs::symlink(&data, &alias).expect("a link to data");
        let mark = layout.tod().join("restoring");
        let words = ["status", "pause", "resume", "cancel"];
        for held in [true, false] {
            let _lease = held.then(|| stores::lock(&data).expect("the case's lease"));
            std::fs::write(&mark, "").expect("the mark as a regular file");
            let (ran, events) = watched(&case, &[layout.tod()], || {
                words.map(|word| command(word, &alias))
            });
            for (word, ran) in words.iter().zip(&ran) {
                assert_eq!(ran.status.code(), Some(1), "held={held}, {word}: {ran:?}");
                assert!(ran.stdout.is_empty(), "held={held}, {word}: {ran:?}");
                let err = String::from_utf8_lossy(&ran.stderr);
                assert_eq!(err, format!("tod {word}: the stores did not open\n"));
            }
            assert_eq!(events, Vec::new(), "held={held}: no word opens an entry");
            std::fs::remove_file(&mark).expect("the mark is removed");
            if held {
                refused(&command("status", &alias), "status");
            }
        }
        case.finish();
    }

    #[test]
    fn a_first_start_holds_the_lease_behind_its_rename_and_behind_its_staging_directory_s_making() {
        if reran_alone(
            "a_first_start_holds_the_lease_behind_its_rename_and_behind_its_staging_directory_s_making",
        ) {
            return;
        }

        let case = Case::new("serve-own-renamed");
        let data = case.layout().data().to_path_buf();
        let mut first = holder(&case, "hold renamed");
        first.line(OUT, "@held renamed");
        refused(&command("status", &data), "status");
        released(first);
        assert_eq!(support::status(&case.layout()), support::healthy());
        succeeded(&command("status", &data), "behind the start's end");
        case.finish();
        let case = Case::new("serve-own-staging");
        let mut first = holder(&case, "hold staging");
        first.line(OUT, "@held staging");
        let staging = staging(&case);
        refused(&command("status", &staging), "status");
        released(first);
        succeeded(
            &command("status", case.layout().data()),
            "behind the start's end",
        );
        case.finish();
    }

    #[test]
    fn a_second_first_start_beside_a_first_start_that_builds_writes_nothing() {
        if reran_alone("a_second_first_start_beside_a_first_start_that_builds_writes_nothing") {
            return;
        }

        let case = Case::new("serve-own-two-first");
        let layout = case.layout();
        let mut first = holder(&case, "hold staging");
        first.line(OUT, "@held staging");
        staging(&case);
        let health = std::fs::read(layout.health()).expect("the first start's health file");
        let listed = support::listing(layout.tod());
        let tod = [layout.tod().to_path_buf()];
        let end = case.root().join("watch-end");
        let (second, events) = watch::during(&end, &tod, watch::USES | watch::NAMES, || {
            second_start(&case, layout.health())
        });
        second_refused(&second);
        assert_eq!(
            events,
            watch::looked(layout.tod()),
            "the second start's lock of var/tod alone"
        );
        assert_eq!(
            std::fs::read(layout.health()).expect("the first start's health file"),
            health
        );
        assert_eq!(
            support::listing(layout.tod()),
            listed,
            "no second staging directory and no data"
        );
        released(first);
        assert_eq!(support::status(&layout), support::healthy());
        case.finish();
    }

    #[test]
    fn a_second_start_leaves_the_temporary_health_file_of_a_first_start_in_place() {
        if reran_alone("a_second_start_leaves_the_temporary_health_file_of_a_first_start_in_place")
        {
            return;
        }

        let case = Case::new("serve-own-temporary");
        let layout = case.layout();
        let mut first = holder(&case, "hold written");
        first.line(OUT, "@held written");
        let written = std::fs::read(layout.health_new()).expect("the first start's temporary file");
        let listed = support::listing(layout.tod());
        let tod = [layout.tod().to_path_buf()];
        let end = case.root().join("watch-end");
        let (second, events) = watch::during(&end, &tod, watch::USES | watch::NAMES, || {
            second_start(&case, layout.health_new())
        });
        second_refused(&second);
        assert_eq!(
            events,
            watch::looked(layout.tod()),
            "the second start's lock of var/tod alone"
        );
        assert_eq!(
            std::fs::read(layout.health_new()).expect("the first start's temporary file"),
            written
        );
        assert_eq!(
            support::listing(layout.tod()),
            listed,
            "the temporary file keeps its name and its inode"
        );
        released(first);
        assert_eq!(support::status(&layout), support::healthy());
        case.finish();
    }

    #[test]
    fn a_start_beside_a_held_data_directory_ends_unhealthy_with_stores_and_opens_no_store() {
        if reran_alone(
            "a_start_beside_a_held_data_directory_ends_unhealthy_with_stores_and_opens_no_store",
        ) {
            return;
        }

        let case = Case::new("serve-own-held-data");
        let layout = case.layout();
        assert_eq!(start(&case), 0);
        let lease = stores::lock(layout.data()).expect("the case's lease");
        let beside_the_health_file = || {
            let mut listed = support::listing(layout.tod());
            listed.retain(|(name, _)| name != tod::serve::layout::HEALTH);
            listed
        };
        let listed = beside_the_health_file();
        let (tod, end) = ([layout.tod().to_path_buf()], case.root().join("watch-end"));
        let ((beside, events), named) = watch::during(&end, &tod, watch::NAMES, || {
            watched(&case, &[], || {
                let mut child = holder(&case, "hold published");
                child.line(OUT, "@published");
                let live = support::health(&layout);
                assert_eq!(live["status"], "starting");
                assert_eq!(live["pid"], child.id());
                assert!(live["reason"].is_null(), "{live}");
                child.close_input();
                child.ended()
            })
        });
        assert_eq!(beside.status.code(), Some(1), "{beside:?}");
        assert_eq!(
            String::from_utf8_lossy(&beside.stderr),
            format!(
                "tod serve: stores: {}: another process holds the lease\n",
                layout.data().display()
            ),
            "{beside:?}"
        );
        let out = String::from_utf8_lossy(&beside.stdout);
        let written: Vec<&str> = out
            .lines()
            .filter_map(|line| line.find("@written ").map(|at| &line[at..]))
            .collect();
        assert_eq!(written, ["@written starting", "@written unhealthy"]);
        let (status, reason) = support::status(&layout);
        assert_eq!(
            (status.as_str(), reason.as_str()),
            ("unhealthy", Some("stores"))
        );
        assert_eq!(
            events,
            watch::looked(layout.data()),
            "the lease's look alone"
        );
        assert_eq!(
            beside_the_health_file(),
            listed,
            "the refused start leaves no entry beside data and the health file"
        );
        let health = [tod::serve::layout::HEALTH, tod::serve::layout::HEALTH_NEW];
        assert!(
            named
                .iter()
                .all(|(_, _, name)| health.contains(&name.as_str())),
            "the refused start makes and removes no entry of var/tod but the health file's: {named:?}"
        );
        drop(lease);
        assert_eq!(start(&case), 0);
        assert_eq!(support::status(&layout), support::healthy());
        case.finish();
    }

    #[test]
    fn a_start_refused_at_either_lock_ends_ahead_of_its_bind_of_a_taken_port() {
        if reran_alone("a_start_refused_at_either_lock_ends_ahead_of_its_bind_of_a_taken_port") {
            return;
        }

        let case = Case::new("serve-own-taken-port");
        let layout = case.layout();
        let taken = std::net::TcpListener::bind("127.0.0.1:0").expect("a port on loopback");
        let port = taken.local_addr().expect("the port").port().to_string();
        let words = line_with("--port", &port);
        let mut holder = holder(&case, "hold");
        holder.line(OUT, "@waiting");
        second_refused(&support::spawn("child", CHILD, case.root(), &words));
        released(holder);
        let lease = stores::lock(layout.data()).expect("the case's lease");
        let beside = support::spawn("child", "ready", case.root(), &words);
        assert_eq!(beside.status.code(), Some(1), "{beside:?}");
        assert_eq!(support::status(&layout), support::unhealthy("stores"));
        drop(lease);
        let control = support::spawn("child", "ready", case.root(), &words);
        assert_eq!(control.status.code(), Some(1), "{control:?}");
        assert_eq!(
            support::status(&layout),
            support::unhealthy("listener"),
            "the control: a start that reaches its bind meets the taken port"
        );
        case.finish();
    }

    #[test]
    fn a_command_held_inside_its_run_keeps_the_lease_to_its_end() {
        if reran_alone("a_command_held_inside_its_run_keeps_the_lease_to_its_end") {
            return;
        }

        let case = Case::new("serve-own-held-command");
        let (layout, clock) = (case.layout(), StoreClock::at(START));
        assert_eq!(start(&case), 0);
        let data = layout.data().to_path_buf();
        let records = support::open_records(&layout, &clock);
        let (reader, writer) = std::io::pipe().expect("a pipe");
        let filled = support::fill(&writer);
        let mut pause = Command::new(env!("CARGO_BIN_EXE_tod"));
        pause
            .arg("pause")
            .arg(&data)
            .stdin(Stdio::null())
            .stdout(writer)
            .stderr(Stdio::piped());
        let mut pause = Child::start(pause, "pause");
        pause.until("the pause's commit", || paused(&records));
        drop(records);
        refused(&command("status", &data), "status");
        let (pause_run, events) = watched(&case, &[], || {
            pause.attach(OUT, reader, filled + support::CAPTURE);
            pause.ended()
        });
        succeeded(&pause_run, "the held pause");
        let lease = last_close(&events, &data, "");
        let records = last_close(&events, &data.join("records"), tod_store_sqlite::FILE_NAME);
        let blob = last_close(
            &events,
            &data.join("blobs"),
            &format!("{}.db", ScopeId::STORE),
        );
        assert!(
            records < lease && blob < lease,
            "the pause's databases close ahead of its lease: {events:?}"
        );
        let out = String::from_utf8(pause_run.stdout).expect("UTF-8");
        let line = out.trim_start_matches('\n');
        assert_eq!(
            out.len() - line.len(),
            filled,
            "the filled bytes come first"
        );
        assert!(
            line.starts_with("status at_ms=") && line.contains(" paused=yes "),
            "{line}"
        );
        case.finish();
    }

    #[test]
    fn a_command_meets_the_lease_of_its_own_root_alone() {
        if reran_alone("a_command_meets_the_lease_of_its_own_root_alone") {
            return;
        }

        let case = Case::new("serve-own-root");
        let layout = case.layout();
        assert_eq!(start(&case), 0);
        let data = layout.data().to_path_buf();
        let alias = case.root().join("alias");
        std::os::unix::fs::symlink(&data, &alias).expect("a link to data");
        let lease = stores::lock(&data).expect("the case's lease");
        refused(&command("status", &data), "status");
        let (via, events) = watched(&case, &[], || command("status", &alias));
        refused(&via, "status");
        assert_eq!(
            events,
            watch::looked(&data),
            "through a link: the lease's look alone"
        );
        drop(lease);
        let linked = command("status", &alias);
        assert_eq!(linked.status.code(), Some(1), "{linked:?}");
        let err = String::from_utf8_lossy(&linked.stderr);
        assert_eq!(
            err,
            "tod status: the stores did not open: the root: not a directory\n"
        );
        assert!(linked.stdout.is_empty(), "{linked:?}");
        let lock = stores::lock(layout.tod()).expect("the lock of var/tod");
        succeeded(
            &command("status", &data),
            "beside the lock of var/tod alone",
        );
        drop(lock);
        let mode = |bits: u32| {
            let mode = std::os::unix::fs::PermissionsExt::from_mode(bits);
            std::fs::set_permissions(&data, mode).expect("the mode of data");
        };
        mode(0o300);
        let denied = std::fs::File::open(&data).map(drop);
        let denied = denied.map_err(|error| error.kind());
        if denied == Err(std::io::ErrorKind::PermissionDenied) {
            let unread = command("status", &data);
            mode(0o700);
            assert_eq!(unread.status.code(), Some(1), "{unread:?}");
            let err = String::from_utf8_lossy(&unread.stderr);
            assert_eq!(
                err,
                "tod status: the stores did not open: the root: permission denied\n"
            );
            assert!(unread.stdout.is_empty(), "{unread:?}");
        } else {
            mode(0o700);
            assert_eq!(denied, Ok(()), "the case's own open of data at mode 0300");
            support::waived(
                "data-mode-0300",
                "a_command_meets_the_lease_of_its_own_root_alone: this process opens a directory of mode 0300",
            );
        }
        let absent = command("status", &case.root().join("absent"));
        assert_eq!(absent.status.code(), Some(1), "{absent:?}");
        let err = String::from_utf8_lossy(&absent.stderr);
        assert_eq!(
            err,
            "tod status: the stores did not open: the root: entity not found\n"
        );
        assert!(absent.stdout.is_empty(), "{absent:?}");
        case.finish();
    }

    #[test]
    fn a_word_beside_the_entry_restoring_ends_at_status_1_and_opens_nothing() {
        if reran_alone("a_word_beside_the_entry_restoring_ends_at_status_1_and_opens_nothing") {
            return;
        }

        let case = Case::new("serve-own-restoring");
        let layout = case.layout();
        assert_eq!(start(&case), 0);
        let data = layout.data().to_path_buf();
        let mark = layout.tod().join("restoring");
        std::fs::write(&mark, "").expect("the mark as a regular file");
        let words = ["status", "pause", "resume", "cancel"];
        let (ran, events) = watched(&case, &[layout.tod()], || {
            words.map(|word| command(word, &data))
        });
        for (word, ran) in words.iter().zip(&ran) {
            assert_eq!(ran.status.code(), Some(1), "{word}: {ran:?}");
            assert!(ran.stdout.is_empty(), "{word}: {ran:?}");
            let err = String::from_utf8_lossy(&ran.stderr);
            assert_eq!(err, format!("tod {word}: the stores did not open\n"));
        }
        assert_eq!(events, Vec::new(), "no word opens or changes an entry");
        std::fs::remove_file(&mark).expect("the mark is removed");
        succeeded(
            &command("status", &data),
            "the status behind the mark's removal",
        );
        case.finish();
    }

    fn twice(main: &str) -> bool {
        let Some((_, body)) = main.split_once("fn leased(") else {
            return false;
        };
        let body: Vec<&str> = body.lines().take_while(|line| *line != "}").collect();
        let at = |call: &str| -> Vec<usize> {
            (0..body.len())
                .filter(|at| body[*at].contains(call))
                .collect()
        };
        let marks = at("tod::serve::setup::restoring(root)");
        let (locks, opens) = (at("stores::lock(root)"), at("stores::open_as_found(root)"));
        matches!(
            (&marks[..], &locks[..], &opens[..]),
            ([2, second], [lock], [open]) if lock < second && second < open
        )
    }

    #[test]
    fn leased_reads_the_mark_first_and_again_between_the_lease_and_the_stores_by_its_source() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("main.rs");
        let main = std::fs::read_to_string(path).expect("src/main.rs");
        let (_, body) = main.split_once("fn leased(").expect("the function leased");
        let (body, _) = body.split_once("\n}").expect("the end of leased");
        assert!(!body.contains("stores::open(root)"), "a raising open");
        assert!(!body.contains("stores::open_on("), "a raising open_on");
        assert!(twice(&main), "the order of the lines of leased");
        let read = "    if tod::serve::setup::restoring(root).is_some() {\n        return Err(Unopened::Failed(None));\n    }\n";
        let second = main.rfind(read).expect("the second read");
        let removed = format!("{}{}", &main[..second], &main[second + read.len()..]);
        assert!(!twice(&removed), "the second read removed");
        let open = "    let stores = stores::open_as_found(root).map_err(|error| Unopened::Failed(Some(error)))?;\n";
        let behind = removed.replacen(open, &format!("{open}{read}"), 1);
        assert!(!twice(&behind), "the second read behind the open");
        let lock = "    let lease = stores::lock(root)";
        let ahead = removed.replacen(lock, &format!("{read}{lock}"), 1);
        assert!(!twice(&ahead), "the second read ahead of the lease");
        let elsewhere = format!("{removed}\nfn other(root: &Path) {{\n{read}}}\n");
        assert!(!twice(&elsewhere), "a read outside leased");
    }

    fn compared(source: &str, head: &str, calls: [&str; 3]) -> bool {
        let Some((_, body)) = source.split_once(head) else {
            return false;
        };
        let Some((body, _)) = body.split_once("\n}") else {
            return false;
        };
        let [ahead, checks, opens] = calls.map(|call| {
            body.match_indices(call)
                .map(|(at, _)| at)
                .collect::<Vec<_>>()
        });
        matches!(
            (ahead.last(), &checks[..], &opens[..]),
            (Some(ahead), [check], [open]) if ahead < check && check < open
        )
    }

    #[test]
    fn a_word_and_a_start_compare_the_lease_with_the_root_ahead_of_the_stores_by_their_sources() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let main = std::fs::read_to_string(src.join("main.rs")).expect("src/main.rs");
        let setup = src.join("serve").join("setup.rs");
        let setup = std::fs::read_to_string(setup).expect("src/serve/setup.rs");
        let guard = "if !lease.stands(root) {\n        return Err(Unopened::Failed(None));\n    }";
        let word = [
            "tod::serve::setup::restoring(root)",
            guard,
            "stores::open_as_found(root)",
        ];
        let discarded = main.replace(guard, "let _ = lease.stands(root);");
        assert!(
            !compared(&discarded, "fn leased(", word),
            "a discarded lease check"
        );
        let start = [
            "stores::lock_within(data, LEASE_TRIES, pause)",
            "lease.holds(data)",
            "open(layout, store_clock, lease, fns)",
        ];
        let rows = [
            (&main, "fn leased(", word),
            (&setup, "fn set_up_held(", start),
        ];
        for (source, head, calls) in rows {
            let [_, check, open] = calls;
            assert!(compared(source, head, calls), "{head} as it stands");
            let removed = source.replacen(check, "Ok(true)", 1);
            assert!(!compared(&removed, head, calls), "{head} without the check");
            let swapped = source.replace(check, "\0").replace(open, check);
            let swapped = swapped.replace('\0', open);
            assert!(
                !compared(&swapped, head, calls),
                "{head} with the check behind the open"
            );
        }
        let answers = "            match lease.holds(data) {\n                Ok(true) => lease,\n                Ok(false) => {\n                    let found = \"a directory other than the one the lease holds\";\n                    return Err(Refusal::new(Reason::Stores, data.display(), found));\n                }\n                Err(error) => return Err(Refusal::new(Reason::Stores, data.display(), error)),\n            }\n";
        let stand = setup.matches(answers).count();
        assert_eq!(stand, 1, "a start's three answers to the check");
    }

    #[test]
    fn a_command_whose_stores_do_not_open_releases_the_lease_ahead_of_its_line() {
        if reran_alone("a_command_whose_stores_do_not_open_releases_the_lease_ahead_of_its_line") {
            return;
        }

        let case = Case::new("serve-own-failed-open");
        let root = case.root().join("no-stores");
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&root)
            .expect("a directory with no stores");
        let err = case.root().join("err");
        let mut options = std::fs::OpenOptions::new();
        options.read(true).write(true).create_new(true);
        let file = options.open(&err).expect("the command's standard error");
        let mut kept = file.try_clone().expect("a handle of the case on that file");
        let mut status = Command::new(env!("CARGO_BIN_EXE_tod"));
        status.arg("status").arg(&root).stdin(Stdio::null());
        status.stdout(Stdio::piped()).stderr(file);
        let paths = [root.clone(), err.clone()];
        let end = case.root().join("watch-end");
        let (ran, events) = watch::during(&end, &paths, watch::USES, || {
            Child::start(status, "status").ended()
        });
        assert_eq!(ran.status.code(), Some(1), "{ran:?}");
        assert!(ran.stdout.is_empty(), "{ran:?}");
        let expected = "tod status: the stores did not open: the blob store's adapter refused the store: NotDirectory\n";
        let mut line = String::new();
        std::io::Seek::rewind(&mut kept).expect("the handle rewinds");
        let bound = u64::try_from(expected.len() + 1).expect("a small bound");
        std::io::Read::read_to_string(&mut std::io::Read::take(&kept, bound), &mut line)
            .expect("the command's line");
        assert_eq!(line, expected);
        assert_eq!(
            line,
            "tod status: the stores did not open: the blob store's adapter refused the store: NotDirectory\n"
        );
        let close = watch::looked(&root).pop().expect("the lease's close");
        let closes: Vec<usize> = (0..events.len())
            .filter(|at| events[*at] == close)
            .collect();
        let written = events
            .iter()
            .position(|(path, mask, _)| *path == err && mask & watch::MODIFY != 0);
        assert!(
            matches!((&closes[..], written), ([released], Some(written)) if *released < written),
            "the root's one close comes ahead of the line's write: {events:?}"
        );
        case.finish();
    }

    #[test]
    fn the_wired_value_closes_its_stores_then_the_lease_then_the_service_s_lock() {
        if reran_alone("the_wired_value_closes_its_stores_then_the_lease_then_the_service_s_lock") {
            return;
        }

        let case = Case::new("serve-own-drop-order");
        let wired = support::wired(&case, &StoreClock::at(START));
        let layout = case.layout();
        let (tod, data) = (layout.tod(), layout.data());
        let scope = support::registered(&*wired.opened.records);
        let ((), events) = watched(&case, &[tod], || drop(wired));
        closed_in_order(&events, tod, data, scope);
        case.finish();
    }

    fn last_close(events: &[Event], dir: &Path, file: &str) -> usize {
        let closes = watch::CLOSE_WRITE | watch::CLOSE_NOWRITE;
        events
            .iter()
            .rposition(|(path, mask, name)| path == dir && name == file && mask & closes != 0)
            .unwrap_or_else(|| panic!("no close for {} in {events:?}", dir.join(file).display()))
    }

    /// The final close events for `data` and `tod` mark release of the lease and the service lock, respectively.
    fn closed_in_order(events: &[Event], tod: &Path, data: &Path, scope: ScopeId) {
        let closes = watch::CLOSE_WRITE | watch::CLOSE_NOWRITE;
        let lease = last_close(events, data, "");
        let lock = last_close(events, tod, "");
        let parts = ["records", "blobs", "spool"].map(|part| data.join(part));
        let handles = [
            last_close(events, data, "sink.jsonl"),
            last_close(events, &parts[0], tod_store_sqlite::FILE_NAME),
            last_close(events, &parts[1], &format!("{scope}.db")),
            last_close(events, &parts[2], tod_intake_spool::FILE_NAME),
        ];
        assert!(
            handles.into_iter().all(|at| at < lease)
                && lease < lock
                && !events[lease..]
                    .iter()
                    .any(|(path, mask, _)| parts.contains(path) && mask & closes != 0),
            "the sink and the stores close, then the lease, then the service's lock: {events:?}"
        );
    }

    #[test]
    fn a_held_word_reads_the_fronts_three_names_and_forwards_for_its_own_root_alone() {
        if reran_alone(
            "a_held_word_reads_the_fronts_three_names_and_forwards_for_its_own_root_alone",
        ) {
            return;
        }

        let (case, other) = (
            Case::new("serve-front-names"),
            Case::new("serve-front-other"),
        );
        let data = case.layout().data().to_path_buf();
        let mut holder = holder(&case, "hold");
        holder.line(OUT, "@waiting");
        let mut queue = queue(&case, &[]);
        let names = |root: &Path, address: &str| {
            let root = root.as_os_str().to_owned();
            [
                ("TOD_FRONT_FOR", root),
                ("TOD_FRONT", address.into()),
                ("TOD_FRONT_REGION", "test-1".into()),
            ]
        };
        let rows = [
            names(other.root(), "https://front.invalid/stage"),
            names(&data, "http://front.invalid/stage"),
        ];
        for names in &rows {
            for word in ["status", "pause", "resume", "cancel"] {
                let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
                command.arg(word).arg(&data).stdin(Stdio::null());
                if word == "cancel" {
                    command.arg(TASK);
                }
                command.envs(names.iter().map(|(name, value)| (name, value)));
                let ran = support::ran(command, word);
                let events = queue.drain();
                refused(&ran, word);
                assert_eq!(
                    events,
                    watch::looked(&data),
                    "{word}: the lease's look alone"
                );
            }
        }
        released(holder);
        other.finish();
        case.finish();
    }

    #[test]
    fn the_held_arm_is_one_call_and_hands_the_three_names_in_their_order() {
        if reran_alone("the_held_arm_is_one_call_and_hands_the_three_names_in_their_order") {
            return;
        }

        let main = include_str!("../src/main.rs");
        assert!(
            guarded(main),
            "the held arm and held stand as the guard reads them"
        );
        let (first, second) = ("std::env::var_os(\"TOD_FRONT_FOR\"),", "front,");
        let refused = [
            main.replace(
                "Err(Unopened::Held) => held(&command, &mut out, &mut err),",
                "Err(Unopened::Held) => { let _ = held(&command, &mut out, &mut err); leased(&command).err().map_or(Exit::Held, |_| Exit::Held) }",
            ),
            main.replace(&format!("{first} {second}"), &format!("{second} {first}")),
            main.replace("forward::held(command, values,", "forward::held(command, [values[1].clone(), values[0].clone(), values[2].clone()],"),
        ];
        for planted in &refused {
            assert_ne!(planted, main, "the plant changes the source");
            assert!(!guarded(planted), "{planted}");
        }
    }

    fn guarded(main: &str) -> bool {
        let kept: String = main.split_whitespace().collect();
        let arm = "Err(Unopened::Held)=>held(&command,&mutout,&muterr),Err(Unopened::Refused(refusal))=>{";
        let body = "fnfront()->[Option<OsString>;2]{[std::env::var_os(\"TOD_FRONT\"),std::env::var_os(\"TOD_FRONT_REGION\"),]}fnheld(command:&Command,out:&mutdynWrite,err:&mutdynWrite)->Exit{let[front,region]=front();letvalues=[std::env::var_os(\"TOD_FRONT_FOR\"),front,region];forward::held(command,values,Client::system(),out,err)}";
        kept.matches(arm).count() == 1
            && kept.matches(body).count() == 1
            && kept.matches("held(").count() == 3
    }
}

mod the_status_judges_a_root_as_a_start_does {
    use super::*;
    use std::fs::{self, Permissions};
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::process::{Command, Stdio};
    use support::Ran;
    use tod::serve::health::{Reason, Refusal};
    use tod_core::ports::record_store::{Expect, Record, RecordKind, RecordStore, Transaction};
    use tod_core::records::{
        CancelRule, CompartmentId, CorrelationId, Key, Position, ScopeId, Serves, SourceCursor,
        SourceId, Task, TaskId, TaskState, Timestamp, Trigger, Wait,
    };

    const FAILED: &str = "tod status: the stores did not open: ";
    const OWN: u64 = tod_core::records::FORM_LEVEL.get();
    const INDEX: &str = "the main file and its log are not of one life (index): a page that the index counts as \
                         copied does not stand in the main file as its frame in the log holds it; the volume lost \
                         writes, or the files were put back from copies of two ages; lay the whole directory of \
                         one copy";
    const TAIL: &str = "the main file and its log are not of one life (tail): the main file does not hold the \
                        pages that the last whole pass of this log wrote, and events handled ahead of that pass \
                        may be absent from this volume; the volume lost writes, or the files were put back from \
                        copies of two ages; lay the whole directory of one copy";

    pub(super) fn word(word: &str, root: &Path, task: Option<&str>) -> Ran {
        let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
        command.arg(word).arg(root).args(task).stdin(Stdio::null());
        support::ran(command, word)
    }

    fn status(case: &Case) -> Ran {
        word("status", case.layout().data(), None)
    }

    fn refused(case: &Case, reason: &str) -> String {
        let word = status(case);
        assert_eq!(word.status.code(), Some(1), "{word:?}");
        assert!(word.stdout.is_empty(), "{word:?}");
        let err = stderr(&word);
        let text = err
            .strip_prefix(FAILED)
            .and_then(|text| text.strip_suffix('\n'));
        let text = text.unwrap_or_else(|| panic!("the word's line: {err:?}"));
        assert!(!text.contains('\n'), "one line: {err:?}");
        assert_eq!(start(case), 1, "{text}");
        let unhealthy = support::unhealthy(reason);
        assert_eq!(support::status(&case.layout()), unhealthy, "{text}");
        let child = support::spawn("child", CHILD, case.root(), &LINE);
        assert_eq!(stderr(&child), format!("tod serve: {text}\n"), "{child:?}");
        text.to_owned()
    }

    fn compartment(case: &Case) -> std::path::PathBuf {
        let records = support::open_records(&case.layout(), &StoreClock::at(START));
        let compartment = CompartmentId::of(support::registered(&records));
        let bytes = compartment.scope().to_bytes();
        let hex = support::hex(&bytes);
        case.layout().data().join("blobs").join(format!("{hex}.db"))
    }

    fn mode(path: &Path, bits: u32) {
        fs::set_permissions(path, Permissions::from_mode(bits)).expect("a mode");
    }

    #[test]
    fn tod_status_refuses_each_state_of_a_part_that_the_next_start_refuses() {
        let case = Case::new("status-judged-parts");
        assert_eq!(start(&case), 0);
        let data = case.layout().data().to_path_buf();
        let main = data.join("spool").join(tod_intake_spool::FILE_NAME);
        let (sink, file) = (data.join("sink.jsonl"), compartment(&case));
        let described = |names: &str| {
            let found = fs::symlink_metadata(&main).expect("the spool's file");
            let (bits, uid) = (found.mode() & 0o7777, found.uid());
            let main = main.display();
            format!("spool: {main}: a file, mode {bits:04o}, user {uid}, {names}")
        };
        let second = data.join("spool").join("second");
        fs::hard_link(&main, &second).expect("a second name of the spool's file");
        assert_eq!(refused(&case, "spool"), described("2 names"));
        fs::remove_file(&second).expect("the second name goes");
        mode(&main, 0o400);
        assert_eq!(refused(&case, "spool"), described("1 name"));
        mode(&main, 0o600);
        mode(&sink, 0o400);
        refused(&case, "sink");
        for name in ["pause", "resume"] {
            let ran = word(name, &data, None);
            let out = String::from_utf8_lossy(&ran.stdout);
            assert_eq!(ran.status.code(), Some(0), "{name}: {ran:?}");
            assert!(
                out.starts_with("status at_ms="),
                "{name}: through stores::open: {out}"
            );
        }
        let task = "0123456789abcdef0123456789abcdef";
        let cancel = word("cancel", &data, Some(task));
        assert_eq!(cancel.status.code(), Some(1), "{cancel:?}");
        assert!(cancel.stdout.is_empty(), "{cancel:?}");
        let line = format!("tod cancel: {task}: no task stands at the id\n");
        assert_eq!(stderr(&cancel), line, "cancel: through stores::open");
        mode(&sink, 0o600);
        mode(&file, 0o400);
        refused(&case, "stores");
        mode(&file, 0o600);
        let word = status(&case);
        assert_eq!(word.status.code(), Some(0), "{word:?}");
        case.finish();
    }

    #[test]
    fn tod_status_refuses_a_root_whose_registration_a_start_refuses() {
        let case = Case::new("status-judged-registration");
        assert_eq!(start(&case), 0);
        let records = support::open_records(&case.layout(), &StoreClock::at(START));
        let scope = support::registered(&records);
        let name = SourceId::new("second").expect("a source's name");
        let at = records.now().expect("the store's time");
        let cursor = SourceCursor::new(name, 60_000, scope, CompartmentId::of(scope), at);
        let put = Transaction::new().put(Record::SourceCursor(cursor), Expect::Absent);
        records.commit(put).expect("a second source cursor");
        drop(records);
        let word = status(&case);
        let records = case.layout().data().join("records");
        let found = "the store holds another count of source cursors than one";
        let line = format!("{FAILED}stores: {}: {found}\n", records.display());
        assert_eq!((word.status.code(), stderr(&word)), (Some(1), line));
        assert!(word.stdout.is_empty(), "{word:?}");
        case.finish();
    }

    #[test]
    fn tod_status_on_a_store_that_is_no_service_root_raises_each_source_beside_triage() {
        let case = Case::new("status-plain-triage");
        let root = case.root().join("plain");
        let made = tod::stores::create(&root).expect("both stores are made");
        let at = Timestamp::from_millis(START);
        let scope = ScopeId::mint(at, 1).expect("a scope's id");
        for name in ["intake", "triage"] {
            let name = SourceId::new(name).expect("a source's name");
            let cursor = SourceCursor::new(name, 60_000, scope, CompartmentId::of(scope), at);
            let put = Transaction::new().put(Record::SourceCursor(cursor), Expect::Absent);
            made.records.commit(put).expect("a source cursor");
        }
        drop(made);
        let ran = word("status", &root, None);
        assert_eq!((ran.status.code(), stderr(&ran)), (Some(0), String::new()));
        let out = String::from_utf8_lossy(&ran.stdout);
        let alerts: Vec<&str> = out
            .lines()
            .filter(|line| line.starts_with("alert "))
            .collect();
        let onset = START + 60_000;
        let stale = ["intake", "triage"]
            .map(|name| format!("alert kind=stale subject={name} onset_ms={onset} recorded=yes"));
        assert_eq!(alerts, stale, "{out}");
        case.finish();
    }

    #[test]
    fn tod_status_over_a_newer_record_store_prints_both_numbers_in_the_refusals_form() {
        let case = Case::new("status-judged-newer");
        assert_eq!(start(&case), 0);
        let data = case.layout().data().to_path_buf();
        let file = data.join("records").join(tod_store_sqlite::FILE_NAME);
        let set = |statement: &str| {
            let connection = rusqlite::Connection::open(&file).expect("the store file");
            connection
                .execute_batch(statement)
                .expect("the planted number");
        };
        let rows = [
            (
                "UPDATE meta SET form_level = 4",
                "form level",
                (4, 3),
                "UPDATE meta SET form_level = 3",
            ),
            (
                "PRAGMA user_version = 5",
                "layout",
                (5, 4),
                "PRAGMA user_version = 4",
            ),
        ];
        for (plant, number, (new, own), undo) in rows {
            set(plant);
            let clause = format!(
                "the record store's {number} {new} is newer than this binary's {number} {own}"
            );
            let text = format!("stores: {}: {clause}", data.display());
            let word = status(&case);
            assert_eq!(
                (word.status.code(), stderr(&word)),
                (Some(1), format!("{FAILED}{text}\n"))
            );
            assert!(word.stdout.is_empty(), "{word:?}");
            let child = support::spawn("child", CHILD, case.root(), &LINE);
            assert_eq!(stderr(&child), format!("tod serve: {text}\n"), "{child:?}");
            set(undo);
        }
        case.finish();
    }

    fn lines(case: &Case) -> (String, String) {
        let word = status(case);
        assert_eq!(word.status.code(), Some(0), "{word:?}");
        let out = String::from_utf8_lossy(&word.stdout).into_owned();
        let lines: Vec<&str> = out.lines().collect();
        let at = |head: &str| {
            let found: Vec<usize> = (0..lines.len())
                .filter(|at| lines[*at].starts_with(head))
                .collect();
            let [at] = found[..] else {
                panic!("one line opens with {head:?}: {out}")
            };
            at
        };
        let (spool, store, service) = (at("spool "), at("store "), at("service "));
        assert_eq!((spool + 1, store + 1), (store, service), "{out}");
        (lines[spool].to_owned(), lines[store].to_owned())
    }

    pub(super) fn at_the_ceiling(case: &Case, ceiling: i64) {
        let connection = support::spool_file(&case.layout());
        connection
            .execute("DELETE FROM delivery", [])
            .expect("the deliveries go");
        let name = support::source();
        let statement = "UPDATE source SET last = ?2, acked = ?2 WHERE name = ?1";
        let set = connection.execute(
            statement,
            rusqlite::params![name.as_str().as_bytes(), ceiling],
        );
        assert_eq!(
            set.expect("the source's row"),
            1,
            "the source's row at its ceiling"
        );
        drop(connection);
        let records = support::open_records(&case.layout(), &StoreClock::at(START));
        let row = records
            .get(&Key::SourceCursor(name))
            .expect("a read")
            .expect("the cursor");
        let version = row.version();
        let Record::SourceCursor(mut cursor) = row.into_record() else {
            panic!("the cursor of intake");
        };
        let position = u64::try_from(ceiling).ok().and_then(Position::new);
        cursor.position = position.expect("a position");
        let put = Transaction::new().put(Record::SourceCursor(cursor), Expect::Version(version));
        records
            .commit(put)
            .expect("the stored cursor at the ceiling");
    }

    #[test]
    fn tod_status_counts_what_the_spool_holds_unread_and_tells_a_root_at_its_end_from_a_drained_one()
     {
        let case = Case::new("status-judged-spool");
        assert_eq!(start(&case), 0);
        support::append(&case.layout(), &["a", "b", "c"]);
        let line = |left: u64, unread: u64, range: &str| {
            format!(
                "spool source=intake layout=1 left={left} unread={unread} range={range} \
                 append_failure_kind=- append_failure_age_ms=-"
            )
        };
        let store = "store form_level=3 layout=4".to_owned();
        assert_eq!(lines(&case), (line(1_048_573, 3, "open"), store.clone()));
        assert_eq!(start(&case), 0);
        let drained = (line(1_048_573, 0, "open"), store.clone());
        assert_eq!(lines(&case), drained, "a drained root");
        let base = i64::try_from(START << 20).expect("the spool's base");
        at_the_ceiling(&case, base + (1 << 20));
        assert_eq!(
            lines(&case),
            (line(0, 0, "ended"), store),
            "a root at its end"
        );
        case.finish();
    }

    fn records_file(root: &Path) -> rusqlite::Connection {
        let main = root.join("records").join(tod_store_sqlite::FILE_NAME);
        rusqlite::Connection::open(main).expect("the record store's file")
    }

    fn level(root: &Path) -> u64 {
        let statement = "SELECT form_level FROM meta WHERE id = 1";
        let read = records_file(root).query_row(statement, [], |row| row.get::<_, i64>(0));
        read.expect("the meta row").cast_unsigned()
    }

    fn lower(root: &Path) {
        lower_to(root, 1);
    }

    fn lower_to(root: &Path, form_level: u64) {
        let statement = "UPDATE meta SET form_level = ?1 WHERE id = 1";
        let lowered = records_file(root).execute(statement, [form_level.cast_signed()]);
        assert_eq!(lowered.expect("one statement"), 1, "the meta row");
    }

    fn versions(root: &Path) -> Vec<(u8, i64)> {
        let connection = records_file(root);
        let mut rows = connection
            .prepare("SELECT kind, version FROM record ORDER BY kind, key")
            .expect("the rows' statement");
        let rows = rows.query_map([], |row| Ok((row.get(0)?, row.get(1)?)));
        rows.and_then(Iterator::collect).expect("the rows")
    }

    fn above_level_1(root: &Path) -> Vec<(u8, Vec<u8>, i64)> {
        let connection = records_file(root);
        let above = "SELECT kind, key, version FROM record WHERE substr(body, 1, 1) > X'01' \
                     ORDER BY kind, key";
        let mut rows = connection.prepare(above).expect("the rows' statement");
        let rows = rows.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)));
        rows.and_then(Iterator::collect).expect("the rows")
    }

    fn twins(name: &str, records: impl Fn(ScopeId) -> Vec<Record>) -> [Case; 2] {
        twins_at(1, name, records)
    }

    fn twins_at(low: u64, name: &str, records: impl Fn(ScopeId) -> Vec<Record>) -> [Case; 2] {
        [OWN, low].map(|form_level| {
            let case = Case::new(&format!("{name}-{form_level}"));
            assert_eq!(start(&case), 0);
            support::append(&case.layout(), &["a"]);
            assert_eq!(start(&case), 0);
            let store = support::open_records(&case.layout(), &StoreClock::at(START));
            for record in records(support::registered(&store)) {
                let put = Transaction::new().put(record, Expect::Absent);
                store.commit(put).expect("a record of the case");
            }
            drop(store);
            if form_level == low {
                lower_to(case.layout().data(), low);
            }
            assert_eq!(level(case.layout().data()), form_level);
            case
        })
    }

    fn ended_alike(twins: &[Case; 2], name: &str, task: Option<&str>) -> String {
        const VARIES: [&str; 2] = ["last_behind", "retired"];
        let word_shown = |word: &str| match word.split_once('=') {
            Some((key, value))
                if value != "-" && (key.ends_with("_ms") || VARIES.contains(&key)) =>
            {
                key.to_owned()
            }
            _ => word.to_owned(),
        };
        let line_shown = |line: &str| {
            let words: Vec<String> = line.split(' ').map(word_shown).collect();
            words.join(" ")
        };
        let ended = |case: &Case| {
            let ran = word(name, case.layout().data(), task);
            assert_eq!((ran.status.code(), stderr(&ran)), (Some(0), String::new()));
            let out = String::from_utf8_lossy(&ran.stdout).into_owned();
            let lines: Vec<String> = out.lines().map(line_shown).collect();
            (lines.join("\n"), versions(case.layout().data()), out)
        };
        let root = twins[1].layout().data().to_path_buf();
        let low = level(&root);
        let above = above_level_1(&root);
        assert!(!above.is_empty(), "{name}: the lowered root's event");
        let [(raised, rows, _), (lowered, found, out)] = twins.each_ref().map(ended);
        assert_eq!(above_level_1(&root), above, "{name}: the level 2 rows");
        let store = |form_level: u64| format!("\nstore form_level={form_level} layout=4\n");
        let raised = raised.replace(&store(OWN), &store(low));
        assert_eq!(lowered, raised, "{name}: the printed words");
        assert_eq!(found, rows, "{name}: the rows' versions");
        let levels = twins.each_ref().map(|case| level(case.layout().data()));
        assert_eq!(
            levels,
            [OWN, low],
            "{name}: the form levels behind the word"
        );
        out
    }

    #[test]
    fn l3_status_and_replace_spool_end_alike_and_leave_the_form_level_they_find() {
        let twins = twins("status-judged-found", |_| Vec::new());
        let data = twins[1].layout().data().to_path_buf();
        let note = (RecordKind::Note.code(), 1);
        assert!(!versions(&data).contains(&note), "ahead of the status");
        let status = ended_alike(&twins, "status", None);
        let store = "store form_level=1 layout=4";
        assert!(status.lines().any(|line| line == store), "{status}");
        assert!(versions(&data).contains(&note), "the alert's note");
        let replaced = ended_alike(&twins, "replace-spool", None);
        let head = "spool source=intake left_ahead=1048575 left_behind=1048576 ";
        assert!(replaced.starts_with(head), "{replaced}");
        twins.into_iter().for_each(Case::finish);
    }

    #[test]
    fn l4_pause_resume_and_cancel_end_alike_and_leave_the_form_level_they_find() {
        let at = Timestamp::from_millis(START);
        let id = TaskId::mint(at, 0x527).expect("a task id");
        let twins = twins("status-judged-found-words", |scope| {
            let compartment = CompartmentId::of(scope);
            let mut task = Task::new(id, Serves::Goal, scope, compartment, at);
            task.state = TaskState::Waiting;
            let wait = Wait::new(
                CorrelationId::mint(at, 0x527).expect("a correlation id"),
                id,
                Trigger::CompletionEvent,
                Timestamp::from_millis(START + 3_600_000),
                CancelRule::WithTask,
                scope,
                compartment,
                at,
            );
            vec![Record::Task(task), Record::Wait(wait)]
        });
        let data = twins[1].layout().data().to_path_buf();
        let paused = ended_alike(&twins, "pause", None);
        assert!(paused.contains(" paused=yes "), "{paused}");
        let resumed = ended_alike(&twins, "resume", None);
        assert!(resumed.contains(" paused=no "), "{resumed}");
        let id = id.to_string();
        let cancelled = ended_alike(&twins, "cancel", Some(&id));
        assert_eq!(cancelled, format!("task id={id} state=cancelled\n"));
        let wait = (RecordKind::Wait.code(), 2);
        assert!(versions(&data).contains(&wait), "the wait is put again");

        let bare = twins[1].root().join("bare");
        drop(tod::stores::create(&bare).expect("a root of two stores"));
        lower(&bare);
        let ran = word("status", &bare, None);
        assert_eq!((ran.status.code(), stderr(&ran)), (Some(0), String::new()));
        assert_eq!(level(&bare), 1, "the status of a root of two stores");
        twins.into_iter().for_each(Case::finish);
    }

    #[test]
    fn l5_a_start_raises_a_store_below_the_binary_s_form_level_and_the_status_prints_it() {
        let case = Case::new("status-judged-raised");
        assert_eq!(start(&case), 0);
        let data = case.layout().data().to_path_buf();
        lower(&data);
        assert_eq!(level(&data), 1, "ahead of the start");
        assert_eq!(start(&case), 0);
        assert_eq!(level(&data), OWN, "behind the start");
        assert_eq!(lines(&case).1, format!("store form_level={OWN} layout=4"));
        case.finish();
    }

    #[test]
    fn judge_raises_a_store_below_the_binary_s_form_level_and_leaves_a_torn_sink_its_bytes() {
        let case = Case::new("status-judged-judge");
        assert_eq!(start(&case), 0);
        let data = case.layout().data().to_path_buf();
        let sink = data.join(tod::serve::layout::SINK);
        let torn = b"{\"complete\":1}\n{\"key\":\"torn";
        fs::write(&sink, torn).expect("a torn sink");
        lower(&data);
        let clock: tod_store_sqlite::HostClock = Arc::new(tod_store_sqlite::system_clock);
        let fns = tod::serve::host::HostFns::system();
        let lease = tod::stores::lock(&data).expect("the root's lease");
        let judged = tod::serve::setup::judge(&data, user(&case), &clock, lease, fns);
        assert_eq!(judged.map(drop), Ok(()), "the judged root");
        assert_eq!(level(&data), OWN, "judge raises the level");
        let found = fs::read(&sink).expect("the sink");
        assert_eq!(found, torn, "judge cuts nothing");
        case.finish();
    }

    #[test]
    fn status_and_replace_spool_over_a_store_at_level_2_end_alike_and_leave_it_at_2() {
        let twins = twins_at(2, "status-judged-two", |_| Vec::new());
        let status = ended_alike(&twins, "status", None);
        let store = "store form_level=2 layout=4";
        assert!(status.lines().any(|line| line == store), "{status}");
        let replaced = ended_alike(&twins, "replace-spool", None);
        let head = "spool source=intake left_ahead=1048575 left_behind=1048576 ";
        assert!(replaced.starts_with(head), "{replaced}");
        assert_eq!(level(twins[1].layout().data()), 2, "behind both words");
        twins.into_iter().for_each(Case::finish);
    }

    #[test]
    fn pause_resume_and_cancel_over_a_store_at_level_2_end_alike_and_leave_it_at_2() {
        let at = Timestamp::from_millis(START);
        let id = TaskId::mint(at, 0x528).expect("a task id");
        let twins = twins_at(2, "status-judged-two-words", |scope| {
            let task = Task::new(id, Serves::Goal, scope, CompartmentId::of(scope), at);
            vec![Record::Task(task)]
        });
        let paused = ended_alike(&twins, "pause", None);
        assert!(paused.contains(" paused=yes "), "{paused}");
        let resumed = ended_alike(&twins, "resume", None);
        assert!(resumed.contains(" paused=no "), "{resumed}");
        let id = id.to_string();
        let cancelled = ended_alike(&twins, "cancel", Some(&id));
        assert_eq!(cancelled, format!("task id={id} state=cancelled\n"));
        assert_eq!(level(twins[1].layout().data()), 2, "behind the three words");
        twins.into_iter().for_each(Case::finish);
    }

    #[test]
    fn a_start_raises_a_store_that_a_status_left_at_level_2_and_the_next_status_prints_it() {
        let case = Case::new("status-judged-two-raised");
        assert_eq!(start(&case), 0);
        let data = case.layout().data().to_path_buf();
        lower_to(&data, 2);
        assert_eq!(lines(&case).1, "store form_level=2 layout=4");
        assert_eq!(level(&data), 2, "ahead of the start");
        assert_eq!(start(&case), 0);
        assert_eq!(level(&data), OWN, "behind the start");
        assert_eq!(lines(&case).1, format!("store form_level={OWN} layout=4"));
        case.finish();
    }

    #[test]
    fn a_start_refuses_a_changed_log_header_with_the_status_s_line_and_leaves_the_store_at_level_2()
    {
        use rusqlite::config::DbConfig;

        let case = Case::new("status-judged-two-header");
        assert_eq!(start(&case), 0);
        let data = case.layout().data().to_path_buf();
        lower_to(&data, 2);
        let writer = records_file(&data);
        writer
            .set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
            .expect("hold the close checkpoint");
        let marked = writer.execute("UPDATE meta SET clock_mark = clock_mark + 1", []);
        assert_eq!(marked, Ok(1), "a commit in the log");
        drop(writer);
        let records = data.join("records");
        let main = records.join(tod_store_sqlite::FILE_NAME);
        let log = records.join(format!("{}-wal", tod_store_sqlite::FILE_NAME));
        let files = || [&main, &log].map(|file| fs::read(file).expect("a file of the store"));
        let [_, mut changed] = files();
        assert!(changed.len() > 32, "a log with frames");
        changed[27] ^= 0xff;
        fs::write(&log, &changed).expect("the changed header");
        let before = files();
        let line = format!(
            "stores: {}: the record store's adapter refused the store: compare the log with the engine's \
             index failed: other error, code 0",
            data.display()
        );
        assert_eq!(refused(&case, "stores"), line);
        assert!(files() == before, "the store file and the log");
        assert_eq!(level(&data), 2, "behind the word and two starts");
        case.finish();
    }

    #[test]
    fn a_word_over_a_store_one_layout_step_short_is_refused_and_a_start_runs_the_step() {
        let case = Case::new("status-judged-short");
        assert_eq!(start(&case), 0);
        let data = case.layout().data().to_path_buf();
        let bare = case.root().join("bare");
        drop(tod::stores::create(&bare).expect("a root of two stores"));
        let layout = |root: &Path| {
            let file = records_file(root);
            let read = file.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0));
            read.expect("the layout number")
        };
        for root in [&data, &bare] {
            let back = "DROP INDEX record_at_restart_bound; \
                        ALTER TABLE record DROP COLUMN at_restart_bound; \
                        PRAGMA user_version = 3; UPDATE meta SET layout = 3;";
            let stepped = records_file(root).execute_batch(back);
            stepped.expect("the fourth step taken back");
        }
        lower(&data);
        let at = Timestamp::from_millis(START);
        let id = TaskId::mint(at, 0x527).expect("a task id").to_string();
        let words = [
            ("status", &data, None),
            ("replace-spool", &data, None),
            ("pause", &data, None),
            ("resume", &data, None),
            ("cancel", &data, Some(id.as_str())),
            ("status", &bare, None),
        ];
        for (name, root, task) in words {
            let ran = word(name, root, task);
            let said = stderr(&ran);
            let out = String::from_utf8_lossy(&ran.stdout);
            let head = format!("tod {name}: the stores did not open: ");
            assert_eq!((ran.status.code(), &*out), (Some(1), ""), "{name}: {said}");
            assert!(said.starts_with(&head), "{name}: {said}");
            let step = "run the pending layout steps";
            assert!(said.contains(step), "{name}: the step: {said}");
            let line = said.strip_suffix('\n');
            let one = line.is_some_and(|line| !line.contains('\n'));
            assert!(one, "{name}: one line: {said:?}");
            assert_eq!(layout(root), 3, "{name}: the layout behind the word");
            let expected = if root == &data { 1 } else { OWN };
            assert_eq!(level(root), expected, "{name}: the level behind the word");
        }
        assert_eq!(start(&case), 0);
        assert_eq!(
            layout(&data),
            tod_store_sqlite::LAYOUT,
            "the start runs the step"
        );
        assert_eq!(level(&data), OWN, "the start raises the level");
        assert_eq!(layout(&bare), 3, "the start leaves a root of two stores");
        case.finish();
    }

    #[test]
    fn a_directory_serves_where_it_holds_a_spool_or_a_sink_and_a_link_serves_in_no_spelling() {
        use tod::serve::layout::serves;

        let case = Case::new("status-judged-serves");
        let made = |name: &str, entries: &[&str]| {
            let dir = case.root().join(name);
            fs::create_dir(&dir).expect("a directory");
            for entry in entries {
                fs::write(dir.join(entry), "").expect("an entry");
            }
            dir
        };
        let both = made("both", &["spool", "sink.jsonl"]);
        let rows = [
            (both.clone(), true),
            (made("spool-alone", &["spool"]), true),
            (made("sink-alone", &["sink.jsonl"]), true),
            (made("stores", &["records", "blobs"]), false),
            (made("neither", &[]), false),
            (both.join("sink.jsonl"), false),
            (case.root().join("absent"), false),
        ];
        for (dir, served) in rows {
            assert_eq!(serves(&dir), served, "{}", dir.display());
        }
        let alias = case.root().join("alias");
        std::os::unix::fs::symlink(&both, &alias).expect("a link to a directory");
        for spelled in ["", "/", "/."] {
            let path = format!("{}{spelled}", alias.display());
            assert!(!serves(Path::new(&path)), "{path}");
            let path = format!("{}{spelled}", both.display());
            assert!(serves(Path::new(&path)), "{path}");
        }
        case.finish();
    }

    #[test]
    fn tod_status_through_a_link_to_a_data_directory_refuses_in_every_spelling() {
        let case = Case::new("status-judged-link");
        assert_eq!(start(&case), 0);
        let alias = case.root().join("alias");
        std::os::unix::fs::symlink(case.layout().data(), &alias).expect("a link to data");
        for spelled in ["", "/", "/."] {
            let path = format!("{}{spelled}", alias.display());
            let ran = word("status", Path::new(&path), None);
            let found = (ran.status.code(), stderr(&ran));
            let line =
                "tod status: the stores did not open: the root: not a directory\n".to_owned();
            assert_eq!(found, (Some(1), line), "{path}");
            assert!(ran.stdout.is_empty(), "{path}: {ran:?}");
        }
        assert_eq!(
            status(&case).status.code(),
            Some(0),
            "the data directory itself"
        );
        case.finish();
    }

    #[test]
    fn tod_status_names_the_data_directory_in_a_refusal_as_a_start_does_in_every_spelling() {
        let case = Case::new("status-judged-spelled");
        assert_eq!(start(&case), 0);
        let data = case.layout().data().to_path_buf();
        let main = data.join("spool").join(tod_intake_spool::FILE_NAME);
        mode(&main, 0o400);
        let line = format!("{FAILED}{}\n", refused(&case, "spool"));
        assert!(line.contains(&format!(": {}: ", main.display())), "{line}");
        let above = data.parent().expect("the directory above data");
        let name = data.file_name().expect("the name of data");
        let rows = [
            (format!("{}/", data.display()), None),
            (format!("{}/.", data.display()), None),
            (format!("{}/./", data.display()), None),
            (name.to_string_lossy().into_owned(), Some(above)),
            (format!("./{}", name.to_string_lossy()), Some(above)),
        ];
        for (path, dir) in rows {
            let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
            command.arg("status").arg(&path).stdin(Stdio::null());
            if let Some(dir) = dir {
                command.current_dir(dir);
            }
            let ran = support::ran(command, "status");
            let found = (ran.status.code(), stderr(&ran));
            assert_eq!(found, (Some(1), line.clone()), "{path}");
            assert!(ran.stdout.is_empty(), "{path}: {ran:?}");
        }
        mode(&main, 0o600);
        assert_eq!(status(&case).status.code(), Some(0), "the mode restored");
        case.finish();
    }

    #[test]
    fn tod_status_and_a_start_print_a_line_end_of_the_root_as_its_escape_in_a_refusal() {
        let rows = [
            ("status-judged\r\npair", "status-judged\\r\\npair", true),
            ("status-judged\rreturn", "status-judged\\rreturn", false),
            ("status-judged\nfeed", "status-judged\\nfeed", false),
        ];
        for (name, shown, starts) in rows {
            let case = Case::new(name);
            assert_eq!(start(&case), 0, "{name:?}");
            let data = case.layout().data().to_path_buf();
            let main = data.join("spool").join(tod_intake_spool::FILE_NAME);
            mode(&main, 0o400);
            let (path, uid) = (main.display().to_string().replace(name, shown), user(&case));
            let refusal = format!("spool: {path}: a file, mode 0400, user {uid}, 1 name\n");
            let ran = status(&case);
            let found = (ran.status.code(), stderr(&ran));
            assert_eq!(found, (Some(1), format!("{FAILED}{refusal}")), "{name:?}");
            assert!(ran.stdout.is_empty(), "{name:?}: {ran:?}");
            if starts {
                let child = support::spawn("child", CHILD, case.root(), &LINE);
                let found = (child.status.code(), stderr(&child));
                assert_eq!(
                    found,
                    (Some(1), format!("tod serve: {refusal}")),
                    "{name:?}"
                );
            }
            mode(&main, 0o600);
            case.finish();
        }
    }

    fn bytes_under(data: &Path) -> Vec<(std::path::PathBuf, Vec<u8>)> {
        let mut files = Vec::new();
        support::files_under(data, &mut files);
        files.sort();
        let read = |at: std::path::PathBuf| {
            let bytes = fs::read(&at).expect("a file of the data directory");
            (at, bytes)
        };
        files.into_iter().map(read).collect()
    }

    fn beside(main: &Path, suffix: &str) -> std::path::PathBuf {
        let mut path = main.as_os_str().to_owned();
        path.push(suffix);
        path.into()
    }

    fn log_of(main: &Path) -> std::path::PathBuf {
        beside(main, "-wal")
    }

    fn write_and_keep_the_log(main: &Path, sql: &str) {
        let writer = rusqlite::Connection::open(main).expect("a connection of the case");
        let held = rusqlite::config::DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE;
        writer.set_db_config(held, true).expect("a held close");
        writer.execute(sql, []).expect("a written row");
        writer.close().expect("the held close");
    }

    fn lay_an_older_main_file_beside_the_log_of_a_later_life(main: &Path) {
        let older = fs::read(main).expect("the older main file");
        let grown = rusqlite::Connection::open(main).expect("a connection of the case");
        let page: u32 = grown
            .query_row("PRAGMA page_size", [], |row| row.get(0))
            .expect("the page size");
        grown
            .execute_batch(
                "CREATE TABLE filler (id INTEGER PRIMARY KEY, body BLOB NOT NULL);
                 WITH RECURSIVE n (id) AS (SELECT 1 UNION ALL SELECT id + 1 FROM n WHERE id < 10)
                 INSERT INTO filler SELECT id, zeroblob((SELECT page_size FROM pragma_page_size())) FROM n;",
            )
            .expect("a table of the case");
        grown.close().expect("a clean close");
        let length = fs::metadata(main).expect("the grown main file").len();
        let kept = u64::try_from(older.len()).expect("a length");
        assert!(length >= kept + 8 * u64::from(page), "{length} bytes");
        write_and_keep_the_log(
            main,
            "UPDATE filler SET body = randomblob(length(body)) WHERE id = 1",
        );
        fs::write(main, older).expect("the older main file is laid");
    }

    #[test]
    fn s1_a_start_and_the_status_refuse_each_store_s_older_main_file_beside_a_later_log() {
        for (part, reason) in [
            ("records", Reason::Stores),
            ("blobs", Reason::Stores),
            ("spool", Reason::Spool),
        ] {
            let case = Case::new(&format!("status-judged-lives-{part}"));
            assert_eq!(start(&case), 0, "{part}");
            let data = case.layout().data().to_path_buf();
            let main = match part {
                "records" => data.join(part).join(tod_store_sqlite::FILE_NAME),
                "blobs" => compartment(&case),
                _ => data.join(part).join(tod_intake_spool::FILE_NAME),
            };
            lay_an_older_main_file_beside_the_log_of_a_later_life(&main);
            let laid = bytes_under(&data);
            let clock = StoreClock::at(START);
            let mut host =
                support::host(&clock, support::done_at_first_wait(), support::no_stops());
            host.fns.read_pair = tod_store_sqlite::read_pair;
            assert_eq!(
                support::entry(support::line(), case.root(), host),
                1,
                "{part}"
            );
            assert!(
                bytes_under(&data) == laid,
                "{part}: the start changed a file"
            );
            let unhealthy = support::unhealthy(reason.word());
            assert_eq!(support::status(&case.layout()), unhealthy, "{part}");
            let lease = tod::stores::lock(&data).expect("the root's lease");
            let judged = tod::serve::wire::judged(&data, lease).map(drop);
            let found = "the main file and its log are not of one life (cover); \
                         lay the whole directory of one copy";
            let refusal = Refusal::new(reason, main.display(), found);
            assert_eq!(judged, Err(refusal), "{part}");
            assert!(
                bytes_under(&data) == laid,
                "{part}: the judgment changed a file"
            );
            case.finish();
        }
    }

    #[test]
    fn s2_the_refusal_names_the_first_store_whose_read_speaks() {
        let case = Case::new("status-judged-lives-order");
        assert_eq!(start(&case), 0);
        let data = case.layout().data().to_path_buf();
        let records = data.join("records").join(tod_store_sqlite::FILE_NAME);
        let spool = data.join("spool").join(tod_intake_spool::FILE_NAME);
        let mains = [compartment(&case), records, spool];
        for main in &mains {
            lay_an_older_main_file_beside_the_log_of_a_later_life(main);
        }
        for (main, reason) in mains
            .iter()
            .zip([Reason::Stores, Reason::Stores, Reason::Spool])
        {
            let lease = tod::stores::lock(&data).expect("the root's lease");
            let judged = tod::serve::wire::judged(&data, lease).map(drop);
            let refused = judged.expect_err("a refusal").to_string();
            let named = format!("{}: {}: the main file", reason.word(), main.display());
            assert!(refused.starts_with(&named), "{refused}");
            fs::remove_file(log_of(main)).expect("take the log away");
        }
        case.finish();
    }

    #[test]
    fn s3_pause_resume_and_cancel_refuse_each_store_s_older_main_file_as_the_status_word_does() {
        let task = "0123456789abcdef0123456789abcdef";
        let absent = format!("tod cancel: {task}: no task stands at the id\n");
        let words = [
            ("status", None, 0, ""),
            ("pause", None, 0, ""),
            ("resume", None, 0, ""),
            ("cancel", Some(task), 1, absent.as_str()),
        ];
        for part in ["records", "blobs"] {
            let case = Case::new(&format!("status-judged-lives-words-{part}"));
            assert_eq!(start(&case), 0, "{part}");
            let data = case.layout().data().to_path_buf();
            let records = data.join("records").join(tod_store_sqlite::FILE_NAME);
            let main = match part {
                "records" => records.clone(),
                _ => compartment(&case),
            };
            lay_an_older_main_file_beside_the_log_of_a_later_life(&main);
            let laid = bytes_under(&data);
            for (name, id, ..) in words {
                let ran = word(name, &data, id);
                let line = format!(
                    "tod {name}: the stores did not open: stores: {}: the main file and its log \
                     are not of one life (cover); lay the whole directory of one copy\n",
                    main.display()
                );
                let found = (ran.status.code(), stderr(&ran));
                assert_eq!(found, (Some(1), line), "{part}: {name}");
                assert!(ran.stdout.is_empty(), "{part}: {name}: {ran:?}");
                assert!(bytes_under(&data) == laid, "{part}: {name} changed a file");
            }
            fs::remove_file(log_of(&main)).expect("take the later log away");
            for (name, id, code, err) in words {
                write_and_keep_the_log(&records, "UPDATE meta SET clock_mark = clock_mark + 1");
                let length = fs::metadata(log_of(&records)).expect("the log").len();
                assert!(length > 32, "{part}: {name}: a log of {length} bytes");
                let ran = word(name, &data, id);
                let found = (ran.status.code(), stderr(&ran));
                assert_eq!(found, (Some(code), err.to_owned()), "{part}: {name}: sound");
                let printed = ran.stdout.starts_with(b"status at_ms=");
                assert_eq!(printed, code == 0, "{part}: {name}: {ran:?}");
            }
            case.finish();
        }
    }

    #[test]
    fn s4_the_drill_s_holder_opens_no_store_beside_an_older_main_file() {
        let case = Case::new("status-judged-lives-holder");
        assert_eq!(start(&case), 0);
        let marker = case.root().join(tod::drill::kill::MARKER);
        fs::write(&marker, "").expect("the drill's marker");
        mode(&marker, 0o600);
        let data = case.layout().data().to_path_buf();
        let main = data.join("records").join(tod_store_sqlite::FILE_NAME);
        lay_an_older_main_file_beside_the_log_of_a_later_life(&main);
        let laid = bytes_under(&data);
        let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
        command
            .arg(tod::cli::HOLDER)
            .arg(case.root())
            .args([START.to_string().as_str(), "0"]);
        let ran = support::ran(command, "holder");
        assert_eq!(ran.status.code(), Some(1), "{ran:?}");
        assert!(ran.stdout.is_empty() && ran.stderr.is_empty(), "{ran:?}");
        assert!(bytes_under(&data) == laid, "the holder changed a file");
        fs::remove_file(&marker).expect("the marker goes");
        case.finish();
    }

    #[test]
    fn s5_status_and_pause_judge_the_release_of_the_logs_ahead_of_the_reads() {
        let case = Case::new("status-judged-lives-release");
        assert_eq!(start(&case), 0);
        let data = case.layout().data().to_path_buf();
        let main = data.join("records").join(tod_store_sqlite::FILE_NAME);
        lay_an_older_main_file_beside_the_log_of_a_later_life(&main);
        let laid = bytes_under(&data);
        let log = fs::File::open(log_of(&main)).expect("the later log");
        let held = format!("no sole lease stood on {} or its log", main.display());
        let pair = format!(
            "stores: {}: the main file and its log are not of one life (cover); \
             lay the whole directory of one copy",
            main.display()
        );
        let rows = [
            ("status", format!("stores: {}: {held}", main.display())),
            ("pause", held),
        ];
        for (name, cause) in &rows {
            let ran = word(name, &data, None);
            let line = format!("tod {name}: the stores did not open: {cause}\n");
            let found = (ran.status.code(), stderr(&ran));
            assert_eq!(found, (Some(1), line), "{name}: beside an open log");
            assert!(bytes_under(&data) == laid, "{name} changed a file");
        }
        drop(log);
        for (name, _) in &rows {
            let ran = word(name, &data, None);
            let line = format!("tod {name}: the stores did not open: {pair}\n");
            let found = (ran.status.code(), stderr(&ran));
            assert_eq!(found, (Some(1), line), "{name}: behind the log's close");
        }
        case.finish();
    }

    #[test]
    fn s6_a_refusal_holds_the_word_of_its_read_and_the_reason_of_its_store() {
        type Read = fn(&Path) -> Option<&'static str>;
        let case = Case::new("status-judged-lives-word");
        assert_eq!(start(&case), 0);
        let data = case.layout().data().to_path_buf();
        let records = data.join("records").join(tod_store_sqlite::FILE_NAME);
        let spool = data.join("spool").join(tod_intake_spool::FILE_NAME);
        let of_records: Read = |main| {
            main.ends_with(tod_store_sqlite::FILE_NAME)
                .then_some("index")
        };
        let of_spool: Read = |main| {
            main.ends_with(tod_intake_spool::FILE_NAME)
                .then_some("tail")
        };
        let rows = [
            (of_records, INDEX, Reason::Stores, &records),
            (of_spool, TAIL, Reason::Spool, &spool),
        ];
        let clock: tod_store_sqlite::HostClock = Arc::new(tod_store_sqlite::system_clock);
        for (read_pair, found, reason, main) in rows {
            let fns = tod::serve::host::HostFns {
                read_pair,
                ..tod::serve::host::HostFns::system()
            };
            let lease = tod::stores::lock(&data).expect("the root's lease");
            let judged = tod::serve::setup::judge(&data, user(&case), &clock, lease, fns);
            let refusal = Refusal::new(reason, main.display(), found);
            assert_eq!(judged.map(drop), Err(refusal), "{found}");
        }
        case.finish();
    }

    #[test]
    fn s7_pause_resume_and_cancel_refuse_the_spool_s_older_main_file_with_the_start_s_refusal() {
        let task = "0123456789abcdef0123456789abcdef";
        let case = Case::new("status-judged-lives-words-spool");
        assert_eq!(start(&case), 0);
        let data = case.layout().data().to_path_buf();
        let records = data.join("records").join(tod_store_sqlite::FILE_NAME);
        let spool = data.join("spool").join(tod_intake_spool::FILE_NAME);
        lay_an_older_main_file_beside_the_log_of_a_later_life(&spool);
        write_and_keep_the_log(&records, "UPDATE meta SET clock_mark = clock_mark + 1");
        let laid = bytes_under(&data);
        let lease = tod::stores::lock(&data).expect("the root's lease");
        let judged = tod::serve::wire::judged(&data, lease).map(drop);
        let refusal = judged.expect_err("the start's refusal").to_string();
        let named = format!("spool: {}: the main file and its log", spool.display());
        assert!(refusal.starts_with(&named), "{refusal}");
        let (above, relative) = (data.parent().expect("a parent"), Path::new("data"));
        for (name, root, id) in [
            ("pause", data.as_path(), None),
            ("resume", &data, None),
            ("cancel", &data, Some(task)),
            ("pause", relative, None),
        ] {
            let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
            command.arg(name).arg(root).args(id).current_dir(above);
            let ran = support::ran(command, name);
            let line = format!("tod {name}: the stores did not open: {refusal}\n");
            let found = (ran.status.code(), stderr(&ran));
            assert_eq!(found, (Some(1), line), "{name} {}", root.display());
            assert!(ran.stdout.is_empty(), "{name}: {ran:?}");
            assert!(bytes_under(&data) == laid, "{name} changed a file");
        }
        let log = fs::File::open(log_of(&spool)).expect("the later log");
        let ran = word("pause", &data, None);
        let line = format!(
            "tod pause: the stores did not open: no sole lease stood on {} or its log\n",
            spool.display()
        );
        let found = (ran.status.code(), stderr(&ran));
        assert_eq!(found, (Some(1), line), "beside an open log of the spool");
        assert!(bytes_under(&data) == laid, "pause changed a file");
        drop(log);
        case.finish();
    }

    #[test]
    fn s10_each_word_and_a_start_refuse_a_log_with_commits_behind_a_failing_frame() {
        use tod_core::records::{Subject, SubjectId, SubjectKind};
        const FRAME: usize = 4_120;
        let case = Case::new("status-judged-failing-frame");
        assert_eq!(start(&case), 0);
        let data = case.layout().data().to_path_buf();
        let main = data.join("records").join(tod_store_sqlite::FILE_NAME);
        let log = log_of(&main);
        let records = support::open_records(&case.layout(), &StoreClock::at(START));
        let scope = support::registered(&records);
        let at = records.now().expect("the store's time");
        let subjects = (1..=20).map(|draw| {
            let id = SubjectId::mint(at, draw).expect("an id");
            let kind = SubjectKind::new("finding").expect("a label");
            Subject::new(id, kind, scope, CompartmentId::of(scope), at)
        });
        let subjects: Vec<Record> = subjects.map(Record::Subject).collect();
        for subject in &subjects {
            let put = Transaction::new().put(subject.clone(), Expect::Absent);
            records.commit(put).expect("a commit of the case");
        }
        let mut index = main.clone().into_os_string();
        index.push("-shm");
        let files = [&main, &log, Path::new(&index)];
        let image = files.map(|file| {
            let copy = case.root().join(file.file_name().expect("a file's name"));
            let mut command = Command::new("/bin/cp");
            let ran = command.arg("-p").arg(file).arg(&copy).status();
            assert!(ran.expect("cp starts").success(), "{}", file.display());
            copy
        });
        drop(records);
        for (file, copy) in files.iter().zip(image) {
            fs::rename(copy, file).expect("the image is laid");
        }
        let sound = fs::read(&log).expect("the log");
        let frames = (sound.len() - 32) / FRAME;
        assert!(frames >= 20, "{frames} frames");
        let mut changed = sound.clone();
        changed[32 + frames / 2 * FRAME + 124] ^= 1;
        fs::write(&log, &changed).expect("the changed log");
        let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
        let opened = fs::File::options().write(true).open(&log);
        let set = opened.and_then(|file| file.set_modified(time));
        set.expect("set the log's time");
        let laid = [&main, &log].map(|file| fs::read(file).expect("a laid file"));
        let kept = || {
            let found = fs::metadata(&log).and_then(|found| found.modified());
            found.expect("the log's time") == time
                && [&main, &log].map(|file| fs::read(file).expect("a file")) == laid
        };
        let clause = "the record store's adapter refused the store: whole commits stand in the store's log behind a \
                      frame that fails; copy the data directory aside with the service stopped and run no word on this \
                      root";
        let judged = format!("stores: {}: {clause}", data.display());
        let task = "0123456789abcdef0123456789abcdef";
        for (name, id, text) in [
            ("status", None, judged.as_str()),
            ("pause", None, clause),
            ("resume", None, clause),
            ("cancel", Some(task), clause),
        ] {
            let ran = word(name, &data, id);
            let line = format!("tod {name}: the stores did not open: {text}\n");
            let found = (ran.status.code(), stderr(&ran));
            assert_eq!(found, (Some(1), line), "{name}");
            assert!(ran.stdout.is_empty(), "{name}: {ran:?}");
            assert!(kept(), "{name} changed the log or the main file");
        }
        assert_eq!(refused(&case, "stores"), judged);
        assert!(kept(), "a start changed the log or the main file");
        fs::write(&log, &sound).expect("the sound log");
        assert_eq!(status(&case).status.code(), Some(0), "the sound log");
        let records = support::open_records(&case.layout(), &StoreClock::at(START));
        let mut stored = support::rows(&records, RecordKind::Subject);
        stored.retain(|row| subjects.contains(row));
        assert_eq!(stored.len(), subjects.len(), "each commit of the sound log");
        case.finish();
    }

    #[test]
    fn puts_behind_a_failing_frame_of_the_stores_compartment_refuse_a_pause_and_no_status() {
        use tod_core::ports::blob_store::BlobStore;
        let case = Case::new("status-judged-refused-pause");
        assert_eq!(start(&case), 0);
        let data = case.layout().data().to_path_buf();
        let blobs = data.join("blobs");
        let at = CompartmentId::of(ScopeId::STORE);
        let main = blobs.join(format!("{}.db", support::hex(&at.scope().to_bytes())));
        let paths = [main.clone(), log_of(&main)];
        let read = || paths.each_ref().map(|path| fs::read(path).ok());
        let store = tod_blob_fs::FsBlobStore::open(&blobs).expect("the blob store");
        for byte in 1..=3 {
            store.put(at, &[byte; 700]).expect("a put of the case");
        }
        let mut laid = read();
        drop(store);
        laid[1].as_mut().expect("the log")[32 + 124] ^= 1;
        for (path, bytes) in paths.iter().zip(&laid) {
            fs::write(path, bytes.as_ref().expect("a file")).expect("lay the file");
            mode(path, 0o600);
        }
        let running = |what: &str| {
            let ran = status(&case);
            assert_eq!(ran.status.code(), Some(0), "{what}: {ran:?}");
            let text = String::from_utf8_lossy(&ran.stdout).into_owned();
            assert!(text.contains(" paused=no"), "{what}: {text}");
            assert!(read() == laid, "the compartment's files behind {what}");
        };
        running("the status ahead of the pause");
        let ran = word("pause", &data, None);
        let line = "tod pause: a store is unavailable: unavailable: whole commits stand in this compartment's log \
                    behind a frame that fails; copy the data directory aside with the service stopped and run no \
                    word on this root\n";
        assert_eq!((ran.status.code(), stderr(&ran).as_str()), (Some(1), line));
        running("the refused pause");
        case.finish();
    }

    /// `fed` returns the case after its holder accepts all ten deliveries and receives SIGKILL. The second value is the
    /// spool log's byte length before the final append.
    fn fed(name: &str) -> (Case, usize) {
        use std::os::unix::process::ExitStatusExt;
        let case = Case::new(name);
        assert_eq!(start(&case), 0);
        let mut holder = cq_17_a_root_has_one_owning_process::holder(&case, "fed");
        let cut = holder.line(support::OUT, "@cut ");
        let cut = cut["@cut ".len()..].parse().expect("the log's length");
        holder.line(support::OUT, "@waiting");
        let killed = holder.kill();
        assert_eq!(killed.status.signal(), Some(9), "{killed:?}");
        (case, cut)
    }

    #[track_caller]
    fn keeps_its_files_behind_each_word(
        case: Case,
        main: &Path,
        changed: &[u8],
        reason: &str,
        line: &str,
    ) {
        let log = log_of(main);
        let sound = fs::read(&log).expect("the log as the kill left it");
        fs::write(&log, changed).expect("the changed log");
        let index = beside(main, "-shm");
        let index = (reason == "spool").then_some(index.as_path());
        let read = |file: &Path| fs::read(file).expect("a file");
        let files = || [Some(main), Some(&log), index].map(|file| file.map(read));
        let laid = files();
        let kept = |behind: &str| {
            let now = files();
            let lengths = now.each_ref().map(|file| file.as_ref().map(Vec::len));
            assert!(
                now == laid,
                "the file and its log behind {behind}: {lengths:?}"
            );
        };
        let ran = status(&case);
        let answer = (Some(1), format!("{FAILED}{line}\n"));
        assert_eq!((ran.status.code(), stderr(&ran)), answer);
        kept("the status");
        let ran = word("replace-spool", case.layout().data(), None);
        let answer = format!("tod replace-spool: the stores did not open: {line}\n");
        assert_eq!((ran.status.code(), stderr(&ran)), (Some(1), answer));
        kept("the replacement word");
        assert_eq!(start(&case), 1);
        kept("a start");
        assert_eq!(refused(&case, reason), line);
        kept("the later words");
        fs::write(&log, &sound).expect("the sound log");
        assert_eq!(status(&case).status.code(), Some(0), "the sound log");
        support::delivered(&case.layout(), &StoreClock::at(START), &FED.concat());
        case.finish();
    }

    #[test]
    fn s10_a_start_refuses_commits_behind_a_failing_frame_and_leaves_the_store_at_level_2() {
        let case = Case::new("status-judged-two-failing-frame");
        assert_eq!(start(&case), 0);
        let data = case.layout().data().to_path_buf();
        lower_to(&data, 2);
        let main = data.join("records").join(tod_store_sqlite::FILE_NAME);
        for _ in 0..2 {
            write_and_keep_the_log(&main, "UPDATE meta SET clock_mark = clock_mark + 1");
        }
        let log = log_of(&main);
        let files = || [&main, &log].map(|file| fs::read(file).expect("a file of the store"));
        let [_, mut changed] = files();
        assert_eq!(changed.len(), 32 + 2 * 4_120, "two frames");
        assert_ne!(changed[36..40], [0; 4], "the first commit's mark");
        changed[32 + 124] ^= 1;
        fs::write(&log, &changed).expect("the changed page byte");
        let before = files();
        let line = format!(
            "stores: {}: the record store's adapter refused the store: whole commits stand in the store's log \
             behind a frame that fails; copy the data directory aside with the service stopped and run no word \
             on this root",
            data.display()
        );
        assert_eq!(refused(&case, "stores"), line);
        assert!(files() == before, "the store file and the log");
        assert_eq!(level(&data), 2, "behind the word and two starts");
        case.finish();
    }

    #[test]
    fn puts_behind_a_failing_frame_of_a_compartments_log_refuse_the_status_and_a_start() {
        const FRAME: usize = 536;
        let (case, _) = fed("status-judged-failing-put");
        let main = compartment(&case);
        let mut log = fs::read(log_of(&main)).expect("the compartment's log");
        let frames = (log.len() - 32) / FRAME;
        let mark = |frame: usize| log[32 + frame * FRAME + 4..][..4] != [0; 4];
        let later = (frames / 2 + 1..frames).filter(|frame| mark(*frame));
        let later = later.count();
        assert!(later > 1, "{later} marks behind the middle of {frames}");
        log[32 + frames / 2 * FRAME + 124] ^= 1;
        let line = format!(
            "stores: {}: the blob of no bytes does not read back: unavailable: whole commits stand in this \
             compartment's log behind a frame that fails; copy the data directory aside with the service stopped and \
             run no word on this root",
            case.layout().data().join("blobs").display()
        );
        keeps_its_files_behind_each_word(case, &main, &log, "stores", &line);
    }

    #[test]
    fn a_spool_whose_log_lost_its_last_append_keeps_its_files_behind_the_status_and_a_start() {
        let (case, cut) = fed("status-judged-lost-append");
        let spool = case.layout().data().join("spool");
        let main = spool.join(tod_intake_spool::FILE_NAME);
        let log = fs::read(log_of(&main)).expect("the spool's log");
        assert!((33..log.len()).contains(&cut), "{cut} of {}", log.len());
        let last = (START << 20) + 9;
        let line = format!(
            "spool: {}: the stored cursor {} stands past the last position {last}",
            spool.display(),
            last + 1
        );
        keeps_its_files_behind_each_word(case, &main, &log[..cut], "spool", &line);
    }

    #[test]
    fn a_last_position_that_does_not_read_refuses_the_status_and_a_start_and_keeps_the_spool() {
        use rusqlite::config::DbConfig;
        let (case, _) = fed("status-judged-unread-last");
        let spool = case.layout().data().join("spool");
        let main = spool.join(tod_intake_spool::FILE_NAME);
        let edit = rusqlite::Connection::open(&main).expect("the spool's file");
        edit.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
            .expect("keep the log at the close");
        let sql = "PRAGMA ignore_check_constraints = ON; UPDATE source SET last = 0, acked = 0";
        edit.execute_batch(sql).expect("a last position under 1");
        drop(edit);
        let files = || [main.clone(), log_of(&main)].map(|file| fs::read(file).ok());
        let laid = files();
        assert!(laid[1].as_ref().is_some_and(|log| log.len() > 32), "a log");
        let line = format!(
            "spool: {}: read the source's positions failed with code 0",
            spool.display()
        );
        let ran = status(&case);
        let answer = (Some(1), format!("{FAILED}{line}\n"));
        assert_eq!((ran.status.code(), stderr(&ran)), answer);
        assert!(files() == laid, "the spool's files behind the status");
        assert_eq!(refused(&case, "spool"), line);
        assert!(files() == laid, "the spool's files behind a start");
        case.finish();
    }

    #[test]
    fn s12_each_word_and_a_start_refuse_the_log_whose_first_block_is_older_than_its_frames() {
        const IDS: [&str; 9] = ["a", "b", "c", "d", "e", "f", "g", "h", "i"];
        let case = Case::new("status-judged-first-block");
        assert_eq!(start(&case), 0);
        let data = case.layout().data().to_path_buf();
        let mains = [
            data.join("records").join(tod_store_sqlite::FILE_NAME),
            data.join("spool").join(tod_intake_spool::FILE_NAME),
            compartment(&case),
        ];
        let ends = ["", "-wal", "-shm"];
        let files = mains
            .each_ref()
            .map(|main| ends.map(|end| beside(main, end)));
        let (layout, from, to) = (
            case.layout().clone(),
            files.clone(),
            case.root().join("copy"),
        );
        let mut fed = IDS.chunks(3);
        let wait = Box::new(move |_| {
            if let Some(ids) = fed.next() {
                support::append(&layout, ids);
            }
            if fed.len() > 0 {
                return Woke::Again;
            }
            for (store, files) in from.iter().enumerate() {
                for (file, end) in files.iter().zip(ends) {
                    let mut command = Command::new("/bin/cp");
                    let ran = command.arg(file).arg(beside(&to, &format!("{store}{end}")));
                    assert!(ran.status().expect("cp starts").success(), "{ran:?}");
                }
            }
            Woke::Done
        });
        let clock = StoreClock::at(START);
        let host = support::host(&clock, wait, support::no_stops());
        assert_eq!(support::entry(support::line(), case.root(), host), 0);
        let image = [0, 1, 2].map(|store| {
            ends.map(|end| {
                let copy = beside(&case.root().join("copy"), &format!("{store}{end}"));
                let bytes = fs::read(&copy).expect("a copy of the image");
                fs::remove_file(&copy).expect("the copy goes");
                bytes
            })
        });
        let lay = || {
            for (file, bytes) in files.iter().flatten().zip(image.iter().flatten()) {
                fs::write(file, bytes).expect("a file is laid");
                mode(file, 0o600);
            }
        };
        let text = not_as_written;
        let records = format!(
            "the record store's adapter refused the store: {}",
            text("the store's log")
        );
        let spool = data.join("spool");
        let spool = spool.display();
        let first_block = format!("spool: {spool}: {}", text("the spool's log"));
        let (base, taken) = (START << 20, 6);
        let past = format!(
            "spool: {spool}: the stored cursor {} stands past the last position {base}",
            base + taken
        );
        let rows = [
            (
                0,
                "stores",
                format!("stores: {}: {records}", data.display()),
            ),
            (1, "spool", past),
            (1, "spool", first_block.clone()),
            (
                2,
                "stores",
                format!(
                    "stores: {}: the blob of no bytes does not read back: unavailable: {}",
                    data.join("blobs").display(),
                    text("this compartment's log")
                ),
            ),
        ];
        let task = "0123456789abcdef0123456789abcdef";
        for (store, reason, judged) in &rows {
            lay();
            let [main, log, _] = &files[*store];
            if *judged == first_block {
                let ran = status(&case);
                assert_eq!(ran.status.code(), Some(0), "a cursor under the last");
                write_and_keep_the_log(main, "UPDATE source SET last = last + 1");
            }
            let older = under_an_older_header(main);
            let stands = fs::read(main).expect("the file before the refused calls");
            fs::write(log, &older).expect("the older header");
            let kept = |behind: &str| {
                let found = [main, log].map(|file| fs::read(file).expect("a file"));
                assert!(found[0] == stands, "{behind} changed {main:?}");
                assert!(found[1] == older, "{behind} changed {log:?}");
            };
            let refusing = Some(judged.as_str());
            let alone = (*store == 0).then_some(records.as_str());
            for (name, id, refusal) in [
                ("status", None, refusing),
                ("replace-spool", None, refusing),
                ("pause", None, alone),
                ("resume", None, alone),
                ("cancel", Some(task), alone),
            ] {
                let ran = word(name, &data, id);
                let line = match (refusal, name) {
                    (Some(text), _) => format!("tod {name}: the stores did not open: {text}\n"),
                    (None, "cancel") => format!("tod cancel: {task}: no task stands at the id\n"),
                    (None, _) => String::new(),
                };
                let status = i32::from(!line.is_empty());
                let found = (ran.status.code(), stderr(&ran));
                assert_eq!(found, (Some(status), line), "{name}: {}", log.display());
                assert!(
                    refusal.is_none() || ran.stdout.is_empty(),
                    "{name}: {ran:?}"
                );
                kept(name);
            }
            assert_eq!(refused(&case, reason), *judged);
            kept("a start");
        }
        lay();
        assert_eq!(status(&case).status.code(), Some(0), "the sound image");
        assert_eq!(start(&case), 0, "a start behind the sound image");
        support::delivered(&case.layout(), &clock, &IDS);
        case.finish();
    }

    #[test]
    fn s12_each_word_and_a_start_refuse_newer_frames_behind_an_earlier_filling_s_admitted_commit() {
        const FRAME: usize = 4_120;
        let case = Case::new("status-judged-first-block-admitted");
        assert_eq!(start(&case), 0);
        let data = case.layout().data().to_path_buf();
        let main = data.join("records").join(tod_store_sqlite::FILE_NAME);
        let log = log_of(&main);
        let mut seed = [0; 33];
        for (at, word) in [
            (0, 0x377f_0682_u32),
            (4, 3_007_000),
            (8, 4_096),
            (12, 1),
            (16, u32::MAX),
        ] {
            seed[at..at + 4].copy_from_slice(&word.to_be_bytes());
        }
        let sum = header_sum(&seed);
        seed[24..32].copy_from_slice(&sum);
        fs::write(&log, seed).expect("a WAL header with one partial frame");
        mode(&log, 0o600);
        let writer = rusqlite::Connection::open(&main).expect("a connection of the case");
        let held = rusqlite::config::DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE;
        writer.set_db_config(held, true).expect("a held close");
        let commit = || {
            let ran = writer.execute("UPDATE meta SET clock_mark = clock_mark + 1", []);
            ran.expect("a commit of one page");
            fs::read(&log).expect("the log")
        };
        salts::before_three_fillings(&writer, &log);
        let earlier = commit();
        assert_eq!(
            earlier[16..20],
            1_u32.to_be_bytes(),
            "the first filling after zero"
        );
        let pass = "PRAGMA main.wal_checkpoint(FULL)";
        let busy = writer.query_row(pass, [], |row| row.get::<_, i64>(0));
        assert_eq!(busy, Ok(0), "a whole pass");
        commit();
        let mut laid = commit();
        writer.close().expect("the held close");
        let salt = |log: &[u8]| u32::from_be_bytes(*log[16..].first_chunk().expect("a salt"));
        let next = salt(&earlier).wrapping_add(1);
        assert_eq!(salt(&laid), next, "the log started anew");
        let lengths = [earlier.len(), laid.len()];
        assert_eq!(lengths, [32 + FRAME, 32 + 2 * FRAME], "one page a commit");
        laid[..earlier.len()].copy_from_slice(&earlier);
        fs::write(&log, &laid).expect("the earlier filling's first commit");
        let stands = fs::read(&main).expect("the main file");
        let kept = |behind: &str| {
            let found = [&main, &log].map(|file| fs::read(file).expect("a file"));
            assert!(found[0] == stands, "{behind} changed the main file");
            assert!(found[1] == laid, "{behind} changed the log");
        };
        let alone = format!(
            "the record store's adapter refused the store: {}",
            not_as_written("the store's log")
        );
        let judged = format!("stores: {}: {alone}", data.display());
        for (name, id, text) in [
            ("status", None, &judged),
            ("replace-spool", None, &judged),
            ("pause", None, &alone),
            ("resume", None, &alone),
            ("cancel", Some("0123456789abcdef0123456789abcdef"), &alone),
        ] {
            let ran = word(name, &data, id);
            let line = format!("tod {name}: the stores did not open: {text}\n");
            let found = (ran.status.code(), stderr(&ran));
            assert_eq!(found, (Some(1), line), "{name}");
            assert!(ran.stdout.is_empty(), "{name}: {ran:?}");
            kept(name);
            let index = fs::read(beside(&main, "-shm")).expect("the index made anew");
            assert_eq!(
                index[16..20],
                1_u32.to_ne_bytes(),
                "{name}: one frame admitted"
            );
        }
        assert_eq!(refused(&case, "stores"), judged);
        kept("a start");
        let clock = StoreClock::at(START);
        let mut host = support::host(&clock, support::done_at_first_wait(), support::no_stops());
        host.fns.read_pair = tod_store_sqlite::read_pair;
        assert_eq!(support::entry(support::line(), case.root(), host), 1);
        let unhealthy = support::unhealthy("stores");
        assert_eq!(support::status(&case.layout()), unhealthy);
        kept("a start that reads each pair");
        case.finish();
    }

    #[test]
    fn s12_a_new_pause_alone_is_refused_over_the_log_of_the_store_scope_s_compartment() {
        let case = Case::new("status-judged-first-block-pause");
        assert_eq!(start(&case), 0);
        let data = case.layout().data().to_path_buf();
        let paused = word("pause", &data, None);
        assert_eq!(paused.status.code(), Some(0), "{paused:?}");
        let hex = support::hex(&CompartmentId::of(ScopeId::STORE).scope().to_bytes());
        let main = data.join("blobs").join(format!("{hex}.db"));
        write_and_keep_the_log(
            &main,
            "INSERT INTO blob (hash, data) VALUES (randomblob(32), zeroblob(40))",
        );
        let log = log_of(&main);
        let older = under_an_older_header(&main);
        fs::write(&log, &older).expect("the older header");
        let stands = fs::read(&main).expect("the compartment's file");
        let task = "0123456789abcdef0123456789abcdef";
        let absent = format!("tod cancel: {task}: no task stands at the id\n");
        let refusal = format!(
            "tod pause: a store is unavailable: unavailable: {}\n",
            not_as_written("this compartment's log")
        );
        let kept = |behind: &str| {
            let found = [&main, &log].map(|file| fs::read(file).expect("a file"));
            assert!(
                found[0] == stands,
                "{behind} changed the compartment's file"
            );
            assert!(found[1] == older, "{behind} changed the log");
        };
        for (name, id, status, line) in [
            ("pause", None, 0, ""),
            ("resume", None, 0, ""),
            ("pause", None, 1, refusal.as_str()),
            ("status", None, 0, ""),
            ("cancel", Some(task), 1, absent.as_str()),
        ] {
            let ran = word(name, &data, id);
            let found = (ran.status.code(), stderr(&ran));
            assert_eq!(found, (Some(status), line.to_owned()), "{name}");
            assert_eq!(ran.stdout.is_empty(), status == 1, "{name}: {ran:?}");
            kept(name);
        }
        assert_eq!(start(&case), 0);
        kept("a start");
        let records = support::open_records(&case.layout(), &StoreClock::at(START));
        let scope = records.get(&Key::Scope(ScopeId::STORE)).expect("a read");
        let scope = scope.expect("the store's scope").into_record();
        let Record::Scope(scope) = scope else {
            panic!("{scope:?} under the store scope's key");
        };
        assert_eq!(scope.paused_at, None, "behind the refused pause");
        drop(records);
        case.finish();
    }

    fn not_as_written(log: &str) -> String {
        format!(
            "the first block of {log} does not stand as it was written; copy the data directory aside with the \
             service stopped and run no word on this root"
        )
    }

    mod salts {
        include!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/sqlite/fillings.rs"
        ));
    }

    fn under_an_older_header(main: &Path) -> Vec<u8> {
        let log = log_of(main);
        let mut older = fs::read(&log).expect("the log");
        if older[16..20] == [0; 4] {
            let writer = rusqlite::Connection::open(main).expect("the fixture writer");
            writer
                .set_db_config(
                    rusqlite::config::DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE,
                    true,
                )
                .unwrap();
            salts::before_three_fillings(&writer, &log);
            let version: i32 = writer
                .pragma_query_value(None, "user_version", |r| r.get(0))
                .unwrap();
            writer.pragma_update(None, "user_version", version).unwrap();
            older = fs::read(&log).unwrap();
        }
        let salt = u32::from_be_bytes(*older[16..].first_chunk().expect("a salt"));
        assert_eq!(older[40..44], older[16..20], "the first frame's first salt");
        older[16..20].copy_from_slice(&salt.wrapping_sub(1).to_be_bytes());
        let sum = header_sum(&older);
        older[24..32].copy_from_slice(&sum);
        older
    }

    fn header_sum(log: &[u8]) -> [u8; 8] {
        let word = |at: usize| {
            let bytes = *log[at..].first_chunk().expect("a word");
            if log[3] & 1 == 1 {
                u32::from_be_bytes(bytes)
            } else {
                u32::from_le_bytes(bytes)
            }
        };
        let (mut first, mut second) = (0_u32, 0_u32);
        for at in [0, 8, 16] {
            first = first.wrapping_add(word(at)).wrapping_add(second);
            second = second.wrapping_add(word(at + 4)).wrapping_add(first);
        }
        (u64::from(first) << 32 | u64::from(second)).to_be_bytes()
    }

    #[test]
    fn the_pair_list_requires_a_directory_at_the_spools_name_when_present() {
        let case = Case::new("pair-list-spool-directory");
        let data = case.root();
        let spool = data.join("spool");
        let listed = || tod::serve::setup::every_main_file(data);
        let bare = listed().expect("a bare store root");
        assert!(!bare.contains(&spool.join(tod_intake_spool::FILE_NAME)));
        std::os::unix::fs::symlink("absent", &spool).expect("a link at the spool's name");
        assert_eq!(
            listed().unwrap_err().kind(),
            std::io::ErrorKind::NotADirectory
        );
        case.finish();
    }

    #[test]
    fn s8_pause_resume_and_cancel_answer_and_keep_a_sound_spool_whose_log_holds_frames() {
        let task = "0123456789abcdef0123456789abcdef";
        let absent = format!("tod cancel: {task}: no task stands at the id\n");
        let case = Case::new("status-judged-lives-words-sound");
        assert_eq!(start(&case), 0);
        let data = case.layout().data().to_path_buf();
        let spool = data.join("spool").join(tod_intake_spool::FILE_NAME);
        write_and_keep_the_log(&spool, "UPDATE base SET position = position + 1");
        write_and_keep_the_log(&spool, "UPDATE base SET position = position - 1");
        let length = fs::metadata(log_of(&spool)).expect("the log").len();
        assert!(length > 32, "a log of {length} bytes");
        let kept = bytes_under(&data.join("spool"));
        for (name, id, code, err) in [
            ("pause", None, 0, ""),
            ("resume", None, 0, ""),
            ("cancel", Some(task), 1, absent.as_str()),
        ] {
            let ran = word(name, &data, id);
            let found = (ran.status.code(), stderr(&ran));
            assert_eq!(found, (Some(code), err.to_owned()), "{name}");
            let printed = ran.stdout.starts_with(b"status at_ms=");
            assert_eq!(printed, code == 0, "{name}: {ran:?}");
            assert!(
                bytes_under(&data.join("spool")) == kept,
                "{name} changed the spool"
            );
        }
        let lease = tod::stores::lock(&data).expect("the root's lease");
        let judged = tod::serve::wire::judged(&data, lease).map(drop);
        assert_eq!(judged, Ok(()), "a start takes the root");
        case.finish();
    }

    #[test]
    fn s9_a_start_and_two_words_refuse_a_newer_record_store_file_beside_an_older_log() {
        let case = Case::new("status-judged-lives-rows");
        assert_eq!(start(&case), 0);
        let data = case.layout().data().to_path_buf();
        let main = data.join("records").join(tod_store_sqlite::FILE_NAME);
        let version = || {
            let records = support::open_records(&case.layout(), &StoreClock::at(START));
            let row = records.get(&Key::SourceCursor(support::source()));
            row.expect("a read").expect("the source's row").version()
        };
        let (before, log) = (version(), log_of(&main));
        let kind = RecordKind::SourceCursor.code();
        let again = format!("UPDATE record SET version = version + 1 WHERE kind = {kind}");
        write_and_keep_the_log(&main, &again);
        let older = fs::read(&log).expect("the older log");
        let later = StoreClock::at(START + 60_000);
        let host = support::host(&later, support::done_at_first_wait(), support::no_stops());
        assert_eq!(support::entry(support::line(), case.root(), host), 0);
        assert_eq!(version(), before + 2, "the later start wrote the row again");
        assert_eq!(
            fs::read_dir(data.join("records"))
                .expect("the store")
                .count(),
            1
        );
        fs::write(&log, older).expect("the older log is laid");
        mode(&log, 0o600);
        let laid = bytes_under(&data);
        let clock = StoreClock::at(START);
        let mut host = support::host(&clock, support::done_at_first_wait(), support::no_stops());
        host.fns.read_pair = tod_store_sqlite::read_pair;
        assert_eq!(support::entry(support::line(), case.root(), host), 1);
        assert!(bytes_under(&data) == laid, "the start changed a file");
        let unhealthy = support::unhealthy(Reason::Stores.word());
        assert_eq!(support::status(&case.layout()), unhealthy);
        for name in ["status", "pause"] {
            let ran = word(name, &data, None);
            let line = format!(
                "tod {name}: the stores did not open: stores: {}: the main file and its log \
                 are not of one life (rows); lay the whole directory of one copy\n",
                main.display()
            );
            assert_eq!((ran.status.code(), stderr(&ran)), (Some(1), line), "{name}");
            assert!(ran.stdout.is_empty(), "{name}: {ran:?}");
            assert!(bytes_under(&data) == laid, "{name} changed a file");
        }
        case.finish();
    }

    mod a_volume_that_loses_writes {
        use super::*;
        use std::cell::{Cell, RefCell};
        use std::fs::File;
        use std::io;
        use std::ops::Range;
        use std::os::fd::AsRawFd;
        use std::os::unix::fs::{FileExt, OpenOptionsExt};
        use std::path::PathBuf;
        use tod::serve::host::HostFns;
        use tod::serve::setup;
        use tod_core::ports::blob_store::BlobStore;
        use tod_core::ports::intake::Intake;
        use tod_core::records::{ContentHash, DeliveryId, DeliveryKey, Event, EventId, EventKind};
        use tod_intake_spool::IntakeSpool;
        use tod_store_sqlite::SqliteStore;

        thread_local! {
            static VOLUME: RefCell<Vec<(PathBuf, Vec<u8>)>> = const { RefCell::new(Vec::new()) };
            static ADVICES: Cell<usize> = const { Cell::new(0) };
            static CUT: RefCell<Option<Image>> = const { RefCell::new(None) };
        }

        /// The three files' bytes: the main file, the log and the index.
        struct Image([Vec<u8>; 3]);

        impl Image {
            fn of(main: &Path) -> Self {
                let read = |end| fs::read(beside(main, end)).expect("a file of the store");
                Self(["", "-wal", "-shm"].map(read))
            }

            fn lay(&self, main: &Path) {
                for (end, bytes) in ["", "-wal", "-shm"].into_iter().zip(&self.0) {
                    let path = beside(main, end);
                    fs::write(&path, bytes).expect("a file of the image");
                    mode(&path, 0o600);
                }
            }
        }

        fn holds(main: &Path, stands: &[u8], logged: &[u8]) {
            let files = [(main.to_path_buf(), stands), (log_of(main), logged)];
            VOLUME.set(files.map(|(path, bytes)| (path, bytes.to_vec())).to_vec());
        }

        fn advised(file: &File) -> io::Result<PathBuf> {
            fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))
        }

        fn from_the_volume(file: &File) -> io::Result<bool> {
            let path = advised(file)?;
            let cached = usize::try_from(file.metadata()?.len()).expect("a length");
            VOLUME.with_borrow(|volume| {
                let kept = volume.iter().find(|(name, _)| *name == path);
                let (_, kept) = kept.expect("a file whose volume's bytes the case names");
                assert!(kept.len() <= cached, "{path:?}: {cached} cached bytes");
                let mut bytes = kept.clone();
                bytes.resize(cached, 0);
                file.write_all_at(&bytes, 0)?;
                Ok(true)
            })
        }

        fn counted(file: &File) -> io::Result<bool> {
            ADVICES.set(ADVICES.get() + 1);
            from_the_volume(file)
        }

        fn fns() -> HostFns {
            HostFns {
                sole: |path| {
                    let file = File::options().read(true).write(true).open(path);
                    file.map(Some)
                },
                advise: from_the_volume,
                leased: |_| Ok(true),
                ..HostFns::system()
            }
        }

        fn judged_by(case: &Case, fns: HostFns) -> Result<setup::Opened, Refusal> {
            let data = case.layout().data().to_path_buf();
            let lease = tod::stores::lock(&data).expect("the root's lease");
            let clock = StoreClock::at(START).host();
            setup::judge(&data, user(case), &clock, lease, fns)
        }

        fn judged(case: &Case) -> Result<setup::Opened, Refusal> {
            judged_by(case, fns())
        }

        /// `pass` copies every frame of the log through a second connection beside the store's handle.
        fn pass(main: &Path) {
            let second = rusqlite::Connection::open(main).expect("a second connection");
            let ran = second.query_row("PRAGMA main.wal_checkpoint(FULL)", [], |row| {
                Ok([0, 1, 2].map(|at| row.get::<_, i64>(at).expect("a count")))
            });
            let [busy, frames, copied] = ran.expect("a pass");
            assert_eq!((busy, frames), (0, copied), "each frame is copied");
            assert!(frames > 0, "a pass over frames");
        }

        fn event_id(n: u64) -> EventId {
            let at = Timestamp::from_millis(START);
            EventId::mint(at, u128::from(n) + 1).expect("an event id")
        }

        fn event(n: u64, scope: ScopeId) -> Event {
            let key = DeliveryKey::new(&format!("event-{n}")).expect("a key");
            Event::new(
                event_id(n),
                DeliveryId::new(support::source(), key),
                EventKind::new("feed.mail").expect("a kind"),
                ContentHash::of(&n.to_be_bytes()),
                scope,
                CompartmentId::of(scope),
                Timestamp::from_millis(START),
            )
        }

        fn sound(main: &Path) {
            let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE
                | rusqlite::OpenFlags::SQLITE_OPEN_NOFOLLOW;
            let second = rusqlite::Connection::open_with_flags(main, flags);
            let second = second.expect("a connection of the case");
            let found = second.query_row("PRAGMA main.integrity_check", [], |row| {
                row.get::<_, String>(0)
            });
            assert_eq!(found.as_deref(), Ok("ok"), "{main:?}");
        }

        struct Records {
            case: Case,
            main: PathBuf,
            store: SqliteStore,
            scope: ScopeId,
        }

        impl Records {
            fn new(name: &str) -> Self {
                let case = Case::new(name);
                assert_eq!(start(&case), 0);
                let dir = case.layout().data().join("records");
                let store = support::open_records(&case.layout(), &StoreClock::at(START));
                Self {
                    main: dir.join(tod_store_sqlite::FILE_NAME),
                    scope: support::registered(&store),
                    store,
                    case,
                }
            }

            fn commit(&self, events: Range<u64>) {
                for n in events {
                    let event = Record::Event(event(n, self.scope));
                    let put = Transaction::new().put(event, Expect::Absent);
                    self.store.commit(put).expect("one event a commit");
                }
            }

            fn image(&self) -> Image {
                Image::of(&self.main)
            }

            fn killed(self) -> (Case, PathBuf, Image) {
                let cached = self.image();
                drop(self.store);
                cached.lay(&self.main);
                (self.case, self.main, cached)
            }
        }

        fn present(opened: &setup::Opened, events: Range<u64>) -> Vec<u64> {
            let scope = support::registered(&*opened.records);
            let stands = |n: &u64| {
                let row = opened.records.get(&Key::Event(event_id(*n)));
                let row = row.expect("a read by key");
                if let Some(row) = &row {
                    assert_eq!(row.record(), &Record::Event(event(*n, scope)), "event {n}");
                }
                row.is_some()
            };
            events.filter(stands).collect()
        }

        fn refuses(case: &Case, fns: HostFns, main: &Path, index: &[u8], found: &str) {
            let refusal = Refusal::new(Reason::Stores, main.display(), found);
            assert_eq!(judged_by(case, fns).map(drop), Err(refusal));
            let kept = fs::read(beside(main, "-shm")).expect("the index");
            assert!(kept == index, "the refusal changed the index");
        }

        fn refused_with(case: Case, main: &Path, index: &[u8], found: &str, at_the_next: &str) {
            refuses(&case, fns(), main, index, found);
            refuses(&case, fns(), main, index, at_the_next);
            case.finish();
        }

        fn lost_last_writes(name: &str) -> (Case, PathBuf, Image, Image) {
            let records = Records::new(name);
            records.commit(0..12);
            pass(&records.main);
            records.commit(12..15);
            let moment = records.image();
            records.commit(15..60);
            pass(&records.main);
            records.commit(60..63);
            let (case, main, cached) = records.killed();
            assert!(moment.0[1][..32] != cached.0[1][..32], "a log anew");
            holds(&main, &moment.0[0], &moment.0[1]);
            (case, main, moment, cached)
        }

        #[test]
        fn s10_a_start_over_lost_last_writes_reads_each_event_ahead_of_the_loss() {
            let (case, main, ..) = lost_last_writes("lost-writes-last");
            let opened = judged(&case).expect("the start comes up");
            let ahead: Vec<u64> = (0..15).collect();
            assert_eq!(present(&opened, 0..63), ahead);
            drop(opened);
            sound(&main);
            case.finish();
        }

        #[test]
        fn s10_a_main_file_that_left_the_cache_ahead_of_the_first_read_is_refused_at_each_start() {
            let (case, main, moment, cached) = lost_last_writes("lost-writes-reclaimed");
            let mut stands = moment.0[0].clone();
            stands.resize(cached.0[0].len(), 0);
            assert!(stands != cached.0[0], "the second pass wrote the main file");
            fs::write(&main, &stands).expect("the volume's main file at its cached length");
            let unadvised = HostFns {
                advise: |file| panic!("an advice on {file:?}"),
                ..fns()
            };
            for _ in 0..2 {
                refuses(&case, unadvised, &main, &cached.0[2], TAIL);
            }
            case.finish();
        }

        #[test]
        fn s10_a_start_behind_an_advice_that_failed_on_the_log_is_refused_by_tail() {
            let (case, main, _, cached) = lost_last_writes("lost-writes-last-advice");
            let failing = HostFns {
                advise: |file| match advised(file)?.to_string_lossy().ends_with("-wal") {
                    true => Err(io::ErrorKind::TimedOut.into()),
                    false => from_the_volume(file),
                },
                ..fns()
            };
            let found = format!("the advice on the log of {}: timed out", main.display());
            refuses(&case, failing, &main, &cached.0[2], &found);
            refuses(&case, fns(), &main, &cached.0[2], TAIL);
            case.finish();
        }

        #[test]
        fn s11_a_log_that_moved_behind_the_step_s_first_read_refuses_the_start() {
            let records = Records::new("lost-writes-moved");
            records.commit(0..12);
            pass(&records.main);
            records.commit(12..15);
            let moment = records.image();
            records.commit(15..27);
            pass(&records.main);
            let (case, main, cached) = records.killed();
            assert!(moment.0[1][..32] == cached.0[1][..32], "one log");
            holds(&main, &moment.0[0], &moment.0[1]);
            let found = format!(
                "the log of {} does not stand on the volume as this start first read it; the volume lost \
                 writes, and events handled behind them may be absent from this volume; lay the whole \
                 directory of one copy",
                main.display()
            );
            refused_with(case, &main, &cached.0[2], &found, INDEX);
        }

        fn lost_pass(name: &str, more: u64) -> (Case, PathBuf, Image, Image) {
            let records = Records::new(name);
            records.commit(0..12);
            pass(&records.main);
            records.commit(12..20);
            let before = records.image();
            pass(&records.main);
            records.commit(20..20 + more);
            let (case, main, cached) = records.killed();
            assert!(before.0[0] != cached.0[0], "the pass wrote the main file");
            holds(&main, &before.0[0], &cached.0[1]);
            (case, main, before, cached)
        }

        fn reads_every_event(case: Case, main: &Path) {
            let opened = judged(&case).expect("the start comes up");
            let every: Vec<u64> = (0..20).collect();
            assert_eq!(present(&opened, 0..20), every);
            drop(opened);
            sound(main);
            case.finish();
        }

        #[test]
        fn s12_a_start_over_a_lost_pass_whose_log_held_reads_every_event() {
            let (case, main, ..) = lost_pass("lost-writes-pass", 0);
            reads_every_event(case, &main);
        }

        #[test]
        fn s12_a_lease_lost_ahead_of_a_store_s_turn_ends_the_start_with_no_advice_and_the_next_one_comes_up()
         {
            let (case, main, _, cached) = lost_pass("lost-writes-pass-turn", 0);
            let unleased = HostFns {
                advise: counted,
                leased: |_| Ok(false),
                ..fns()
            };
            let found = format!("no sole lease stood on {} or its log", main.display());
            refuses(&case, unleased, &main, &cached.0[2], &found);
            assert_eq!(ADVICES.get(), 0, "no advice behind the lost lease");
            reads_every_event(case, &main);
        }

        #[test]
        fn s12_a_start_behind_a_lease_that_was_lost_behind_the_advices_is_refused_by_index() {
            let (case, main, _, cached) = lost_pass("lost-writes-pass-lease", 0);
            let unleased = HostFns {
                advise: counted,
                leased: |_| Ok(ADVICES.get() == 0),
                ..fns()
            };
            let found = format!("no sole lease stood on {} or its log", main.display());
            refuses(&case, unleased, &main, &cached.0[2], &found);
            assert_eq!(ADVICES.get(), 2, "the main file and its log");
            refuses(&case, fns(), &main, &cached.0[2], INDEX);
            case.finish();
        }

        #[test]
        fn s12_a_start_whose_first_read_could_not_judge_a_lost_pass_is_refused_by_index() {
            let (case, main, _, cached) = lost_pass("lost-writes-pass-unjudged", 0);
            let [index, aside] = ["-shm", "-aside"].map(|end| beside(&main, end));
            fs::rename(&index, &aside).expect("the index leaves its name");
            std::os::unix::fs::symlink(&aside, &index).expect("a link at the index's name");
            let late = HostFns {
                advise: |file| {
                    let path = advised(file)?;
                    if !path.to_string_lossy().ends_with("-wal") {
                        fs::rename(beside(&path, "-aside"), beside(&path, "-shm"))?;
                    }
                    from_the_volume(file)
                },
                ..fns()
            };
            refuses(&case, late, &main, &cached.0[2], INDEX);
            case.finish();
        }

        #[test]
        fn s13_a_lost_pass_behind_a_log_that_started_anew_refuses_the_start() {
            for more in [1, 3] {
                let name = format!("lost-writes-anew-{more}");
                let (case, main, before, cached) = lost_pass(&name, more);
                assert!(before.0[1][..32] != cached.0[1][..32], "a log anew");
                refused_with(case, &main, &cached.0[2], TAIL, TAIL);
            }
        }

        const SPOOLED: [&str; 20] = [
            "a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m", "n", "o", "p", "q",
            "r", "s", "t",
        ];

        /// `spooled` leaves the spool behind a second pass and `more` appends, and returns the image from ahead of
        /// that pass with the image of the kill.
        fn spooled(name: &str, more: &[&str]) -> (Case, PathBuf, Image, Image) {
            let case = Case::new(name);
            assert_eq!(start(&case), 0);
            let dir = case.layout().data().join("spool");
            let main = dir.join(tod_intake_spool::FILE_NAME);
            let spool = IntakeSpool::open(&dir).expect("the spool's handle");
            let append = |ids: &[&str]| {
                for id in ids {
                    let taken = spool.append(&support::source(), &support::arrival(id));
                    taken.expect("one event a commit");
                }
            };
            append(&SPOOLED[..12]);
            pass(&main);
            append(&SPOOLED[12..]);
            let before = Image::of(&main);
            pass(&main);
            append(more);
            let cached = Image::of(&main);
            drop(spool);
            cached.lay(&main);
            (case, main, before, cached)
        }

        fn reads_every_spooled(opened: &setup::Opened) {
            let batch = opened.spool.read(&support::source(), Position::START, 64);
            let batch = batch.expect("a read of the spool");
            assert_eq!(batch.arrivals(), SPOOLED.map(support::arrival));
        }

        #[test]
        fn s14_the_step_of_a_word_cuts_the_index_of_a_spool_that_the_word_does_not_open() {
            let (case, main, before, cached) = spooled("lost-writes-spool", &[]);
            holds(&main, &before.0[0], &cached.0[1]);
            let mains = setup::every_main_file(case.layout().data()).expect("the word's list");
            assert_eq!(fns().drop_logs(&mains), Ok(()));
            assert_eq!(fns().read_pairs(&mains), None);
            let index = fs::metadata(beside(&main, "-shm")).expect("the index");
            assert_eq!(index.len(), 3, "the cut");
            let opened = judged(&case).expect("the start comes up");
            reads_every_spooled(&opened);
            drop(opened);
            sound(&main);
            case.finish();
        }

        #[test]
        fn s14_a_failed_cut_refuses_the_start_with_the_store_s_reason_and_its_main_file() {
            let (case, main, before, cached) = spooled("lost-writes-uncut", &[]);
            holds(&main, &before.0[0], &cached.0[1]);
            let index = beside(&main, "-shm");
            mode(&index, 0o400);
            if File::options().write(true).open(&index).is_ok() {
                support::waived(
                    "uncut-index",
                    "s14_a_failed_cut_refuses_the_start_with_the_store_s_reason_and_its_main_file: this process writes a file of mode 0400",
                );
                case.finish();
                return;
            }
            let found = format!(
                "the cut of the index of {}: permission denied",
                main.display()
            );
            let refusal = Refusal::new(Reason::Spool, main.display(), found);
            assert_eq!(judged(&case).map(drop), Err(refusal));
            assert!(fs::read(&index).expect("the index") == cached.0[2]);
            case.finish();
        }

        #[test]
        fn s15_pause_over_a_lost_pass_that_the_cache_no_longer_hides_names_what_the_volume_lacks() {
            for (more, found) in [(&[][..], INDEX), (&["u", "v"][..], TAIL)] {
                let name = format!("lost-writes-pause-{}", more.len());
                let (case, main, before, _) = spooled(&name, more);
                fs::write(&main, &before.0[0]).expect("the volume's main file");
                let data = case.layout().data().to_path_buf();
                let laid = bytes_under(&data);
                let ran = word("pause", &data, None);
                let line = format!(
                    "tod pause: the stores did not open: spool: {}: {found}\n",
                    main.display()
                );
                assert_eq!((ran.status.code(), stderr(&ran)), (Some(1), line));
                assert!(ran.stdout.is_empty(), "{ran:?}");
                assert!(bytes_under(&data) == laid, "the word changed a file");
                case.finish();
            }
        }

        #[test]
        fn s15_pause_behind_a_step_that_proves_nothing_is_refused_by_the_reads_in_their_order() {
            let (case, main, before, _) = spooled("lost-writes-pause-unproven", &["u", "v"]);
            fs::write(&main, &before.0[0]).expect("the volume's main file");
            let data = case.layout().data().to_path_buf();
            let records = data.join("records").join(tod_store_sqlite::FILE_NAME);
            lay_an_older_main_file_beside_the_log_of_a_later_life(&records);
            let compartment = data.join("blobs").join(format!("{}.db", "0".repeat(32)));
            fs::write(&compartment, "").expect("a compartment's main file");
            let laid = bytes_under(&data);
            let link = log_of(&compartment);
            std::os::unix::fs::symlink(&main, &link).expect("a link at its log's name");
            let mains = setup::every_main_file(&data).expect("the word's list");
            assert_eq!(mains[0], compartment);
            let proven = HostFns::system().drop_logs(&mains);
            assert_eq!(proven, Ok(()), "a step that proves nothing");
            let ran = word("pause", &data, None);
            fs::remove_file(&link).expect("the link is removed");
            let line = format!(
                "tod pause: the stores did not open: stores: {}: the main file and its log are not \
                 of one life (cover); lay the whole directory of one copy\n",
                records.display()
            );
            assert_eq!((ran.status.code(), stderr(&ran)), (Some(1), line));
            assert!(ran.stdout.is_empty(), "{ran:?}");
            assert!(bytes_under(&data) == laid, "the word changed a file");
            case.finish();
        }

        /// `pages` returns the page numbers of the leading frames of `log` that carry the salts of its header.
        fn pages(log: &[u8]) -> Vec<u32> {
            let frames = log[32..].as_chunks::<{ 24 + 4_096 }>().0.iter();
            let kept = frames.take_while(|frame| frame[8..16] == log[16..24]);
            let page = |frame: &[u8; 24 + 4_096]| *frame.first_chunk().expect("four bytes");
            kept.map(|frame| u32::from_be_bytes(page(frame))).collect()
        }

        /// `shortened` returns the pre-commit log padded with zeros to its length after 12 more commits.
        fn shortened(name: &str) -> (Case, PathBuf, Image, Vec<u8>) {
            let records = Records::new(name);
            records.commit(0..12);
            pass(&records.main);
            records.commit(12..15);
            let mut log = fs::read(log_of(&records.main)).expect("the log");
            records.commit(15..27);
            pass(&records.main);
            let (case, main, cached) = records.killed();
            let [_, logged, index] = &cached.0;
            assert!(log[..32] == logged[..32], "one log");
            let kept = u32::try_from(pages(&log).len()).expect("a count of frames");
            let admitted = u32::from_ne_bytes(index[16..20].try_into().expect("four bytes"));
            assert!(0 < kept && kept < admitted, "{kept} frames of {admitted}");
            log.resize(logged.len(), 0);
            (case, main, cached, log)
        }

        #[test]
        fn s17_a_start_whose_first_read_meets_a_shortened_log_is_sent_to_a_whole_copy() {
            let (case, main, cached, log) = shortened("lost-writes-short-start");
            fs::write(log_of(&main), &log).expect("the volume's log");
            let unadvised = HostFns {
                advise: |file| panic!("an advice on {file:?}"),
                ..fns()
            };
            refuses(&case, unadvised, &main, &cached.0[2], INDEX);
            case.finish();
        }

        #[test]
        fn s17_a_status_word_whose_pair_read_meets_a_shortened_log_is_sent_to_a_whole_copy() {
            let (case, main, _, log) = shortened("lost-writes-short-status");
            fs::write(log_of(&main), &log).expect("the volume's log");
            let data = case.layout().data().to_path_buf();
            let compartment = data.join("blobs").join(format!("{}.db", "0".repeat(32)));
            fs::write(&compartment, "").expect("a compartment's main file");
            let laid = bytes_under(&data);
            let link = log_of(&compartment);
            std::os::unix::fs::symlink(&main, &link).expect("a link at its log's name");
            let mains = setup::every_main_file(&data).expect("the word's list");
            let proven = HostFns::system().drop_logs(&mains);
            assert_eq!(proven, Ok(()), "a step that proves nothing");
            let ran = status(&case);
            fs::remove_file(&link).expect("the link is removed");
            let line = format!("{FAILED}stores: {}: {INDEX}\n", main.display());
            assert_eq!((ran.status.code(), stderr(&ran)), (Some(1), line));
            assert!(ran.stdout.is_empty(), "{ran:?}");
            assert!(bytes_under(&data) == laid, "the word changed a file");
            case.finish();
        }

        #[test]
        fn s17_a_start_behind_a_comparison_that_ended_over_a_shortened_log_is_sent_to_a_whole_copy()
        {
            let (case, main, cached, log) = shortened("lost-writes-short-ended");
            holds(&main, &cached.0[0], &log);
            let ending = HostFns {
                advise: |file| {
                    let path = advised(file)?;
                    from_the_volume(file)?;
                    match path.to_string_lossy().ends_with("-wal") {
                        true => Err(io::ErrorKind::TimedOut.into()),
                        false => Ok(true),
                    }
                },
                ..fns()
            };
            let ended = format!("the advice on the log of {}: timed out", main.display());
            refuses(&case, ending, &main, &cached.0[2], &ended);
            let stands = fs::read(log_of(&main)).expect("the log");
            assert!(stands == log, "the volume's log behind the advice");
            refuses(&case, fns(), &main, &cached.0[2], INDEX);
            case.finish();
        }

        #[test]
        fn s18_a_log_that_was_short_ahead_of_the_first_digest_earns_no_cut_and_is_refused_by_index()
        {
            short_before_digest(Checkpoint::Full);
            short_before_digest(Checkpoint::Partial);
        }

        #[test]
        fn s18_a_larger_admitted_count_on_the_second_read_earns_no_cut() {
            short_before_digest(Checkpoint::PartialAfterAdvice);
        }

        #[derive(Clone, Copy, PartialEq)]
        enum Checkpoint {
            Full,
            Partial,
            PartialAfterAdvice,
        }

        fn short_before_digest(checkpoint: Checkpoint) {
            let partial = checkpoint != Checkpoint::Full;
            let changed_index = checkpoint == Checkpoint::PartialAfterAdvice;
            ADVICES.set(0);
            let records = Records::new(if partial {
                "lost-writes-short-partial"
            } else {
                "lost-writes-short-silent"
            });
            records.commit(0..60);
            let second = rusqlite::Connection::open(&records.main).expect("a second connection");
            let emptied = second.query_row("PRAGMA main.wal_checkpoint(TRUNCATE)", [], |row| {
                row.get::<_, i64>(0)
            });
            assert_eq!(emptied, Ok(0), "a log of no byte");
            drop(second);
            let row = records.store.get(&Key::SourceCursor(support::source()));
            let row = row.expect("a read").expect("the source's row");
            let again = Expect::Version(row.version());
            let again = Transaction::new().put(row.record().clone(), again);
            records.store.commit(again).expect("the source's row again");
            let moment = records.image();
            let reader = partial.then(|| {
                let reader = rusqlite::Connection::open(&records.main).expect("a reader");
                reader
                    .execute_batch("BEGIN; SELECT count(*) FROM record")
                    .expect("a snapshot before the last four commits");
                reader
            });
            records.commit(60..64);
            if partial {
                let checkpoint = rusqlite::Connection::open(&records.main).expect("a checkpoint");
                let (admitted, copied): (u32, u32) = checkpoint
                    .query_row("PRAGMA main.wal_checkpoint(PASSIVE)", [], |row| {
                        Ok((row.get(1)?, row.get(2)?))
                    })
                    .expect("a partial checkpoint");
                assert_eq!(usize::try_from(copied).unwrap(), pages(&moment.0[1]).len());
                assert!(copied > 0 && admitted > copied);
            } else {
                pass(&records.main);
            }
            drop(reader);
            let (case, main, cached) = records.killed();
            let (kept, every) = (pages(&moment.0[1]), pages(&cached.0[1]));
            assert!(cached.0[1].starts_with(&moment.0[1]), "one log");
            let (stand, lost) = every.split_at(kept.len());
            let apart = lost.iter().all(|page| !stand.contains(page));
            assert!(apart && !kept.is_empty() && !lost.is_empty(), "{every:?}");
            let [_, mut log, _] = moment.0.clone();
            log.resize(cached.0[1].len(), 0);
            fs::write(log_of(&main), &log).expect("the volume's log");
            holds(&main, &moment.0[0], &log);
            if changed_index {
                let index = beside(&main, "-shm");
                fs::rename(&index, beside(&main, "-next-index")).expect("keep the later index");
                fs::write(index, &moment.0[2]).expect("the index admitting the prefix");
                let held =
                    [&main, &log_of(&main)].map(|path| File::open(path).expect("a held file"));
                assert_eq!(
                    tod_store_sqlite::read_held(&held[0], &held[1], &main),
                    Some(tod_store_sqlite::HeldRead::Silent)
                );
            }
            assert_eq!(tod_store_sqlite::read_pair(&main), None, "the cached pair");
            let counting = HostFns {
                advise: if changed_index {
                    |file| {
                        let main = advised(file)?;
                        if !main.to_string_lossy().ends_with("-wal") {
                            fs::rename(beside(&main, "-next-index"), beside(&main, "-shm"))?;
                        }
                        counted(file)
                    }
                } else {
                    counted
                },
                ..fns()
            };
            refuses(&case, counting, &main, &cached.0[2], INDEX);
            assert_eq!(ADVICES.get(), 2, "the first read gave no word");
            let stands = fs::read(log_of(&main)).expect("the log");
            assert!(stands == log, "the log ahead of the start and behind it");
            let found = tod_store_sqlite::read_pair(&main);
            assert_eq!(found, Some("index"), "the pair behind the advices");
            case.finish();
        }

        fn long() -> Vec<u8> {
            vec![7; 2_200_000]
        }

        const LATE: &[u8] = b"a payload behind the copy";

        fn at_the_first_range(file: &File, _: u64, length: u64) -> io::Result<()> {
            if length > 1 && CUT.with_borrow(Option::is_none) {
                CUT.set(Some(Image::of(&advised(file)?)));
            }
            Ok(())
        }

        fn copied(name: &str) -> (Case, PathBuf, [Image; 3]) {
            let case = Case::new(name);
            assert_eq!(start(&case), 0);
            let data = case.layout().data().to_path_buf();
            let stores = tod::stores::open(&data).expect("the stores open");
            let blobs = stores.blobs.ranged(Some(at_the_first_range));
            let scope = support::registered(&stores.records);
            let compartment = CompartmentId::of(scope);
            let put = |rows: &[&[u8]]| {
                let stored = blobs.put_batch(compartment, rows);
                assert_eq!(stored.map(|hashes| hashes.len()), Ok(rows.len()));
            };
            let payloads: Vec<_> = (0..20_u64).map(u64::to_be_bytes).collect();
            let rows: Vec<&[u8]> = payloads.iter().map(<[u8; 8]>::as_slice).collect();
            put(&rows[..12]);
            let main = data.join("blobs").join(format!("{scope}.db"));
            let before = Image::of(&main);
            put(&[&rows[12..], &[&long()]].concat());
            let cached = Image::of(&main);
            put(&[LATE]);
            let cut = CUT.take().expect("the files at a range");
            for n in 0..20 {
                let row = Transaction::new().put(Record::Event(event(n, scope)), Expect::Absent);
                stores.records.commit(row).expect("one event a commit");
            }
            drop((blobs, stores.records));
            let count = |image: &Image, at: usize| {
                let bytes = image.0[2][at..at + 4].try_into();
                u32::from_ne_bytes(bytes.expect("a word of the index"))
            };
            let [word, mark, frames] = [132, 96, 16].map(|at| count(&cached, at));
            assert_eq!((word, mark), (1, frames), "a copy");
            assert_eq!((count(&cut, 132), count(&cut, 96)), (1, mark), "a slice");
            assert!(count(&cut, 16) > mark, "frames behind the copy");
            assert!(before.0[0] != cached.0[0], "the copy wrote the main file");
            (case, main, [before, cached, cut])
        }

        fn reads_every_payload(case: Case, main: &Path, further: &[&[u8]]) {
            let opened = judged(&case).expect("the start comes up");
            assert_eq!(present(&opened, 0..20), (0..20).collect::<Vec<_>>());
            let compartment = CompartmentId::of(support::registered(&*opened.records));
            let payloads: Vec<_> = (0..20_u64).map(u64::to_be_bytes).collect();
            let rows = payloads.iter().map(<[u8; 8]>::as_slice);
            for bytes in rows.chain(further.iter().copied()) {
                let read = opened.blobs.get(compartment, &ContentHash::of(bytes));
                assert!(read == Ok(Some(bytes.to_vec())), "{} bytes", bytes.len());
            }
            let index = fs::read(beside(main, "-shm")).expect("the index");
            assert_eq!(index[132..136], [0; 4], "the word behind the start");
            drop(opened);
            sound(main);
            case.finish();
        }

        #[test]
        fn s20_a_start_over_a_power_cut_in_a_slice_reads_every_event_by_the_word_of_the_index() {
            for (name, ranges) in [
                ("unsynced-copy", 0),
                ("unsynced-copy-one", 1),
                ("unsynced-copy-four", 4),
            ] {
                let (case, main, [before, _, cut]) = copied(name);
                let [whole, log, index] = cut.0;
                let [mut stands, ..] = before.0;
                let synced = ranges << 18;
                stands.resize(stands.len().max(synced), 0);
                stands[..synced].copy_from_slice(&whole[..synced]);
                assert!(stands != whole, "{name}: pages of the copy are away");
                holds(&main, &stands, &log);
                Image([stands, log, index]).lay(&main);
                reads_every_payload(case, &main, &[&long(), LATE]);
            }
        }

        #[test]
        fn s20_a_start_over_a_later_range_without_an_earlier_one_reads_every_event() {
            for (name, last) in [("unsynced-copy-odd", false), ("unsynced-copy-last", true)] {
                let (case, main, [before, _, cut]) = copied(name);
                let [whole, log, index] = cut.0;
                let [mut old, ..] = before.0;
                old.resize(whole.len(), 0);
                let ranges = whole.len().div_ceil(1 << 18);
                let kept = |n: usize| if last { n + 1 == ranges } else { n % 2 == 1 };
                let mut stands = old.clone();
                let mut away = 0;
                for n in 0..ranges {
                    let range = n << 18..((n + 1) << 18).min(whole.len());
                    let differs = old[range.clone()] != whole[range.clone()];
                    if kept(n) {
                        assert!(differs && away > 0, "{name}: range {n} behind one away");
                        stands[range.clone()].copy_from_slice(&whole[range]);
                    } else {
                        away += usize::from(differs);
                    }
                }
                holds(&main, &stands, &log);
                Image([stands, log, index]).lay(&main);
                reads_every_payload(case, &main, &[&long(), LATE]);
            }
        }

        #[test]
        fn s20_a_start_over_the_whole_copy_beside_the_word_reads_every_event() {
            let (case, main, [_, _, cut]) = copied("unsynced-copy-whole");
            assert_eq!(cut.0[2][132..136], 1_u32.to_ne_bytes(), "the word");
            holds(&main, &cut.0[0], &cut.0[1]);
            cut.lay(&main);
            reads_every_payload(case, &main, &[&long(), LATE]);
        }

        #[test]
        fn s20_the_same_files_without_the_word_are_refused_by_index() {
            let (case, main, [before, _, cut]) = copied("unsynced-copy-unnamed");
            let [_, log, mut index] = cut.0;
            holds(&main, &before.0[0], &log);
            index[132..136].fill(0);
            let [stands, ..] = before.0;
            Image([stands, log, index.clone()]).lay(&main);
            refused_with(case, &main, &index, INDEX, INDEX);
        }

        #[test]
        fn s20_the_word_beside_a_log_short_of_the_copied_count_is_refused_by_index() {
            let (case, main, [_, _, cut]) = copied("unsynced-copy-short");
            let [stands, mut log, index] = cut.0;
            let half = log.len() / 2;
            log[half..].fill(0);
            holds(&main, &stands, &log);
            Image([stands, log, index.clone()]).lay(&main);
            refused_with(case, &main, &index, INDEX, INDEX);
        }

        #[test]
        fn s20_the_word_beside_no_log_is_not_read() {
            let (case, main, [_, cached, _]) = copied("unsynced-copy-no-log");
            cached.lay(&main);
            fs::remove_file(log_of(&main)).expect("the log goes");
            reads_every_payload(case, &main, &[&long()]);
        }

        const ATTACHED: &str = "@attached";

        fn attached(main: &Path) {
            let connection = rusqlite::Connection::open(main).expect("a connection");
            let no_pass = rusqlite::config::DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE;
            let set = connection.set_db_config(no_pass, true);
            assert_eq!(set, Ok(true), "a close that runs no pass");
            let read = connection.query_row("SELECT count(*) FROM record", [], |row| {
                row.get::<_, i64>(0)
            });
            assert!(read.is_ok_and(|rows| rows > 0), "the connection reads");
            let index = beside(main, "-shm");
            let table = fs::read_dir("/proc/self/fd").expect("the descriptor table");
            let shares = table.map(|entry| entry.expect("an entry")).any(|entry| {
                let info = Path::new("/proc/self/fdinfo").join(entry.file_name());
                let shared = |line: &str| line.contains(" READ ") && line.ends_with(" 128 128");
                fs::read_link(entry.path()).is_ok_and(|path| path == index)
                    && fs::read_to_string(info).is_ok_and(|info| info.lines().any(shared))
            });
            assert!(shares, "a shared record lock on byte 128 of the index");
            println!("\n{ATTACHED}");
            held();
            drop(connection);
        }

        #[test]
        fn s19_the_step_cuts_no_index_that_another_process_has_attached_and_cuts_it_behind_the_close()
         {
            if let Some((_, words)) = support::role() {
                return attached(Path::new(&words[0]));
            }
            let (case, main, _, cached) = lost_pass("lost-writes-attached", 0);
            let thread = std::thread::current();
            let name = thread.name().expect("the test case's name");
            let words = [main.to_str().expect("a path of UTF-8")];
            let mut command = support::rerun(name, "attached", case.root(), &words);
            command.stdin(Stdio::piped()).stdout(Stdio::piped());
            let mut child = command.spawn().expect("the child starts");
            let out = io::BufReader::new(child.stdout.take().expect("the child's output"));
            let mut lines = io::BufRead::lines(out);
            let mark = lines.any(|line| line.is_ok_and(|line| line == ATTACHED));
            assert!(mark, "the child holds its lock");
            let index = beside(&main, "-shm");
            let file = File::options().write(true).open(&index);
            let laid = file.and_then(|file| file.write_all_at(&cached.0[2], 0));
            laid.expect("the index of the lost pass");
            let mains = setup::every_main_file(case.layout().data()).expect("the start's list");
            let answer = fns().drop_logs(&mains);
            let kept = fs::read(&index).expect("the index") == cached.0[2];
            let uncut = tod::stores::Error::Uncut(main.clone(), io::ErrorKind::WouldBlock);
            assert_eq!(
                (answer, kept),
                (Err(uncut), true),
                "beside the child's lock"
            );
            drop(child.stdin.take());
            let ended = child.wait().expect("the child ends");
            assert_eq!(ended.code(), Some(0), "the child behind its close");
            cached.lay(&main);
            assert_eq!(fns().drop_logs(&mains), Ok(()), "behind the child's close");
            assert_eq!(fs::metadata(&index).expect("the index").len(), 3, "the cut");
            reads_every_event(case, &main);
        }

        #[test]
        fn s16_the_step_cuts_no_index_beside_a_second_handle_and_cuts_it_behind_the_close() {
            let (case, main, before, cached) = spooled("lost-writes-holder", &[]);
            fs::write(&main, &before.0[0]).expect("the volume's main file");
            let index = beside(&main, "-shm");
            fs::write(&index, &before.0[2]).expect("the index from ahead of the pass");
            VOLUME.set(vec![(index.clone(), cached.0[2].clone())]);
            let fns = HostFns {
                advise: |_| {
                    ADVICES.set(ADVICES.get() + 1);
                    VOLUME.with_borrow(|volume| {
                        let (index, bytes) = &volume[0];
                        fs::write(index, bytes)
                    })?;
                    Ok(true)
                },
                ..HostFns::system()
            };
            let data = case.layout().data().to_path_buf();
            let mains = setup::every_main_file(&data).expect("the word's list");
            let laid = bytes_under(&data);
            let holder = File::open(&main).expect("a second handle");
            let held = tod::stores::Error::Held(main.clone());
            assert_eq!(fns.drop_logs(&mains), Err(held.clone()));
            assert_eq!(ADVICES.get(), 0, "no advice beside the holder");
            assert!(bytes_under(&data) == laid, "the step changed a file");
            drop(holder);
            let met = HostFns {
                advise: |file| {
                    let path = advised(file)?;
                    if !path.to_string_lossy().ends_with("-wal") {
                        let mut options = File::options();
                        options
                            .read(true)
                            .custom_flags(tod_store_sqlite::READ_FLAGS);
                        assert!(options.open(&path).is_err(), "an open that meets the lease");
                    }
                    VOLUME.with_borrow(|volume| fs::write(&volume[0].0, &volume[0].1))?;
                    Ok(true)
                },
                ..HostFns::system()
            };
            assert_eq!(met.drop_logs(&mains), Err(held));
            let kept = fs::read(&index).expect("the index");
            assert!(kept == cached.0[2], "a cut behind a lease that an open met");
            fs::write(&index, &before.0[2]).expect("the index from ahead of the pass");
            assert_eq!(fns.drop_logs(&mains), Ok(()));
            assert_eq!(ADVICES.get(), 2, "the main file and its log");
            assert_eq!(fs::metadata(&index).expect("the index").len(), 3, "the cut");
            case.finish();
        }
    }

    #[test]
    fn s11_the_status_and_a_start_refuse_a_spool_log_with_answered_appends_behind_a_failing_frame()
    {
        const FRAME: u64 = 4_120;
        let case = Case::new("status-judged-spool-failing-frame");
        assert_eq!(start(&case), 0);
        let data = case.layout().data().to_path_buf();
        let spool = data.join("spool");
        let main = spool.join(tod_intake_spool::FILE_NAME);
        let log = log_of(&main);
        let handle = tod_intake_spool::IntakeSpool::open(&spool).expect("the spool");
        let mut ends = Vec::new();
        let ids = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j"];
        for id in ids {
            let appended = handle.append(&support::source(), &support::arrival(id));
            appended.expect("the append returns");
            ends.push(fs::metadata(&log).expect("the log").len());
        }
        let image = [&main, &log].map(|file| fs::read(file).expect("a file of the image"));
        drop(handle);
        assert!(ends[4] >= ends[3] + 2 * FRAME, "the fifth: {ends:?}");
        let byte = usize::try_from(ends[3] + FRAME + 124).expect("a place");
        let mut changed = image[1].clone();
        changed[byte] ^= 1;
        let lay = |bytes: &[u8]| {
            for (file, bytes) in [(&main, image[0].as_slice()), (&log, bytes)] {
                fs::write(file, bytes).expect("a file is laid");
                mode(file, 0o600);
            }
        };
        let kept = || {
            let files = [&main, &log].map(|file| fs::read(file).expect("a laid file"));
            files == [image[0].clone(), changed.clone()]
        };
        lay(&changed);
        let text = "whole commits stand in the spool's log behind a frame that fails; copy the data \
                    directory aside with the service stopped and run no word on this root";
        let judged = format!("spool: {}: {text}", spool.display());
        let ran = status(&case);
        let found = (ran.status.code(), stderr(&ran));
        assert_eq!(found, (Some(1), format!("{FAILED}{judged}\n")));
        assert!(kept(), "the status changed the log or the spool file");
        assert_eq!(refused(&case, "spool"), judged);
        assert!(kept(), "a start changed the log or the spool file");
        lay(&image[1]);
        assert_eq!(start(&case), 0, "a start takes the ten deliveries in");
        support::delivered(&case.layout(), &StoreClock::at(START), &ids);
        lay(&changed);
        assert_eq!(status(&case).status.code(), Some(1), "behind the take-in");
        assert!(kept(), "the status changed a file behind the take-in");
        assert_eq!(start(&case), 1, "behind the take-in");
        let unhealthy = support::unhealthy("spool");
        assert_eq!(support::status(&case.layout()), unhealthy);
        assert!(kept(), "a start changed a file behind the take-in");
        case.finish();
    }

    #[cfg(target_os = "linux")]
    mod the_word_check_on_a_stopped_root {
        use super::*;
        use std::fs::File;
        use std::os::unix::fs::{FileExt, symlink};
        use std::path::PathBuf;
        use std::sync::mpsc::RecvTimeoutError;
        use tod::stores;
        use tod_store_sqlite::{FILE_NAME, TreeFault, Trees, read_pair, read_trees};

        const PAGE: usize = 4_096;
        const PRIMARY: &str = "sqlite_autoindex_record_1";
        const LOOP: &str = "filesystem loop or indirection limit (e.g. symlink loop)";

        type Said = (Option<i32>, String, String);
        type Lay<'a> = &'a dyn Fn(&Path);
        type Edit<'a> = &'a dyn Fn(&mut [u8], usize);
        type Entry = (PathBuf, u32, u64, [i64; 4], Vec<u8>);

        fn root(name: &str) -> (Case, PathBuf, PathBuf) {
            let case = Case::new(name);
            assert_eq!(start(&case), 0);
            support::append(&case.layout(), &["a", "b", "c"]);
            assert_eq!(start(&case), 0);
            let data = case.layout().data().to_path_buf();
            let main = data.join("records").join(FILE_NAME);
            (case, data, main)
        }

        fn entries(at: &Path, into: &mut Vec<Entry>) {
            let found = fs::symlink_metadata(at).expect("an entry of the case");
            let changed = [found.ctime(), found.ctime_nsec()];
            let times = [found.mtime(), found.mtime_nsec(), changed[0], changed[1]];
            let bytes = match found.file_type() {
                kind if kind.is_file() => fs::read(at).expect("a file of the case"),
                _ => Vec::new(),
            };
            into.push((at.to_path_buf(), found.mode(), found.len(), times, bytes));
            if found.is_dir() {
                for (name, _) in support::listing(at) {
                    entries(&at.join(name), into);
                }
            }
        }

        fn unmoved(ahead: &[Entry], behind: &[Entry], ran: &dyn std::fmt::Debug) {
            let moved = ahead.iter().zip(behind).find(|(one, other)| one != other);
            assert_eq!(moved.map(|(entry, _)| &entry.0), None, "{ran:?}");
            assert_eq!(ahead.len(), behind.len(), "{ran:?}");
        }

        fn ran(case: &Case, roots: &[&Path], out: Stdio) -> Said {
            let (mut ahead, mut behind) = (Vec::new(), Vec::new());
            entries(case.root(), &mut ahead);
            let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
            command.arg("check").args(roots).stdin(Stdio::null());
            command.stdout(out).stderr(Stdio::piped());
            let ran = support::Child::start(command, "check").ended();
            entries(case.root(), &mut behind);
            unmoved(&ahead, &behind, &ran.stderr);
            let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
            (ran.status.code(), text(&ran.stdout), text(&ran.stderr))
        }

        fn said(case: &Case, root: &Path) -> Said {
            ran(case, &[root], Stdio::piped())
        }

        fn refusal(text: &str) -> Said {
            (Some(1), String::new(), format!("tod check: {text}\n"))
        }

        fn failed_read(kind: &str) -> Said {
            refusal(&format!("not judged: a read failed: {kind}"))
        }

        fn told(store: &str, read: &str) -> Said {
            refusal(&format!(
                "{store}: the main file and its log are not of one life ({read}); lay the whole directory \
                 of one copy"
            ))
        }

        fn torn(tree: &str, page: u32, class: &str, counts: [u64; 6]) -> Said {
            let [bounds, order, rowless, unreached, twice, unread] = counts;
            refusal(&format!(
                "records=torn tree={tree} page={page} class={class} bounds={bounds} order={order} rowless={rowless} \
                 unreached={unreached} twice={twice} unread={unread}"
            ))
        }

        fn counts(read: &Trees) -> [u64; 6] {
            [
                TreeFault::Bounds,
                TreeFault::Order,
                TreeFault::Rowless,
                TreeFault::Unreached,
                TreeFault::Twice,
                TreeFault::Unread,
            ]
            .map(|class| read.count(class))
        }

        fn walked(main: &Path) -> Trees {
            let log = File::open(log_of(main)).ok();
            let main = File::open(main).expect("the main file");
            read_trees(&main, log.as_ref(), &mut |_| {}).expect("a judged store")
        }

        fn lay(main: &Path, at: u64, bytes: &[u8]) {
            let file = File::options().write(true).open(main);
            let laid = file.and_then(|file| file.write_all_at(bytes, at));
            laid.expect("the bytes are laid");
        }

        fn change(main: &Path, sql: &str) {
            let changed = rusqlite::Connection::open(main).and_then(|main| main.execute_batch(sql));
            changed.expect("a change of the case");
        }

        fn lay_page(main: &Path, page: u32, image: &[u8]) {
            lay(main, u64::from(page - 1) * PAGE as u64, image);
        }

        fn image(file: &[u8], page: u32) -> Vec<u8> {
            let end = usize::try_from(page).expect("a page") * PAGE;
            file[end - PAGE..end].to_vec()
        }

        fn two(page: &[u8], at: usize) -> usize {
            usize::from(u16::from_be_bytes(page[at..at + 2].try_into().unwrap()))
        }

        fn last_pointer(leaf: &[u8]) -> usize {
            8 + 2 * (two(leaf, 3) - 1)
        }

        fn swap_last_two(leaf: &mut [u8], last: usize) {
            leaf[last - 2..last + 2].rotate_left(2);
        }

        fn insert_400_rows_of_an_unused_kind(main: &Path) {
            let kinds = RecordKind::ALL.map(RecordKind::code).into_iter();
            let kind = kinds.max().expect("a kind") + 1;
            let rows = format!(
                "WITH RECURSIVE n (id) AS (SELECT 1 UNION ALL SELECT id + 1 FROM n WHERE id < 400)
                 INSERT INTO record (kind, key, version, body)
                 SELECT {kind}, CAST(printf('%016d', id) AS BLOB), 1, zeroblob(40) FROM n;"
            );
            change(main, &rows);
        }

        fn spool(data: &Path) -> PathBuf {
            data.join("spool").join(tod_intake_spool::FILE_NAME)
        }

        fn an_older_log_beside_a_later_life(name: &str) -> (Case, PathBuf, PathBuf, Vec<u8>) {
            let (case, data, main) = root(name);
            log_a_row(&main);
            let older = fs::read(log_of(&main)).expect("the older log");
            support::append(&case.layout(), &["d"]);
            assert_eq!(start(&case), 0);
            (case, data, main, older)
        }

        fn log_a_row(main: &Path) {
            let kind = RecordKind::SourceCursor.code();
            let again = format!("UPDATE record SET version = version + 1 WHERE kind = {kind}");
            write_and_keep_the_log(main, &again);
        }

        fn pages(main: &[u8], copy: &Path, tree: &str, kind: &str) -> Vec<u32> {
            fs::write(copy, main).expect("a copy of the main file");
            let copy = rusqlite::Connection::open(copy).expect("a connection to the copy");
            let sql = "SELECT pageno FROM dbstat WHERE name = ?1 AND pagetype = ?2 ORDER BY pageno";
            let mut read = copy.prepare(sql).expect("the engine's pages");
            let found = read.query_map([tree, kind], |row| row.get(0));
            let found: Result<_, _> = found.expect("the tree's pages").collect();
            found.expect("a page")
        }

        #[test]
        fn a_whole_root_ends_at_status_0_with_the_engine_s_counts_and_moves_no_entry() {
            let (case, data, main) = root("check-whole");
            let copy = case.root().join("copy.db");
            let whole = || {
                fs::copy(&main, &copy).expect("a copy of the main file");
                if log_of(&main).exists() {
                    fs::copy(log_of(&main), log_of(&copy)).expect("a copy of the log");
                }
                let engine = rusqlite::Connection::open(&copy).expect("a connection to the copy");
                let count = |sql: &str| {
                    let count = engine.query_row(sql, [], |row| row.get::<_, i64>(0));
                    u64::try_from(count.expect("the engine's count")).expect("a count")
                };
                let rows = count("SELECT count(*) FROM record");
                let indexes = count(
                    "SELECT count(*) FROM sqlite_schema WHERE type = 'index' AND tbl_name = 'record'",
                );
                let read = walked(&main);
                assert_eq!((read.first, read.rows), (None, rows));
                let (pages, frames) = (read.pages, read.frames);
                let line = format!(
                    "check records=whole pages={pages} frames={frames} rows={rows} indexes={indexes} events=3 \
                     unheld=0 pending_unheld=0 serves=1 cursors=1 apart=0 lines=0 part=0 receipt=0 lineless=0 shared=0 \
                     operations_unheld=0 traces_unheld=0\n"
                );
                ((Some(0), line, String::new()), frames, rows)
            };
            assert!(!log_of(&main).exists(), "the service folded its log");
            let (rested, frames, rows) = whole();
            assert_eq!((said(&case, &data), frames), (rested, 0), "at rest");

            let kind = RecordKind::Note.code();
            let one = format!(
                "INSERT INTO record (kind, key, version, body) VALUES ({kind}, zeroblob(16), 1, x'00')"
            );
            write_and_keep_the_log(&main, &one);
            fs::write(beside(&main, "-shm"), [0; PAGE]).expect("an index file");
            let (logged, frames, more) = whole();
            assert_ne!(frames, 0, "a frame of the log");
            assert_eq!(more, rows + 1, "a row in the log alone");
            assert_eq!(said(&case, &data), logged, "beside a log");

            let full = File::options().write(true).open("/dev/full");
            let unwritten = ran(&case, &[&data], full.expect("the full device").into());
            assert_eq!(unwritten, refusal("standard output failed"));
            let usage = "usage: tod check <root> [<record>]\n".to_owned();
            for roots in [&[][..], &[&*data, &*data, &*data]] {
                let refused = ran(&case, roots, Stdio::piped());
                assert_eq!(refused, (Some(2), String::new(), usage.clone()));
            }
            case.finish();
        }

        #[test]
        fn a_torn_root_ends_at_status_1_with_its_lowest_faulted_page_and_the_six_counts() {
            let (case, data, main) = root("check-torn");
            let first = fs::read(&main).expect("the earlier main file");
            support::append(&case.layout(), &["d"]);
            assert_eq!(start(&case), 0);
            let later = fs::read(&main).expect("the later main file");
            fs::write(&main, first).expect("the earlier main file is laid");
            insert_400_rows_of_an_unused_kind(&main);
            let earlier = fs::read(&main).expect("the earlier main file with the case's rows");

            let copy = case.root().join("copy.db");
            let of = |tree, kind| pages(&earlier, &copy, tree, kind);
            let (rows, leaves, above) = (
                of("record", "leaf"),
                of(PRIMARY, "leaf"),
                of(PRIMARY, "internal"),
            );
            let (leaf, top, delivery) = (leaves[1], above[0], of("record_delivery", "leaf")[0]);
            assert_eq!(pages(&later, &copy, "record_delivery", "leaf"), [delivery]);
            let edited = |page: u32, edit: Edit<'_>| {
                let mut image = image(&earlier, page);
                let last = last_pointer(&image);
                edit(&mut image, last);
                (page, image)
            };
            let raise_last_key = |image: &mut [u8], last: usize| {
                let cell = two(image, last);
                let key = image[cell..].iter().position(|byte| *byte == b'0');
                image[cell + key.expect("the last cell's key")] = b'9';
            };
            let drop_last_cell = |image: &mut [u8], _: usize| image[4] -= 1;
            let lead_last_child_to_first = |image: &mut [u8], _: usize| {
                let first = two(image, 12);
                image.copy_within(first..first + 4, 8);
            };
            let clear_type = |image: &mut [u8], _: usize| image[0] = 0;
            let laid = [
                (
                    "record_delivery",
                    "rowless",
                    &[delivery][..],
                    (delivery, image(&later, delivery)),
                ),
                (PRIMARY, "order", &[leaf], edited(leaf, &swap_last_two)),
                (PRIMARY, "bounds", &[leaf], edited(leaf, &raise_last_key)),
                (PRIMARY, "unreached", &rows, edited(leaf, &drop_last_cell)),
                (
                    PRIMARY,
                    "twice",
                    &leaves[..1],
                    edited(top, &lead_last_child_to_first),
                ),
                (PRIMARY, "unread", &[top], edited(top, &clear_type)),
                (
                    "table",
                    "order",
                    &[rows[1]],
                    edited(rows[1], &swap_last_two),
                ),
            ];
            for (tree, class, lowest, (page, image)) in laid {
                for suffix in ["-wal", "-shm"] {
                    let _ = fs::remove_file(beside(&main, suffix));
                }
                fs::write(&main, &earlier).expect("the earlier main file is laid");
                log_a_row(&main);
                lay_page(&main, page, &image);
                assert_eq!(read_pair(&main), None, "{class}: the four reads are silent");
                let read = walked(&main);
                let first = read.first.expect("a fault").page;
                assert!(
                    read.frames > 0 && lowest.contains(&first),
                    "{class}: {read:?}"
                );
                let line = torn(tree, first, class, counts(&read));
                assert_eq!(said(&case, &data), line, "{class}");
            }

            let other = case.root().join("other");
            drop(stores::create(&other).expect("a root with no row"));
            assert_eq!(said(&case, &other).0, Some(0), "no row: the control");
            let empty = other.join("records").join(FILE_NAME);
            assert!(!log_of(&empty).exists(), "the main file holds each page");
            let bytes = fs::read(&empty).expect("the main file with no row");
            let table = pages(&bytes, &copy, "record", "leaf")[0];
            let mut full = vec![0; PAGE];
            let mut end = PAGE;
            for rowid in 1..=682_u16 {
                let [high, low] = (rowid << 1).to_be_bytes();
                let cell = match high {
                    0 => vec![1, low >> 1, 1],
                    _ => vec![1, high | 0x80, low >> 1, 1],
                };
                end -= cell.len();
                full[end..end + cell.len()].copy_from_slice(&cell);
                let pointer = 6 + 2 * usize::from(rowid);
                full[pointer..pointer + 2].copy_from_slice(&(end as u16).to_be_bytes());
            }
            full[0] = 13;
            full[3..5].copy_from_slice(&682_u16.to_be_bytes());
            full[5..7].copy_from_slice(&(end as u16).to_be_bytes());
            lay_page(&empty, table, &full);
            assert_eq!(read_pair(&empty), None, "682 cells: the four reads");
            let line = torn("table", table, "unread", [0, 0, 0, 0, 0, 1]);
            assert_eq!(said(&case, &other), line, "682 cells");
            case.finish();
        }

        #[test]
        fn a_row_with_a_link_after_its_last_overflow_page_is_torn() {
            let case = Case::new("check-overflow-end");
            let data = case.root().join("data");
            drop(stores::create(&data).expect("a root with no rows"));
            let main = data.join("records").join(FILE_NAME);
            change(
                &main,
                "INSERT INTO record (kind, key, version, body) VALUES (1, x'01', 1, zeroblob(16000))",
            );
            assert_eq!(said(&case, &data).0, Some(0));
            let file = fs::read(&main).expect("the main file");
            let copy = case.root().join("copy.db");
            let chain = pages(&file, &copy, "record", "overflow");
            let end = chain
                .into_iter()
                .find(|&page| image(&file, page)[..4] == [0; 4])
                .expect("the last overflow page");
            lay(&main, u64::from(end - 1) * PAGE as u64, &end.to_be_bytes());
            let (status, out, err) = said(&case, &data);
            assert_eq!((status, out.as_str()), (Some(1), ""), "{err}");
            assert!(err.starts_with("tod check: records=torn "), "{err}");
            case.finish();
        }

        #[test]
        fn a_root_torn_on_two_pages_ends_with_the_lower_page_and_its_tree() {
            let (case, data, main) = root("check-torn-twice");
            insert_400_rows_of_an_unused_kind(&main);
            let whole = fs::read(&main).expect("the main file with the case's rows");
            let copy = case.root().join("copy.db");
            let rows = pages(&whole, &copy, "record", "leaf");
            let low = pages(&whole, &copy, PRIMARY, "leaf")[1];
            let high = rows[rows.len() - 1];
            assert!(low < high, "an index leaf below a table leaf: {low} {high}");
            log_a_row(&main);
            for page in [low, high] {
                let mut image = image(&whole, page);
                let last = last_pointer(&image);
                swap_last_two(&mut image, last);
                lay_page(&main, page, &image);
            }
            assert_eq!(read_pair(&main), None, "the four reads are silent");
            let read = walked(&main);
            assert!(
                read.frames > 0 && read.count(TreeFault::Order) >= 2,
                "{read:?}"
            );
            assert_eq!(
                said(&case, &data),
                torn(PRIMARY, low, "order", counts(&read))
            );
            case.finish();
        }

        #[test]
        fn a_told_pair_of_each_store_ends_with_the_landed_text_ahead_of_the_walk() {
            let (case, data, main, older) = an_older_log_beside_a_later_life("check-told");
            fs::write(log_of(&main), older).expect("the older log is laid");
            assert!(walked(&main).first.is_some(), "the reader finds a fault");
            assert_eq!(said(&case, &data), told("records", "rows"));
            fs::remove_file(log_of(&main)).expect("the older log is taken away");
            for (store, main) in [("blobs", compartment(&case)), ("spool", spool(&data))] {
                lay_an_older_main_file_beside_the_log_of_a_later_life(&main);
                assert_eq!(said(&case, &data), told(store, "cover"));
                fs::remove_file(log_of(&main)).expect("the later log is taken away");
            }
            assert_eq!(said(&case, &data).0, Some(0), "the control");
            case.finish();
        }

        #[test]
        fn told_pairs_of_three_stores_end_with_the_name_of_the_one_a_start_lists_first() {
            let (case, data, main, older) = an_older_log_beside_a_later_life("check-told-first");
            let (blobs, spool) = (compartment(&case), spool(&data));
            for store in [&blobs, &spool] {
                lay_an_older_main_file_beside_the_log_of_a_later_life(store);
            }
            fs::write(log_of(&main), older).expect("the older log is laid");
            for (store, read, main) in [
                ("blobs", "cover", &blobs),
                ("records", "rows", &main),
                ("spool", "cover", &spool),
            ] {
                assert_eq!(said(&case, &data), told(store, read));
                fs::remove_file(log_of(main)).expect("the told log is taken away");
            }
            assert_eq!(said(&case, &data).0, Some(0), "the control");
            case.finish();
        }

        #[test]
        fn a_held_a_marked_an_absent_and_a_linked_root_end_each_with_its_line() {
            let (case, data, main) = root("check-closed");
            log_a_row(&main);
            let lease = stores::lock(&data).expect("the case's lease");
            let held = "tod check: the root is not stopped: another process holds its lease\n";
            let held = (Some(3), String::new(), held.to_owned());
            assert_eq!(said(&case, &data), held);
            drop(lease);
            let whole = said(&case, &data);
            assert_eq!(whole.0, Some(0), "the control");

            let alias = case.root().join("alias");
            symlink(&data, &alias).expect("a link to the root");
            let beside_root = case.layout().tod().join("restoring");
            let beside_link = case.root().join("restoring");
            for (mark, root) in [
                (&beside_root, &data),
                (&beside_root, &alias),
                (&beside_link, &alias),
            ] {
                fs::write(mark, "").expect("the mark");
                let marked = refusal("the stores did not open");
                assert_eq!(said(&case, root), marked, "{mark:?} {root:?}");
                fs::remove_file(mark).expect("the mark is removed");
                assert_eq!(said(&case, root), whole, "behind the mark's removal");
            }

            let (other, aside) = (case.root().join("other"), case.root().join("aside"));
            drop(stores::create(&other).expect("another root"));
            let moves = |from: &Path, to: &Path| fs::rename(from, to).expect("a directory moves");
            let exchange = || {
                moves(&data, &aside);
                moves(&other, &data);
            };
            let restore = || {
                moves(&data, &other);
                moves(&aside, &data);
            };
            let mark_root = || fs::write(&beside_root, "").expect("the mark beside the root");
            let unmark_root = || fs::remove_file(&beside_root).expect("the mark is removed");
            let mark_link = || fs::write(&beside_link, "").expect("the mark beside the link");
            let unmark_link = || fs::remove_file(&beside_link).expect("the mark is removed");
            let (stood, calls) = stepped(&case, &alias, &[]);
            assert_eq!(stood, whole, "through a link: the control");
            let lock = calls.iter().position(|(call, _)| *call == libc::SYS_flock);
            let ahead = &calls[..lock.expect("the lock")];
            let marks = count(ahead, libc::SYS_statx, "/restoring");
            let behind_the_lock = (libc::SYS_statx, "/restoring", marks + 1);
            let (stood, calls) = stepped(&case, &data, &[]);
            assert_eq!(stood, whole, "the control");
            let opened =
                |(call, path): &Called| *call == libc::SYS_openat && path.ends_with("/records");
            let opened = calls.iter().position(opened).expect("the open of records");
            let listed = last(&calls[..opened], libc::SYS_statx, "/spool");
            let end = (libc::SYS_exit_group, "", 1);
            let rows: [(&str, &PathBuf, [Act<'_>; 2]); 4] = [
                (
                    "a mark beside a link's target, laid behind the lock",
                    &alias,
                    [(behind_the_lock, &mark_root), (end, &unmark_root)],
                ),
                (
                    "a mark beside a link, laid behind the lock",
                    &alias,
                    [(behind_the_lock, &mark_link), (end, &unmark_link)],
                ),
                (
                    "another root at the name behind the lock",
                    &data,
                    [(behind_the_lock, &exchange), (end, &restore)],
                ),
                (
                    "another root at the name behind the list",
                    &data,
                    [(listed, &exchange), (end, &restore)],
                ),
            ];
            for (name, root, acts) in rows {
                let (closed, _) = stepped(&case, root, &acts);
                assert_eq!(closed, refusal("the stores did not open"), "{name}");
            }

            let failed = |kind| refusal(&format!("the stores did not open: the root: {kind}"));
            let absent = said(&case, &case.root().join("absent"));
            assert_eq!(absent, failed("entity not found"));
            mode(&data, 0o770);
            assert_eq!(said(&case, &data), failed("permission denied"));
            mode(&data, 0o700);
            let records = data.join("records");
            moves(&records, &aside);
            symlink(other.join("records"), &records).expect("a link at records");
            assert_eq!(said(&case, &data), failed("not a directory"));
            case.finish();
        }

        #[test]
        fn a_root_that_is_not_judged_ends_at_status_1_with_its_reason() {
            let (case, data, main) = root("check-unjudged");
            let rested = fs::read(&main).expect("the main file at rest");
            log_a_row(&main);
            let logged = fs::read(log_of(&main)).expect("the log");
            let aside = case.root().join("aside");
            let link = |path: &Path| {
                fs::rename(path, &aside).expect("the file moves");
                symlink(&aside, path).expect("a link at its name");
            };
            let pipe = |path: &Path| {
                fs::remove_file(path).expect("the file goes");
                let made = Command::new("mkfifo").arg(path).status();
                assert!(made.expect("mkfifo runs").success(), "a pipe at its name");
            };
            let read_failed = |kind: &str| format!("a read failed: {kind}");
            let rows: [(&str, Lay<'_>); 14] = [
                ("no record store", &|main| fs::remove_file(main).unwrap()),
                ("page size 8192", &|main| lay(main, 16, &[0x20, 0])),
                ("page size 65536", &|main| lay(main, 16, &[0, 1])),
                ("layout 3", &|main| {
                    let back = "DROP INDEX record_at_restart_bound; \
                                ALTER TABLE record DROP COLUMN at_restart_bound; \
                                PRAGMA user_version = 3; UPDATE meta SET layout = 3;";
                    change(main, back);
                }),
                ("the first page", &|main| lay(main, 68, &[0; 4])),
                ("the first page", &|main| {
                    fs::remove_file(log_of(main)).unwrap();
                    assert_eq!(rested[24..28], rested[92..96], "the change counters");
                    let more = u32::try_from(rested.len() / PAGE + 1).unwrap();
                    lay(main, 28, &more.to_be_bytes());
                }),
                ("the schema page", &|main| {
                    change(main, "DROP INDEX record_wait_task");
                }),
                ("the log", &|main| {
                    fs::write(log_of(main), [0; PAGE]).unwrap();
                }),
                (&read_failed("unexpected end of file"), &|main| {
                    fs::write(main, "ten bytes.").unwrap();
                }),
                (&read_failed(LOOP), &|main| link(&log_of(main))),
                (&read_failed(LOOP), &link),
                (&read_failed("invalid input parameter"), &|main| {
                    pipe(&log_of(main));
                }),
                (&read_failed("invalid input parameter"), &pipe),
                (&read_failed("invalid input parameter"), &|main| {
                    fs::remove_file(log_of(main)).unwrap();
                    fs::create_dir(log_of(main)).unwrap();
                }),
            ];
            for (reason, unjudge) in rows {
                for suffix in ["", "-wal", "-shm"] {
                    let _ = fs::remove_file(beside(&main, suffix));
                }
                fs::write(&main, &rested).expect("the main file");
                fs::write(log_of(&main), &logged).expect("the log");
                assert_eq!(said(&case, &data).0, Some(0), "{reason}: the control");
                unjudge(&main);
                let line = format!("not judged: {reason}");
                assert_eq!(said(&case, &data), refusal(&line), "{reason}");
            }
            let bare = case.root().join("bare");
            fs::create_dir(&bare).expect("a directory of no store");
            mode(&bare, 0o700);
            assert_eq!(said(&case, &bare), refusal("not judged: no record store"));
            case.finish();
        }

        #[test]
        fn a_main_file_none_may_write_is_walked() {
            let (case, data, main) = root("check-files");
            log_a_row(&main);
            let whole = said(&case, &data);
            assert_eq!(whole.0, Some(0), "the control");
            mode(&main, 0o400);
            assert_eq!(said(&case, &data), whole, "a main file that none may write");
            case.finish();
        }

        type Called = (libc::c_long, String);
        type Moment = (libc::c_long, &'static str, usize);
        type Act<'a> = (Moment, &'a dyn Fn());

        fn count(calls: &[Called], call: libc::c_long, tail: &str) -> usize {
            let at = |(one, path): &&Called| *one == call && path.ends_with(tail);
            calls.iter().filter(at).count()
        }

        fn last(calls: &[Called], call: libc::c_long, tail: &'static str) -> Moment {
            let nth = count(calls, call, tail);
            let met = "the tracer meets each open as openat and each read of metadata as statx";
            assert!(nth > 0, "{met}: no call {call} at {tail} in {calls:?}");
            (call, tail, nth)
        }

        fn stepped(case: &Case, root: &Path, acts: &[Act<'_>]) -> (Said, Vec<Called>) {
            let stood = || {
                let mut found = Vec::new();
                entries(case.root(), &mut found);
                let directory = |entry: &&mut Entry| entry.1 & libc::S_IFMT == libc::S_IFDIR;
                for entry in found.iter_mut().filter(directory) {
                    (entry.2, entry.3) = (0, [0; 4]);
                }
                found
            };
            let ahead = stood();
            let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
            command.arg("check").arg(root).stdin(Stdio::null());
            command.stdout(Stdio::piped()).stderr(Stdio::piped());
            let traced = || {
                // SAFETY: Linux ignores the arguments behind `PTRACE_TRACEME`.
                match unsafe { libc::ptrace(libc::PTRACE_TRACEME, 0, 0_usize, 0_usize) } {
                    0 => Ok(()),
                    _ => Err(std::io::Error::last_os_error()),
                }
            };
            // SAFETY: `traced` makes one system call and allocates nothing.
            unsafe { std::os::unix::process::CommandExt::pre_exec(&mut command, traced) };
            let child = command.spawn().expect("the word under its tracer");
            let pid = libc::pid_t::try_from(child.id()).expect("a process id");
            let (ended, end) = std::sync::mpsc::channel::<()>();
            let guard = std::thread::spawn(move || {
                if end.recv_timeout(support::DEADLINE) == Err(RecvTimeoutError::Timeout) {
                    // SAFETY: `ended` drops ahead of the wait that reaps the word, so `pid` still names it here.
                    unsafe { libc::kill(pid, libc::SIGKILL) };
                }
            });
            let go = |request, data: libc::c_int| {
                let data = usize::try_from(data).expect("a request's data");
                // SAFETY: Each request passed to `go` takes a null address and an integer as its data.
                let gone = unsafe { libc::ptrace(request, pid, 0_usize, data) };
                assert_eq!(gone, 0, "{}", std::io::Error::last_os_error());
            };
            let stop = || {
                let mut status = 0;
                // SAFETY: `status` is a live `c_int` that `waitpid` writes.
                let waited = unsafe { libc::waitpid(pid, &raw mut status, 0) };
                assert_eq!(waited, pid, "{}", std::io::Error::last_os_error());
                assert!(libc::WIFSTOPPED(status), "a stop: {status:#x}");
                libc::WSTOPSIG(status)
            };
            assert_eq!(stop(), libc::SIGTRAP, "the stop behind the exec");
            let marks = libc::PTRACE_O_TRACESYSGOOD | libc::PTRACE_O_EXITKILL;
            go(libc::PTRACE_SETOPTIONS, marks);
            let memory = File::open(format!("/proc/{pid}/mem")).expect("the word's memory");
            let (mut calls, mut left) = (Vec::new(), acts);
            loop {
                go(libc::PTRACE_SYSCALL, 0);
                assert_eq!(stop(), libc::SIGTRAP | 0x80, "the entry of a call");
                let line = fs::read_to_string(format!("/proc/{pid}/syscall"));
                let line = line.expect("the call and its arguments");
                let mut words = line.split(' ');
                let call = words.next().and_then(|call| call.parse().ok());
                let call: libc::c_long = call.expect("the call's number");
                let path = match call {
                    libc::SYS_openat | libc::SYS_statx => {
                        let at = words.nth(1).and_then(|at| at.strip_prefix("0x"));
                        let at = at.and_then(|at| u64::from_str_radix(at, 16).ok());
                        let mut text = [0; 4_096];
                        let _ = memory.read_at(&mut text, at.expect("the path's address"));
                        let path = std::ffi::CStr::from_bytes_until_nul(&text).expect("a path");
                        path.to_str().expect("a path of the case").to_owned()
                    }
                    libc::SYS_exit_group => break,
                    _ => String::new(),
                };
                let before = calls.len();
                calls.push((call, path));
                if let [((at, tail, nth), act), behind @ ..] = left {
                    let met = |calls: &[Called]| count(calls, *at, tail);
                    if met(&calls) == *nth && met(&calls[..before]) < *nth {
                        act();
                        left = behind;
                    }
                }
                go(libc::PTRACE_SYSCALL, 0);
                assert_eq!(stop(), libc::SIGTRAP | 0x80, "the end of a call");
            }
            let at_the_end = |(moment, _): &&Act<'_>| moment.0 == libc::SYS_exit_group;
            left.iter().filter(at_the_end).for_each(|(_, act)| act());
            let missed = left.iter().find(|act| !at_the_end(act));
            go(libc::PTRACE_DETACH, 0);
            drop(ended);
            guard.join().expect("the guard of the word");
            let ran = child.wait_with_output().expect("the word's end");
            let missed = missed.map(|(moment, _)| *moment);
            assert_eq!(missed, None, "a moment that never came: {calls:?}");
            unmoved(&ahead, &stood(), &ran);
            let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("a line");
            let said = (ran.status.code(), text(ran.stdout), text(ran.stderr));
            (said, calls)
        }

        #[test]
        fn the_word_reads_the_directory_it_opened_at_records_and_tells_what_took_its_place() {
            let (case, data, main) = root("check-exchanged");
            let rested = fs::read(&main).expect("the main file at rest");
            log_a_row(&main);
            let logged = fs::read(log_of(&main)).expect("a log of its life");
            fs::write(&main, &rested).expect("the main file at rest");
            for suffix in ["-wal", "-shm"] {
                fs::remove_file(beside(&main, suffix)).expect("the log and its index go");
            }
            let (records, aside) = (data.join("records"), case.root().join("aside"));
            let other = case.root().join("other");
            drop(stores::create(&other).expect("a whole store with no row"));
            let another = said(&case, &other);
            let other = other.join("records");
            let moves = |from: &Path, to: &Path| fs::rename(from, to).expect("a directory moves");
            let exchange = || {
                moves(&records, &aside);
                moves(&other, &records);
            };
            let restore = || {
                moves(&records, &other);
                moves(&aside, &records);
            };
            let link = || {
                moves(&records, &aside);
                symlink(&other, &records).expect("a link at records");
            };
            let unlink = || {
                fs::remove_file(&records).expect("the link goes");
                moves(&aside, &records);
            };
            let log = || fs::write(log_of(&main), &logged).expect("a log is laid");
            let unlog = || fs::remove_file(log_of(&main)).expect("the log goes");
            let index = || fs::write(beside(&main, "-shm"), [0; PAGE]).expect("an index file");
            let unindex = || fs::remove_file(beside(&main, "-shm")).expect("the index file goes");

            let (whole, calls) = stepped(&case, &data, &[]);
            assert_eq!(whole, said(&case, &data), "the control");
            assert_eq!((whole.0, another.0), (Some(0), Some(0)));
            assert_ne!(whole, another, "the two stores read otherwise");
            let last = |call, tail| last(&calls, call, tail);
            let opened =
                |(call, path): &Called| *call == libc::SYS_openat && path.ends_with("/records");
            let opened = calls.iter().position(opened).expect("the open of records");
            let listed = self::last(&calls[..opened], libc::SYS_statx, "/spool");
            let main_opens = last(libc::SYS_openat, FILE_NAME);
            let log_opens = last(libc::SYS_openat, "store.db-wal");
            let second_look = last(libc::SYS_statx, FILE_NAME);
            let end = (libc::SYS_exit_group, "", 1);
            let changed = refusal("not judged: a file changed under the walk");
            let linked = failed_read(LOOP);
            let rows: [(&str, [Act<'_>; 2], &Said); 6] = [
                (
                    "another store for the time of the opens",
                    [(main_opens, &exchange), (second_look, &restore)],
                    &whole,
                ),
                (
                    "another store from the opens on",
                    [(main_opens, &exchange), (end, &restore)],
                    &changed,
                ),
                (
                    "a link behind the list",
                    [(listed, &link), (end, &unlink)],
                    &linked,
                ),
                (
                    "a log for the time of the opens",
                    [(log_opens, &log), (second_look, &unlog)],
                    &changed,
                ),
                (
                    "a log from the second look on",
                    [(second_look, &log), (end, &unlog)],
                    &changed,
                ),
                (
                    "an index file from the second look on",
                    [(second_look, &index), (end, &unindex)],
                    &changed,
                ),
            ];
            let mut wrong = Vec::new();
            for (name, acts, line) in rows {
                let (said, _) = stepped(&case, &data, &acts);
                if said != *line {
                    wrong.push((name, said));
                }
            }
            assert!(wrong.is_empty(), "{wrong:#?}");

            let away = || moves(&records, &aside);
            let back = || moves(&aside, &records);
            let none = refusal("not judged: no record store");
            away();
            assert_eq!(said(&case, &data), none, "no directory at records");
            let first_look = (libc::SYS_statx, FILE_NAME, 1);
            let acts: [Act<'_>; 2] = [(first_look, &back), (end, &away)];
            let (late, _) = stepped(&case, &data, &acts);
            assert_eq!(late, changed, "a directory laid behind the open of records");
            back();

            fs::remove_file(&main).expect("the main file goes");
            let (absent, calls) = stepped(&case, &data, &[]);
            assert_eq!(absent, none, "no main file");
            let lay_main = || fs::write(&main, &rested).expect("a main file is laid");
            let unlay_main = || fs::remove_file(&main).expect("the main file goes");
            let walk_opens = self::last(&calls, libc::SYS_openat, FILE_NAME);
            let looks = self::last(&calls, libc::SYS_statx, FILE_NAME).2;
            let next_look = (libc::SYS_statx, FILE_NAME, looks + 1);
            let acts: [Act<'_>; 2] = [(walk_opens, &lay_main), (next_look, &unlay_main)];
            let (brief, _) = stepped(&case, &data, &acts);
            assert_eq!(brief, changed, "a main file for the time of its open");
            lay_main();

            lay_an_older_main_file_beside_the_log_of_a_later_life(&main);
            let (first, calls) = stepped(&case, &data, &[]);
            assert_eq!(first, told("records", "cover"));
            let four_reads = self::last(&calls, libc::SYS_statx, FILE_NAME);
            let acts: [Act<'_>; 2] = [(four_reads, &exchange), (end, &restore)];
            let (again, _) = stepped(&case, &data, &acts);
            assert_eq!(again, first, "another store for the time of the four reads");

            away();
            lay_an_older_main_file_beside_the_log_of_a_later_life(&spool(&data));
            assert_eq!(said(&case, &data), told("spool", "cover"));
            case.finish();
        }

        #[test]
        fn an_entry_that_is_no_file_at_a_name_of_a_listed_store_is_a_failed_read() {
            let (case, data, main) = root("check-silenced");
            let (compartment, spool) = (compartment(&case), spool(&data));
            log_a_row(&main);
            assert_eq!(said(&case, &data).0, Some(0), "the control");
            let no_file = failed_read("invalid input parameter");
            let linked = failed_read(LOOP);
            let own = beside(&main, "-shm");
            fs::remove_file(&own).expect("the index file goes");
            assert_eq!(said(&case, &data).0, Some(0), "no index file");
            symlink("absent", &own).expect("a link at the index's name");
            assert_eq!(said(&case, &data), linked, "records: a link");
            fs::remove_file(&own).expect("the link goes");
            fs::create_dir(&own).expect("a directory at the index's name");
            assert_eq!(read_pair(&main), None, "the four reads are silent");
            assert_eq!(said(&case, &data), no_file, "records: a directory");

            for (store, main) in [("blobs", &compartment), ("spool", &spool)] {
                lay_an_older_main_file_beside_the_log_of_a_later_life(main);
                let told = said(&case, &data);
                assert!(told.2.contains("(cover)"), "{store}: {told:?}");
                fs::remove_dir(&own).expect("the record store's directory goes");
                assert_eq!(said(&case, &data), told, "{store}: told alone");
                let index = beside(main, "-shm");
                let _ = fs::remove_file(&index);
                fs::create_dir(&index).expect("a directory at the index's name");
                assert_eq!(read_pair(main), None, "{store}: the four reads");
                assert_eq!(said(&case, &data), no_file, "{store}: the index");
                fs::remove_dir(&index).expect("the directory goes");
                fs::remove_file(log_of(main)).expect("the later log is taken away");
                fs::create_dir(log_of(main)).expect("a directory at the log's name");
                assert_eq!(said(&case, &data), no_file, "{store}: the log");
                fs::remove_dir(log_of(main)).expect("the directory goes");
                let aside = case.root().join("aside");
                fs::rename(main, &aside).expect("the main file moves");
                fs::create_dir(main).expect("a directory at the main file's name");
                assert_eq!(said(&case, &data), no_file, "{store}: the main file");
                fs::remove_dir(main).expect("the directory goes");
                fs::rename(&aside, main).expect("the main file is back");
                assert_eq!(said(&case, &data).0, Some(0), "{store}: the control");
                fs::create_dir(&own).expect("a directory at the record store's index");
            }
            let aside = case.root().join("aside");
            fs::rename(&main, &aside).expect("the main file moves");
            symlink(&aside, &main).expect("a link at the main file's name");
            fs::create_dir(beside(&compartment, "-shm")).expect("an earlier failure");
            assert_eq!(read_pair(&compartment), None, "the four reads are silent");
            assert_eq!(said(&case, &data), linked, "the record store's own failure");
            fs::remove_file(&main).expect("the link goes");
            let none = refusal("not judged: no record store");
            assert_eq!(said(&case, &data), none, "a directory beside no main file");
            case.finish();
        }

        #[test]
        fn a_rollback_journal_beside_a_listed_main_file_is_not_judged() {
            let (case, data, main) = root("check-journal");
            let (compartment, spool) = (compartment(&case), spool(&data));
            log_a_row(&main);
            let (whole, calls) = stepped(&case, &data, &[]);
            assert_eq!(whole.0, Some(0), "the control");
            let journal = refusal("not judged: a rollback journal");
            for main in [&main, &compartment, &spool] {
                let name = beside(main, "-journal");
                fs::write(&name, "").expect("an empty file at the journal's name");
                assert_eq!(said(&case, &data), journal, "{name:?}: an empty file");
                fs::remove_file(&name).expect("the file goes");
                symlink("absent", &name).expect("a link at the journal's name");
                assert_eq!(said(&case, &data), journal, "{name:?}: a link to nothing");
                fs::remove_file(&name).expect("the link goes");
            }
            let name = beside(&main, "-journal");
            let lay = || fs::write(&name, "").expect("a journal");
            let clear = || fs::remove_file(&name).expect("the journal goes");
            let second_look = last(&calls, libc::SYS_statx, FILE_NAME);
            let acts: [Act<'_>; 2] = [(second_look, &lay), ((libc::SYS_exit_group, "", 1), &clear)];
            let changed = refusal("not judged: a file changed under the walk");
            assert_eq!(stepped(&case, &data, &acts).0, changed, "under the walk");

            lay();
            let index = beside(&spool, "-shm");
            let _ = fs::remove_file(&index);
            fs::create_dir(&index).expect("a directory at the index's name");
            let no_file = failed_read("invalid input parameter");
            assert_eq!(said(&case, &data), no_file, "a failed open and a journal");
            fs::remove_dir(&index).expect("the directory goes");
            lay_an_older_main_file_beside_the_log_of_a_later_life(&spool);
            assert_eq!(said(&case, &data), told("spool", "cover"));
            fs::remove_file(log_of(&spool)).expect("the later log is taken away");
            fs::remove_file(&main).expect("the main file goes");
            let none = refusal("not judged: no record store");
            assert_eq!(said(&case, &data), none, "a journal beside no main file");
            case.finish();
        }

        const STEPS: [&str; 21] = [
            "if tod_store_sqlite::READ_FLAGS == 0 {\n        return Err(unopened(Some(ErrorKind::Unsupported)));\n    }",
            "if marked(root) || root.canonicalize().is_ok_and(|target| marked(&target)) {\n        return Err(unopened(None));\n    }",
            "let lock = stores::lock(root)",
            "if marked(root) || !lock.stands(root) {\n        return Err(unopened(None));\n    }",
            "let data = lock.path();",
            "if marked(&named) {\n        return Err(unopened(None));\n    }",
            "every_main_file(&named)",
            "let beneath = |main: &PathBuf| Some(data.join(main.strip_prefix(&named).ok()?));",
            "let Some(mains) = mains.filter(|_| lock.stands(&named)) else {\n        return Err(unopened(None));\n    };",
            "let records = data.join(stores::RECORDS);\n    let pinned = open_as(&records, Metadata::is_dir)?;\n    let store = pinned.as_ref().map_or(records.clone(), stores::path_of);",
            "let mains: Vec<_> = mains.into_iter().map(pin).collect();",
            "let main = store.join(tod_store_sqlite::FILE_NAME);",
            "let stamps = || stores::stamps(&main)",
            "let ahead = stamps()?;\n    let mut journal = ahead[3].is_some();",
            "for pair in &mains {\n        for suffix in [\"\", \"-wal\", \"-shm\"] {\n            opened = opened.and(open(&stores::beside(pair, suffix)).map(|_| ()));\n        }\n        if *pair != main {\n            let stands = stores::stands(&stores::beside(pair, \"-journal\")).map_err(unread);\n            journal |= matches!(stands, Ok(true));\n            opened = opened.and(stands.map(|_| ()));\n        }\n    }",
            ".read_pairs(&mains)",
            "let file = open(&main)?",
            "opened?;",
            "if journal {\n        return Err(unjudged(\"a rollback journal\"));\n    }",
            "let log = open(&stores::beside(&main, \"-wal\"))?;",
            "let walked = tod_store_sqlite::read_trees(&file, log.as_ref(), &mut each_row);\n    let across = match &walked {\n        Ok(Trees { first: None, .. }) => Some(across::read(&data, &mains, stored, &open_file)),\n        _ => None,\n    };\n    let found = across.as_ref().and_then(|read| read.as_ref().ok());\n    let refusal = found.and_then(across::Found::refusal);\n    let accounted = account.zip(found).filter(|_| refusal.is_none());\n    let accounted = accounted.map(|(account, across)| account.read(&data, across, &open_file));\n    let handle = |file: &File| file.metadata().map(|at| stores::stamp(&at)).map_err(unread);\n    let handles = [Some(handle(&file)?), log.as_ref().map(handle).transpose()?];\n    let stands = |dir: &File| stores::stands_at(dir, &records);\n    if stamps()? != ahead || handles != ahead[..2] || !pinned.as_ref().is_some_and(stands) {\n        return Err(unjudged(\"a file changed under the walk\"));\n    }",
        ];

        fn step(part: &str) -> &'static str {
            let step = STEPS.into_iter().find(|step| step.contains(part));
            step.expect("a step of the word")
        }

        fn mentions(source: &str, name: &str) -> usize {
            let code = source
                .lines()
                .filter(|line| !line.trim_start().starts_with("//"));
            let words =
                code.flat_map(|line| line.split(|c: char| !c.is_alphanumeric() && c != '_'));
            words.filter(|word| *word == name).count()
        }

        fn misplaced(main: &str) -> Option<&'static str> {
            let body = main.split_once("fn check(");
            let Some((body, _)) = body.and_then(|(_, rest)| rest.split_once("\n}")) else {
                return Some("no body");
            };
            let mut last = 0;
            for step in STEPS {
                let mut at = body.match_indices(step).map(|(at, _)| at);
                match (at.next(), at.next()) {
                    (Some(at), None) if at < last => return Some("the order"),
                    (Some(at), None) => last = at,
                    _ => return Some(step),
                }
            }
            let (second, listed) = (step("!lock.stands(root)"), step("mains.filter("));
            let uses = [
                ("root", second, 9),
                ("named", listed, 5),
                ("listed", listed, 2),
            ];
            let mut wrong = uses.into_iter().filter(|(name, step, ahead)| {
                let (_, behind) = body.split_once(step).expect("a step that stands once");
                behind.contains(name) || mentions(body, name) != *ahead
            });
            let wrong = wrong.next().map(|(name, ..)| name);
            wrong.or(body.contains("drop").then_some("drop"))
        }

        #[test]
        fn the_word_keeps_the_order_of_its_steps_and_is_the_reader_s_one_caller_by_the_sources() {
            let crates = Path::new(env!("CARGO_MANIFEST_DIR"));
            let calls = |dir: &str, call: &str| -> Vec<(String, usize)> {
                let mut found = Vec::new();
                let base = crates.join(dir);
                crate::sv_02_args_refused_line::sources(&base, &mut found);
                found.retain(|(path, _)| {
                    let beneath = Path::new(path).strip_prefix(&base);
                    let beneath = beneath.expect("a file beneath the directory");
                    !beneath.starts_with("tests") && beneath != Path::new("tests.rs")
                });
                let count = |(path, text): (String, String)| (path, text.matches(call).count());
                let found = found.into_iter().map(count);
                found.filter(|(_, count)| *count > 0).collect()
            };
            let one = |file: &str| vec![(crates.join(file).display().to_string(), 1)];
            let reader = crates.join("../tod-store-sqlite/src/trees.rs");
            let source = fs::read_to_string(&reader).expect("the reader's source");
            assert_eq!(mentions(&source, "read_trees"), 1, "the reader's own head");
            for second in [
                "pub(crate) use self::read_trees as walk_all;",
                "pub const WALK: fn(&File, Option<&File>) -> Judged<Trees> = read_trees;",
            ] {
                let source = format!("{source}{second}\n");
                assert_eq!(mentions(&source, "read_trees"), 2, "{second}");
            }
            let mut named = Vec::new();
            for (name, _) in support::listing(&crates.join("..")) {
                named.extend(calls(&format!("../{name}/src"), "read_trees"));
            }
            named.retain(|(path, _)| Path::new(path) != reader);
            let (word, library) = ("../tod/src/main.rs", "../tod-store-sqlite/src/lib.rs");
            let once = [one(word), one(library)].concat();
            assert_eq!(named, once, "the word's call, and the adapter's export");
            let library = fs::read_to_string(crates.join(library)).expect("the source");
            let export = library.split(';').find(|item| item.contains("read_trees"));
            let export = export.expect("the export").trim_start();
            assert!(export.starts_with("pub use trees::{"), "{export}");

            let main = fs::read_to_string(crates.join("src/main.rs")).expect("the source");
            let uses = mentions(&main, "check");
            assert_eq!(uses, 4, "the function, its call and two lines of text");
            let arm = "Ok(Line::Check(root, record)) => {\n            let written = check(&root, record.as_deref())";
            assert!(main.contains(arm), "the call stands in the word's arm");
            assert_eq!(misplaced(&main), None, "the order of the word's steps");
            let (head, word) = main.split_once("fn check(").expect("the function");
            let form =
                |from: &str, to: &str| format!("{head}fn check({}", word.replacen(from, to, 1));
            let [guard, lock, second, target] = [
                "READ_FLAGS",
                "let lock",
                "!lock.stands(root)",
                "marked(&named)",
            ]
            .map(step);
            let [listed, name] = ["mains.filter(", "let main = "].map(step);
            let [ahead, pairs] = ["let ahead", ".read_pairs("].map(step);
            let [file, walk] = ["let file", "let walked"].map(step);
            let (call, look) = walk.split_once("\n    ").expect("the walk, then the look");
            let unfiltered = listed.replace(".filter(|_| lock.stands(&named))", "");
            for (from, to, told) in [
                (guard, String::new(), guard),
                (second, second.replace("marked(root) || ", ""), second),
                (second, format!("{second} let other = root;"), "root"),
                (lock, format!("let given = root;\n    {lock}"), "root"),
                (target, String::new(), target),
                (target, format!("{target} let at = named.clone();"), "named"),
                (listed, unfiltered, listed),
                (listed, listed.replace("&named", "&data"), listed),
                (listed, format!("{listed} let other = &named;"), "named"),
                (listed, format!("{listed} let other = &listed;"), "listed"),
                (name, name.replace("store.join", "named.join"), name),
                (pairs, pairs.replace("mains", "listed"), pairs),
                (pairs, format!("{pairs}{pairs}"), pairs),
                (file, file.replace("main", "named"), file),
                (walk, format!("{look}\n    {call}"), walk),
                (walk, format!("{call}\n    walked?;\n    {look}"), walk),
                (walk, format!("{walk}\n    drop(lock);"), "drop"),
            ] {
                assert_eq!(misplaced(&form(from, &to)), Some(told), "{to}");
            }
            let late = form(pairs, &format!("{pairs}{ahead}")).replacen(ahead, "", 1);
            assert_eq!(misplaced(&late), Some("the order"), "a late first look");
        }

        mod across_the_stores_and_the_sink {
            use super::*;
            use std::collections::BTreeSet;
            use std::fs::DirBuilder;
            use std::os::unix::fs::DirBuilderExt;
            use tod_core::ports::blob_store::BlobStore;
            use tod_core::ports::destination::Destination;
            use tod_core::ports::intake::Intake;
            use tod_core::records::{
                ContentHash, Cost, DeliveryId, DeliveryKey, DestinationId, EffectKind, Event,
                EventId, EventKind, EventStatus, Locator, Operation, OperationId, OperationState,
                PayloadRef, Receipt, RunId, TraceEntry, TraceId, TraceKind,
            };
            use tod_destination_file::FileDestination;
            use tod_intake_spool::IntakeSpool;

            type Files = Vec<(PathBuf, Vec<u8>)>;

            struct Root {
                case: Case,
                data: PathBuf,
                main: PathBuf,
                clock: StoreClock,
                own: CompartmentId,
            }

            impl Root {
                fn new(name: &str) -> Self {
                    let root = Self::bare(name);
                    root.take(&["a", "b", "c"]);
                    root
                }

                fn bare(name: &str) -> Self {
                    let case = Case::new(name);
                    let clock = StoreClock::at(START);
                    assert_eq!(start(&case), 0);
                    let records = support::open_records(&case.layout(), &clock);
                    let own = CompartmentId::of(support::registered(&records));
                    let data = case.layout().data().to_path_buf();
                    let main = data.join("records").join(FILE_NAME);
                    let root = Self {
                        case,
                        data,
                        main,
                        clock,
                        own,
                    };
                    root.put(own, b"report");
                    root
                }

                fn put(&self, own: CompartmentId, payload: &[u8]) {
                    let put = self.stores().blobs.put(own, payload);
                    put.expect("a payload of the case");
                }

                fn take(&self, ids: &[&str]) {
                    support::append(&self.case.layout(), ids);
                    assert_eq!(start(&self.case), 0);
                }

                fn stores(&self) -> stores::Stores {
                    stores::open_on(&self.data, self.clock.host()).expect("the stores open")
                }

                fn spool(&self) -> IntakeSpool {
                    IntakeSpool::open(&self.data.join("spool")).expect("the spool opens")
                }

                fn sink(&self) -> PathBuf {
                    self.data.join("sink.jsonl")
                }

                fn blobs(&self) -> PathBuf {
                    self.data.join(format!("blobs/{}.db", self.own.scope()))
                }

                fn spooled(&self) -> PathBuf {
                    self.data.join("spool/spool.db")
                }

                /// Leaves a log that holds frames beside each store's main file.
                fn logged(&self) -> &Self {
                    let row = "UPDATE record SET version = version + 1 WHERE kind = 1";
                    let payload = "INSERT INTO blob (hash, data) VALUES (zeroblob(32), x''); \
                                   DELETE FROM blob WHERE hash = zeroblob(32)";
                    let base = "UPDATE base SET position = position + 1; \
                                UPDATE base SET position = position - 1";
                    let stores = [
                        (&self.main, row),
                        (&self.blobs(), payload),
                        (&self.spooled(), base),
                    ];
                    for (main, sql) in stores {
                        held(main, sql);
                        let log = fs::metadata(log_of(main)).expect("the log");
                        assert!(log.len() > 32, "a log with frames");
                    }
                    self
                }

                fn kept(&self, part: &str) -> Files {
                    bytes_under(&self.data.join(part))
                }

                fn lay(&self, part: &str, kept: &Files) {
                    for (file, _) in self.kept(part) {
                        fs::remove_file(file).expect("a file of the part goes");
                    }
                    for (file, bytes) in kept {
                        let _ = DirBuilder::new().mode(0o700).create(file.parent().unwrap());
                        fs::write(file, bytes).expect("a kept file is laid");
                        mode(file, 0o600);
                    }
                }

                fn commit(&self, record: Record) {
                    let records = self.stores().records;
                    let row = records.get(&record.key()).expect("a read");
                    let expect = row.map_or(Expect::Absent, |row| Expect::Version(row.version()));
                    let commit = records.commit(Transaction::new().put(record, expect));
                    commit.expect("a record of the case");
                }

                fn event(&self, draw: u128, compartment: CompartmentId, payload: &[u8]) {
                    let at = Timestamp::from_millis(START);
                    let key = DeliveryKey::new(&format!("made-{draw}")).expect("a key");
                    self.commit(Record::Event(Event::new(
                        EventId::mint(at, draw).expect("an id"),
                        DeliveryId::new(support::source(), key),
                        EventKind::new("feed.mail").expect("a kind"),
                        ContentHash::of(payload),
                        self.own.scope(),
                        compartment,
                        at,
                    )));
                }

                fn operation(&self, draw: u128, state: OperationState, receipt: Option<Receipt>) {
                    let mut operation = self.made(draw);
                    (operation.state, operation.receipt) = (state, receipt);
                    self.commit(Record::Operation(operation));
                }

                fn made(&self, draw: u128) -> Operation {
                    let (at, own) = (Timestamp::from_millis(START), self.own);
                    let task = TaskId::mint(at, draw).expect("an id");
                    let effect = EffectKind::new("report").expect("a kind");
                    let private = DestinationId::new("private").expect("a destination");
                    let id = OperationId::derive(own, task, Serves::Goal, &effect, &private);
                    let hash = ContentHash::of(b"report");
                    Operation::new(id, task, hash, private, own.scope(), own, at)
                }

                fn naming(&self, draw: u128, own: CompartmentId, payload: &[u8]) -> Operation {
                    let mut operation = self.made(draw);
                    operation.payload_hash = ContentHash::of(payload);
                    operation.compartment = own;
                    operation
                }

                fn entry(&self, draw: u128, own: CompartmentId, payload: PayloadRef) {
                    let at = Timestamp::from_millis(START);
                    self.commit(Record::TraceEntry(TraceEntry::new(
                        TraceId::mint(at, draw).expect("an id"),
                        self.made(draw).task,
                        RunId::mint(at, draw).expect("an id"),
                        TraceKind::new("step").expect("a kind"),
                        payload,
                        Cost::from_billionths(0),
                        self.own.scope(),
                        own,
                        at,
                    )));
                }

                fn undecode(&self, kind: RecordKind) {
                    let kind = kind.code();
                    let sql = format!("UPDATE record SET body = x'00' WHERE kind = {kind}");
                    change(&self.main, &sql);
                }

                fn publish(&self, draws: impl IntoIterator<Item = u128>) {
                    let sink = FileDestination::open(&self.sink()).expect("the sink opens");
                    let sent = draws.into_iter().map(|draw| {
                        let receipt = sink.deliver(&self.made(draw), b"report");
                        (draw, Some(receipt.expect("a receipt")))
                    });
                    let sent: Vec<_> = sent.collect();
                    for (draw, receipt) in sent.into_iter().rev() {
                        self.operation(draw, OperationState::Confirmed, receipt);
                    }
                }

                fn cursor(&self, source: &SourceId, position: u64) {
                    let (at, own) = (Timestamp::from_millis(START), self.own);
                    let mut cursor =
                        SourceCursor::new(source.clone(), 60_000, own.scope(), own, at);
                    cursor.position = Position::new(position).expect("a position");
                    self.commit(Record::SourceCursor(cursor));
                }

                fn passes(&self, members: &str) {
                    let read = walked(&self.main);
                    let (pages, frames, rows) = (read.pages, read.frames, read.rows);
                    let line = format!(
                        "check records=whole pages={pages} frames={frames} rows={rows} indexes=14 {members} \
                         operations_unheld=0 traces_unheld=0\n"
                    );
                    let whole = (Some(0), line, String::new());
                    assert_eq!(said(&self.case, &self.data), whole);
                    assert_eq!(self.counts(members), [0, 0], "{members}");
                }

                fn lacks(&self, members: &str, others: [usize; 2], class: &str) {
                    let [operations, traces] = others;
                    let line = refusal(&format!(
                        "{members} operations_unheld={operations} traces_unheld={traces} class={class}"
                    ));
                    assert_eq!(said(&self.case, &self.data), line);
                    assert_eq!(self.counts(members), others, "{members}");
                }

                fn refused(&self, members: &str, class: &str) {
                    let line = refusal(&format!("{members} class={class}"));
                    assert_eq!(said(&self.case, &self.data), line);
                    self.counts(members);
                }

                /// The five members that a pass holds at 0 are the adapters' counts on a copy of the root.
                fn counts(&self, members: &str) -> [usize; 2] {
                    let told =
                        ["unheld", "pending_unheld", "apart", "lineless", "shared"].map(|name| {
                            let member = members
                                .split(' ')
                                .find_map(|member| member.strip_prefix(name)?.strip_prefix('='));
                            member.expect("a member").parse::<usize>().expect("a count")
                        });
                    let copy = self.case.root().join("copy");
                    copied(&self.data, &copy);
                    assert_eq!(told, counted(&copy, &self.clock), "{members}");
                    let [operations_unheld, traces_unheld] = lacking(&copy, &self.clock);
                    fs::remove_dir_all(copy).expect("the copy goes");
                    [operations_unheld, traces_unheld]
                }
            }

            /// `lacking` returns `[operations_unheld, traces_unheld]`, counting the records whose compartment
            /// lacks the referenced payload in the copied store.
            fn lacking(copy: &Path, clock: &StoreClock) -> [usize; 2] {
                let stores = stores::open_on(copy, clock.host()).expect("the copy's stores open");
                let lacks = |own: CompartmentId, hash: &ContentHash| {
                    let held = stores.blobs.get(own, hash);
                    held.expect("a read of the payload").is_none()
                };
                let count = |kind| {
                    let rows = support::rows(&stores.records, kind);
                    let lacking = rows.iter().filter(|row| match row {
                        Record::Operation(one) => lacks(one.compartment, &one.payload_hash),
                        Record::TraceEntry(one) => match &one.payload_ref {
                            PayloadRef::Stored(hash) => lacks(one.compartment, hash),
                            PayloadRef::Fetchable { .. } => false,
                        },
                        other => panic!("{other:?} under another kind"),
                    });
                    lacking.count()
                };
                [RecordKind::Operation, RecordKind::TraceEntry].map(count)
            }

            fn task(draw: u128) -> TaskId {
                TaskId::mint(Timestamp::from_millis(START), draw).expect("an id")
            }

            /// Commits `sql` once and keeps the log that holds the commit.
            fn held(main: &Path, sql: &str) {
                let writer = rusqlite::Connection::open(main).expect("a connection of the case");
                let config = rusqlite::config::DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE;
                writer.set_db_config(config, true).expect("a held close");
                let sql = format!("BEGIN; {sql}; COMMIT");
                writer.execute_batch(&sql).expect("a commit of the case");
                writer.close().expect("the held close");
                let _ = fs::remove_file(beside(main, "-shm"));
            }

            fn copied(from: &Path, to: &Path) {
                DirBuilder::new()
                    .mode(0o700)
                    .create(to)
                    .expect("a directory of the copy");
                for (name, _) in support::listing(from) {
                    let (from, to) = (from.join(&name), to.join(&name));
                    if from.is_dir() {
                        copied(&from, &to);
                    } else {
                        fs::copy(from, to).expect("a file of the copy");
                    }
                }
            }

            fn counted(copy: &Path, clock: &StoreClock) -> [usize; 5] {
                let stores = stores::open_on(copy, clock.host()).expect("the copy's stores open");
                let mut unheld = support::events(&stores.records);
                unheld.retain(|event| {
                    let held = stores.blobs.get(event.compartment, &event.payload_hash);
                    held.expect("a read of the payload").is_none()
                });
                let pending = unheld
                    .iter()
                    .filter(|event| event.status == EventStatus::Pending);
                let pending = pending.count();
                if !copy.join("spool").exists() {
                    return [unheld.len(), pending, 0, 0, 0];
                }
                let spool = IntakeSpool::open(&copy.join("spool")).expect("the copy's spool opens");
                let mut cursors = support::rows(&stores.records, RecordKind::SourceCursor);
                cursors.retain(|row| {
                    let Record::SourceCursor(cursor) = row else {
                        panic!("a cursor")
                    };
                    let at = cursor.position.get();
                    let last = spool.last(&cursor.source).expect("the last position").get();
                    let acked = spool
                        .acked(&cursor.source)
                        .expect("the acked position")
                        .get();
                    let left = spool.left(&cursor.source).expect("the count left");
                    let nothing = acked.is_multiple_of(1 << 20) && (left > 0 || acked < last);
                    at > last || (at < acked && !nothing)
                });
                let sink = fs::read(copy.join("sink.jsonl")).expect("the copy's sink");
                let lines = sink.iter().filter(|byte| **byte == b'\n').count();
                let operations = support::rows(&stores.records, RecordKind::Operation);
                let receipts = operations.iter().filter_map(|row| match row {
                    Record::Operation(one)
                        if one.state == OperationState::Confirmed
                            && one.destination.as_str() == "private" =>
                    {
                        let receipt = one.receipt.as_ref().expect("a receipt").as_str();
                        Some(
                            receipt["line-".len()..]
                                .parse::<usize>()
                                .expect("an ordinal"),
                        )
                    }
                    _ => None,
                });
                let receipts: Vec<_> = receipts.collect();
                let lineless = receipts.iter().filter(|receipt| **receipt > lines).count();
                let distinct = receipts.iter().collect::<BTreeSet<_>>().len();
                let shared = receipts.len() - distinct;
                [unheld.len(), pending, cursors.len(), lineless, shared]
            }

            #[test]
            fn an_event_whose_payload_its_compartment_s_file_lacks_is_refused_as_payload() {
                let rest =
                    "serves=1 cursors=1 apart=0 lines=0 part=0 receipt=0 lineless=0 shared=0";
                let root = Root::new("across-payload");
                root.logged()
                    .passes(&format!("events=3 unheld=0 pending_unheld=0 {rest}"));
                let kept = root.kept("blobs");
                support::pause(&root.case.layout(), &root.clock);
                root.take(&["d"]);
                root.logged()
                    .passes(&format!("events=4 unheld=0 pending_unheld=0 {rest}"));
                let later = root.kept("blobs");
                root.lay("blobs", &kept);
                root.refused(
                    &format!("events=4 unheld=1 pending_unheld=1 {rest}"),
                    "payload",
                );

                root.lay("blobs", &later);
                support::resume(&root.case.layout(), &root.clock);
                assert_eq!(start(&root.case), 0, "the event is handled");
                let (main, payload) = (root.blobs(), support::arrival("d"));
                let payload = payload.payload();
                let hash = support::hex(ContentHash::of(payload).as_bytes());
                change(&main, &format!("DELETE FROM blob WHERE hash = X'{hash}'"));
                let main_file = fs::read(&main).expect("the compartment's main file");
                root.logged();
                let cut = fs::metadata(log_of(&main)).expect("the log").len();
                let insert = format!(
                    "INSERT INTO blob (hash, data) VALUES (X'{hash}', X'{}')",
                    support::hex(payload)
                );
                held(&main, &insert);
                assert_eq!(
                    fs::read(&main).ok(),
                    Some(main_file),
                    "the log alone holds it"
                );
                root.passes(&format!("events=4 unheld=0 pending_unheld=0 {rest}"));
                let log = File::options().write(true).open(log_of(&main));
                log.and_then(|log| log.set_len(cut))
                    .expect("the last commit goes");
                root.refused(
                    &format!("events=4 unheld=1 pending_unheld=0 {rest}"),
                    "payload",
                );

                for file in [log_of(&main), main] {
                    fs::remove_file(file).expect("a file of the compartment goes");
                }
                root.refused(
                    &format!("events=4 unheld=4 pending_unheld=0 {rest}"),
                    "payload",
                );
                root.case.finish();
            }

            #[test]
            fn a_payload_in_the_file_of_another_compartment_alone_is_not_held() {
                let rest =
                    "serves=1 cursors=1 apart=0 lines=0 part=0 receipt=0 lineless=0 shared=0";
                let root = Root::new("across-compartments");
                let other = ScopeId::mint(Timestamp::from_millis(START), 98).expect("an id");
                let other = CompartmentId::of(other);
                for payload in [b"one", b"two"] {
                    let put = root.stores().blobs.put(other, payload);
                    put.expect("a payload of the other compartment");
                }
                root.event(1, other, b"one");
                root.logged()
                    .passes(&format!("events=4 unheld=0 pending_unheld=0 {rest}"));
                root.event(2, root.own, b"two");
                root.logged().refused(
                    &format!("events=5 unheld=1 pending_unheld=1 {rest}"),
                    "payload",
                );
                root.event(3, root.own, b"two");
                root.logged().refused(
                    &format!("events=6 unheld=2 pending_unheld=2 {rest}"),
                    "payload",
                );
                root.case.finish();
            }

            const HELD: &str = "unheld=0 pending_unheld=0 serves=1";
            const UNSENT: &str = "lines=0 part=0 receipt=0 lineless=0 shared=0";

            fn apart(
                events: usize,
                cursors: usize,
                [cursor, acked, last]: [u64; 3],
            ) -> [String; 2] {
                [
                    format!("events={events} {HELD} cursors={cursors} apart=1 {UNSENT}"),
                    format!("position cursor={cursor} acked={acked} last={last}"),
                ]
            }

            #[test]
            fn a_cursor_apart_from_the_spool_s_positions_is_refused_as_position() {
                let root = Root::bare("across-position");
                let sound =
                    |events: usize| format!("events={events} {HELD} cursors=1 apart=0 {UNSENT}");
                root.logged().passes(&sound(0));
                let unnamed = root.kept("spool");
                let base = root
                    .spool()
                    .last(&support::source())
                    .expect("the base")
                    .get();
                root.take(&["a", "b", "c"]);
                root.logged().passes(&sound(3));
                let (records, spool) = (root.kept("records"), root.kept("spool"));
                root.take(&["d"]);
                root.logged().passes(&sound(4));
                let later = root.kept("records");

                root.lay("records", &records);
                let [members, class] = apart(3, 1, [base + 3, base + 4, base + 4]);
                root.refused(&members, &class);
                root.lay("records", &later);
                root.lay("spool", &spool);
                let [members, class] = apart(4, 1, [base + 4, base + 3, base + 3]);
                root.refused(&members, &class);
                root.lay("spool", &unnamed);
                let [members, class] = apart(4, 1, [base + 4, base, base]);
                root.refused(&members, &class);

                root.lay("records", &records);
                root.lay("spool", &spool);
                support::append(&root.case.layout(), &["d", "e"]);
                root.logged().passes(&sound(3));
                let taken = base + 4;
                let acknowledge = format!(
                    "DELETE FROM delivery WHERE position <= {taken}; UPDATE source SET acked = {taken}"
                );
                held(&root.spooled(), &acknowledge);
                let [members, class] = apart(3, 1, [base + 3, base + 4, base + 5]);
                root.refused(&members, &class);
                root.case.finish();
            }

            #[test]
            fn a_cursor_that_a_start_takes_passes() {
                let root = Root::new("across-covered");
                let sound =
                    |events: usize| format!("events={events} {HELD} cursors=1 apart=0 {UNSENT}");
                support::append(&root.case.layout(), &["d", "e"]);
                root.logged().passes(&sound(3));
                let spool = root.kept("spool");
                assert_eq!(start(&root.case), 0, "both are taken in");
                root.lay("spool", &spool);
                let read = root.spool();
                let (source, ahead) = (support::source(), Position::START);
                let unread = read
                    .read(&source, ahead, 8)
                    .expect("a read")
                    .arrivals()
                    .len();
                assert_eq!(
                    unread, 2,
                    "two stored deliveries that the spool counts as unread"
                );
                drop(read);
                root.logged().passes(&sound(5));
                assert_eq!(start(&root.case), 0, "the start acknowledges both");
                let ran = word("replace-spool", &root.data, None);
                assert_eq!(ran.status.code(), Some(0), "{ran:?}");
                root.logged().passes(&sound(5));
                assert_eq!(start(&root.case), 0, "a start takes the replaced spool");
                root.case.finish();
            }

            #[test]
            fn each_stored_cursor_is_read_against_the_positions_of_its_own_source() {
                let root = Root::new("across-sources");
                change(
                    &root.spooled(),
                    "PRAGMA journal_mode=DELETE; PRAGMA page_size=512; VACUUM; PRAGMA journal_mode=WAL",
                );
                let other = SourceId::new(&"a".repeat(SourceId::MAX_LEN)).expect("a source");
                let spool = root.spool();
                for id in ["x", "y"] {
                    let append = spool.append(&other, &support::arrival(id));
                    append.expect("an append of the other source");
                }
                let last = spool.last(&other).expect("the last position");
                spool.ack(&other, last).expect("the acknowledgement");
                drop(spool);
                let last = last.get();
                root.cursor(&other, last);
                let members = format!("events=3 {HELD} cursors=2 apart=0 {UNSENT}");
                root.logged().passes(&members);
                for at in [last - 1, last + 1] {
                    root.cursor(&other, at);
                    let [members, class] = apart(3, 2, [at, last, last]);
                    root.logged().refused(&members, &class);
                }
                let own = support::source();
                let last_of_own = root.spool().last(&own).expect("the last position").get();
                root.cursor(&own, last_of_own + 1);
                let rows = "SELECT key FROM record WHERE kind = 10 ORDER BY rowid";
                let records = rusqlite::Connection::open(&root.main).expect("a connection");
                let first = records.query_row(rows, [], |row| row.get::<_, Vec<u8>>(0));
                drop(records);
                let at = match first.expect("the first cursor") == own.as_str().as_bytes() {
                    true => [last_of_own + 1, last_of_own, last_of_own],
                    false => [last + 1, last, last],
                };
                let [members, class] = apart(3, 2, at);
                let members = members.replace("apart=1", "apart=2");
                root.logged().refused(&members, &class);
                root.case.finish();
            }

            #[test]
            fn a_receipt_above_the_sink_s_whole_lines_or_on_two_operations_is_refused() {
                let rest = "events=3 unheld=0 pending_unheld=0 serves=1 cursors=1 apart=0";
                let root = Root::new("across-receipts");
                root.publish(1..=3);
                let mut elsewhere = root.made(9);
                elsewhere.destination = DestinationId::new("tracker").expect("a destination");
                elsewhere.state = OperationState::Confirmed;
                elsewhere.receipt = Some(Receipt::new("line-3").expect("a receipt"));
                root.commit(Record::Operation(elsewhere));
                root.logged().passes(&format!(
                    "{rest} lines=3 part=0 receipt=3 lineless=0 shared=0"
                ));
                let sink = fs::read(root.sink()).expect("the sink");
                let ends = sink.iter().enumerate().filter(|(_, byte)| **byte == b'\n');
                let ends: Vec<_> = ends.map(|(at, _)| at + 1).collect();
                for (length, part) in [
                    (ends[1] + 10, 10),
                    (ends[2] - 1, ends[2] - 1 - ends[1]),
                    (ends[1], 0),
                ] {
                    fs::write(root.sink(), &sink[..length]).expect("the cut sink");
                    let members =
                        format!("{rest} lines=2 part={part} receipt=3 lineless=1 shared=0");
                    root.refused(&members, &format!("receipt task={}", task(3)));
                }
                root.publish([4]);
                let members = format!("{rest} lines=3 part=0 receipt=3 lineless=0 shared=1");
                let shared = format!("shared task={}", task(4));
                root.logged().refused(&members, &shared);
                let third = || Some(Receipt::new("line-3").expect("a receipt"));
                root.operation(5, OperationState::Confirmed, third());
                root.operation(6, OperationState::Unknown, third());
                let members = format!("{rest} lines=3 part=0 receipt=3 lineless=0 shared=2");
                let shared = format!("{shared} task={}", task(5));
                root.logged().refused(&members, &shared);
                fs::write(root.sink(), &sink[..ends[0]]).expect("one line");
                let members = format!("{rest} lines=1 part=0 receipt=3 lineless=4 shared=2");
                let first = format!("receipt task={} task={}", task(3), task(2));
                root.refused(&members, &first);
                root.case.finish();
            }

            #[test]
            fn receipts_are_numbers_a_part_line_alone_passes_and_the_first_class_is_named() {
                let root = Root::new("across-ten");
                let members = |heads: &str, lines: &str| format!("{heads} {lines} shared=0");
                let rest = "events=3 unheld=0 pending_unheld=0 serves=1 cursors=1 apart=0";
                let (spool, position) = (root.kept("spool"), root.spool().last(&support::source()));
                let position = position.expect("the last position").get();
                root.publish(1..=10);
                root.operation(11, OperationState::Dispatched, None);
                let sink = fs::read(root.sink()).expect("the sink");
                let part = [&sink[..], b"{\"key\":\""].concat();
                fs::write(root.sink(), part).expect("a part line");
                let lines = "lines=10 part=8 receipt=10 lineless=0";
                root.logged().passes(&members(rest, lines));
                let ninth = sink[..sink.len() - 1]
                    .iter()
                    .rposition(|byte| *byte == b'\n');
                let ninth = ninth.expect("the ninth line's end") + 1;
                fs::write(root.sink(), &sink[..ninth]).expect("nine lines");
                let lines = "lines=9 part=0 receipt=10 lineless=1";
                root.refused(&members(rest, lines), &format!("receipt task={}", task(10)));

                root.take(&["d"]);
                root.lay("spool", &spool);
                let rest = "events=4 unheld=0 pending_unheld=0 serves=1 cursors=1 apart=1";
                let at = format!("cursor={} acked={position} last={position}", position + 1);
                root.logged()
                    .refused(&members(rest, lines), &format!("position {at}"));
                fs::remove_file(root.blobs()).expect("the compartment's file goes");
                fs::remove_file(log_of(&root.blobs())).expect("the compartment's log goes");
                let rest = "events=4 unheld=4 pending_unheld=0 serves=1 cursors=1 apart=1";
                root.refused(&members(rest, lines), &format!("payload {at}"));
                root.case.finish();
            }

            #[test]
            fn a_root_that_a_read_across_does_not_judge_ends_with_its_reason() {
                let root = Root::new("across-unjudged");
                root.publish(1..=2);
                root.logged();
                let sound = bytes_under(&root.data);
                let body = |kind: RecordKind| {
                    let kind = kind.code();
                    change(
                        &root.main,
                        &format!("UPDATE record SET body = x'00' WHERE kind = {kind}"),
                    );
                };
                let given = |receipt: Option<&str>| {
                    let receipt = receipt.map(|receipt| Receipt::new(receipt).expect("a receipt"));
                    root.operation(2, OperationState::Confirmed, receipt);
                };
                let page = |main: &Path, name: &str| {
                    let store = rusqlite::Connection::open(main).expect("a connection");
                    let sql = "SELECT rootpage FROM sqlite_schema WHERE name = ?1";
                    let page = store.query_row(sql, [name], |row| row.get::<_, u32>(0));
                    page.expect("the tree's root")
                };
                let base = page(&root.spooled(), "base");
                let source = page(&root.spooled(), "source");
                let hashes = page(&root.blobs(), "sqlite_autoindex_blob_1");
                let meta = page(&root.blobs(), "meta");
                let unchecked = |main: &Path, sql: &str| {
                    change(
                        main,
                        &format!("PRAGMA ignore_check_constraints = ON; {sql}"),
                    );
                };
                let retype = |page: u32, kind: u8| {
                    change(&root.spooled(), "PRAGMA wal_checkpoint(TRUNCATE)");
                    lay(&root.spooled(), u64::from(page - 1) * PAGE as u64, &[kind]);
                };
                let sink = root.sink();
                let spool = "the spool or the sink";
                let unread = "a read failed";
                let unspooled = || {
                    fs::remove_file(root.spooled()).unwrap();
                    fs::remove_file(log_of(&root.spooled())).unwrap();
                };
                let sunken = "UPDATE base SET position = -1";
                let bared = || {
                    fs::remove_file(root.blobs()).unwrap();
                    fs::remove_file(log_of(&root.blobs())).unwrap();
                };
                let to_base = "UPDATE source SET last = (SELECT position FROM base), \
                               acked = (SELECT position FROM base)";
                let linked = |log: PathBuf| {
                    let aside = root.case.root().join("aside");
                    fs::rename(&log, &aside).unwrap();
                    symlink(aside, log).unwrap();
                };
                let second = |lead: u32| {
                    let row = format!(
                        "DELETE FROM source; INSERT INTO base SELECT 2, position + {lead} FROM base"
                    );
                    unchecked(&root.spooled(), &row);
                };
                let same_id = |main: &Path, page: u32| {
                    change(main, "PRAGMA wal_checkpoint(TRUNCATE)");
                    let file = fs::read(main).unwrap();
                    let two = |at: usize| usize::from(u16::from_be_bytes([file[at], file[at + 1]]));
                    let start = (page as usize - 1) * two(16);
                    let (id, name) = (start + two(start + 10) + 1, main.display());
                    assert_eq!(
                        file[id], 2,
                        "the id of the second row on page {page} of {name}"
                    );
                    lay(main, id as u64, &[1]);
                };
                let rows: [(&str, &dyn Fn()); 42] = [
                    (&format!("spool: page {base}"), &|| {
                        second(1 << 20);
                        same_id(&root.spooled(), base);
                    }),
                    (&format!("blobs: page {meta}"), &|| {
                        let row = "INSERT INTO meta SELECT 2, compartment FROM meta";
                        unchecked(&root.blobs(), row);
                        same_id(&root.blobs(), meta);
                    }),
                    (&format!("spool: page {base}"), &|| {
                        unchecked(&root.spooled(), "UPDATE base SET id = 2");
                    }),
                    (&format!("blobs: page {meta}"), &|| {
                        unchecked(&root.blobs(), "UPDATE meta SET id = 2");
                    }),
                    (&format!("spool: page {base}"), &|| second(1 << 20)),
                    (&format!("spool: page {base}"), &|| second(0)),
                    (&format!("spool: page {base}"), &|| {
                        unchecked(&root.spooled(), "UPDATE base SET position = 0");
                    }),
                    (&format!("spool: page {source}"), &|| {
                        let twin = "INSERT INTO source SELECT CAST('intakf' AS BLOB), last, acked FROM source";
                        change(&root.spooled(), twin);
                        change(&root.spooled(), "PRAGMA wal_checkpoint(TRUNCATE)");
                        let main = fs::read(root.spooled()).unwrap();
                        let at = main.windows(6).position(|bytes| bytes == b"intakf");
                        lay(&root.spooled(), at.expect("the twin") as u64, b"intake");
                    }),
                    ("spool: layout 2", &|| {
                        given(None);
                        change(&root.spooled(), "PRAGMA user_version = 2");
                    }),
                    (&format!("{unread}: {LOOP}"), &|| {
                        linked(log_of(&root.spooled()));
                    }),
                    (&format!("blobs: page {meta}"), &|| {
                        let other = ScopeId::mint(Timestamp::from_millis(START), 97);
                        let other = CompartmentId::of(other.expect("an id"));
                        root.event(9, other, support::arrival("a").payload());
                        let named = format!("blobs/{}.db", other.scope());
                        let named = root.data.join(named);
                        fs::copy(root.blobs(), &named).unwrap();
                        let _ = fs::copy(log_of(&root.blobs()), log_of(&named));
                    }),
                    (&format!("blobs: page {meta}"), &|| {
                        let row = "INSERT INTO meta SELECT 2, compartment FROM meta";
                        unchecked(&root.blobs(), row);
                    }),
                    (&format!("blobs: page {hashes}"), &|| {
                        change(&root.blobs(), "DELETE FROM meta");
                    }),
                    (&format!("spool: page {base}"), &|| {
                        change(&root.spooled(), "UPDATE base SET position = position - 1");
                    }),
                    (&format!("spool: {unread}: invalid data"), &|| {
                        change(&root.spooled(), to_base);
                    }),
                    (&format!("spool: {unread}: invalid data"), &|| {
                        unchecked(&root.spooled(), "UPDATE source SET acked = last + 1");
                    }),
                    ("a stored body", &|| body(RecordKind::Event)),
                    ("a stored body", &|| body(RecordKind::SourceCursor)),
                    ("a stored body", &|| {
                        body(RecordKind::Operation);
                        fs::remove_file(&sink).unwrap();
                    }),
                    (spool, &|| {
                        change(&root.blobs(), "PRAGMA user_version = 2");
                        fs::remove_file(&sink).unwrap();
                    }),
                    (spool, &|| {
                        fs::remove_dir_all(root.data.join("spool")).unwrap()
                    }),
                    (spool, &unspooled),
                    (spool, &|| {
                        unspooled();
                        fs::remove_file(&sink).unwrap();
                    }),
                    ("blobs: layout 2", &|| {
                        change(&root.blobs(), "PRAGMA user_version = 2");
                        unchecked(&root.spooled(), sunken);
                    }),
                    (&format!("spool: page {base}"), &|| {
                        bared();
                        unchecked(&root.spooled(), sunken);
                    }),
                    (&format!("spool: page {source}"), &|| {
                        unchecked(&root.spooled(), "UPDATE source SET last = -1");
                    }),
                    (&format!("spool: {unread}: invalid data"), &|| {
                        change(&root.spooled(), "UPDATE source SET acked = 1");
                    }),
                    (&format!("spool: {unread}: invalid data"), &|| {
                        change(&root.spooled(), "UPDATE source SET last = last + 2000000");
                    }),
                    ("blobs: layout 2", &|| {
                        change(&root.blobs(), "PRAGMA user_version = 2")
                    }),
                    (&format!("{unread}: {LOOP}"), &|| {
                        linked(log_of(&root.blobs()))
                    }),
                    (&format!("blobs: page {hashes}"), &|| {
                        let short = "INSERT INTO blob (hash, data) VALUES (x'00', x'')";
                        unchecked(&root.blobs(), short);
                    }),
                    (&format!("spool: page {base}"), &|| {
                        unchecked(&root.spooled(), sunken);
                    }),
                    (&format!("spool: page {source}"), &|| {
                        unchecked(&root.spooled(), "UPDATE source SET acked = -1");
                    }),
                    (&format!("spool: page {source}"), &|| retype(source, 13)),
                    (&format!("spool: page {base}"), &|| retype(base, 10)),
                    (&format!("spool: {unread}: invalid data"), &|| {
                        change(&root.spooled(), "DELETE FROM base");
                    }),
                    ("a receipt", &|| {
                        given(None);
                        fs::remove_file(&sink).unwrap();
                        fs::create_dir(&sink).unwrap();
                    }),
                    ("a receipt", &|| {
                        given(Some("line-0"));
                        bared();
                    }),
                    ("a receipt", &|| given(Some("line-02"))),
                    ("a receipt", &|| given(Some("line-+2"))),
                    ("a receipt", &|| given(Some("row-2"))),
                    (&format!("sink: {unread}: invalid input parameter"), &|| {
                        bared();
                        fs::remove_file(&sink).unwrap();
                        fs::create_dir(&sink).unwrap();
                    }),
                ];
                for (at, (reason, unjudge)) in rows.into_iter().enumerate() {
                    let row = format!("row {at}, {reason}");
                    let _ = fs::remove_dir(&sink);
                    root.lay("", &sound);
                    let control = said(&root.case, &root.data).0;
                    assert_eq!(control, Some(0), "{row}: the control");
                    unjudge();
                    let line = refusal(&format!("not judged: {reason}"));
                    assert_eq!(said(&root.case, &root.data), line, "{row}");
                }
                let _ = fs::remove_dir(&sink);
                root.lay("", &sound);
                let primary = page(&root.main, PRIMARY);
                change(&root.main, "PRAGMA wal_checkpoint(TRUNCATE)");
                lay(&root.main, u64::from(primary - 1) * PAGE as u64, &[0]);
                fs::remove_file(&sink).expect("the sink goes");
                let (status, out, line) = said(&root.case, &root.data);
                let torn = line.starts_with("tod check: records=torn tree=");
                assert!(torn, "a torn walk ends the word: {line}");
                assert_eq!((status, out), (Some(1), String::new()));
                root.lay("", &sound);
                given(None);
                fs::remove_file(&sink).expect("the sink goes");
                fs::remove_dir_all(root.data.join("spool")).expect("the spool goes");
                root.passes(
                    "events=3 unheld=0 pending_unheld=0 serves=0 cursors=1 apart=0 lines=0 part=0 receipt=0 lineless=0 shared=0",
                );
                root.case.finish();
            }

            #[test]
            fn the_first_reason_is_told_where_two_reads_do_not_judge_a_root() {
                let root = Root::new("across-reasons");
                root.publish(1..=2);
                let members = "events=3 unheld=0 pending_unheld=0 serves=1 cursors=1 apart=0 lines=2 part=0 \
                               receipt=2 lineless=0 shared=0";
                root.logged().passes(members);
                let sound = bytes_under(&root.data);
                let unjudged = |reason: &str| refusal(&format!("not judged: {reason}"));
                let told = || said(&root.case, &root.data);

                change(&root.blobs(), "PRAGMA user_version = 2");
                assert_eq!(told(), unjudged("blobs: layout 2"), "the first read alone");
                fs::remove_file(root.sink()).expect("the sink goes");
                let neither = unjudged("the spool or the sink");
                assert_eq!(told(), neither, "the look at the two comes first");

                root.lay("", &sound);
                root.operation(2, OperationState::Confirmed, None);
                assert_eq!(told(), unjudged("a receipt"), "the third read alone");
                change(&root.spooled(), "DELETE FROM base");
                let spool = unjudged("spool: a read failed: invalid data");
                assert_eq!(told(), spool, "the second read ends first");
                root.case.finish();
            }

            #[test]
            fn a_reason_of_the_third_read_is_told_ahead_of_the_class_of_the_second() {
                let root = Root::new("across-apart");
                root.publish(1..=2);
                let own = support::source();
                let last = root.spool().last(&own).expect("the last position").get();
                root.cursor(&own, last + 1);
                let members = format!(
                    "events=3 {HELD} cursors=1 apart=1 lines=2 part=0 receipt=2 lineless=0 shared=0"
                );
                let class = format!("position cursor={} acked={last} last={last}", last + 1);
                root.logged().refused(&members, &class);
                let sound = bytes_under(&root.data);
                let unjudged = |reason: &str| refusal(&format!("not judged: {reason}"));
                let told = || said(&root.case, &root.data);

                root.operation(2, OperationState::Confirmed, None);
                assert_eq!(told(), unjudged("a receipt"), "a receipt of no form");
                root.lay("", &sound);
                fs::remove_file(root.sink()).expect("the sink goes");
                fs::create_dir(root.sink()).expect("a directory in the sink's place");
                let unread = unjudged("sink: a read failed: invalid input parameter");
                assert_eq!(told(), unread, "a sink that does not read");
                fs::remove_dir(root.sink()).expect("the directory goes");
                root.lay("", &sound);
                root.case.finish();
            }

            #[test]
            fn a_file_of_another_application_id_and_a_spool_of_another_layout_are_not_judged() {
                let root = Root::new("across-numbers");
                let members = "events=3 unheld=0 pending_unheld=0 serves=1 cursors=1 apart=0 lines=0 part=0 \
                               receipt=0 lineless=0 shared=0";
                root.logged().passes(members);
                let sound = bytes_under(&root.data);
                let rows = [
                    ("blobs: the first page", root.blobs(), "application_id = 9"),
                    (
                        "spool: the first page",
                        root.spooled(),
                        "application_id = 9",
                    ),
                    ("spool: layout 2", root.spooled(), "user_version = 2"),
                ];
                for (reason, main, number) in rows {
                    root.lay("", &sound);
                    let control = said(&root.case, &root.data).0;
                    assert_eq!(control, Some(0), "{reason}: the control");
                    change(&main, &format!("PRAGMA {number}"));
                    let line = refusal(&format!("not judged: {reason}"));
                    assert_eq!(said(&root.case, &root.data), line);
                }
                root.lay("", &sound);
                root.case.finish();
            }

            #[test]
            fn a_name_made_in_the_spool_s_directory_moves_the_look_at_the_files() {
                let root = Root::new("across-names");
                let members = "events=3 unheld=0 pending_unheld=0 serves=1 cursors=1 apart=0 lines=0 part=0 \
                               receipt=0 lineless=0 shared=0";
                root.logged().passes(members);
                let mains = tod::serve::setup::every_main_file(&root.data).expect("the main files");
                let look = || {
                    let stamps = tod::serve::across::stamps([None; 4], &root.data, &mains);
                    stamps.expect("each stamp")
                };
                let name = root.data.join("spool").join("a-name-of-no-store");
                let ahead = look();
                assert_eq!(look(), ahead, "no change");
                fs::write(&name, "made").expect("a made file");
                let made = look();
                assert_ne!(made, ahead, "a name is made");
                fs::remove_file(&name).expect("the name goes");
                assert_ne!(look(), made, "the name is gone");
                root.passes(members);
                root.case.finish();
            }

            #[test]
            fn the_reads_across_have_one_caller_by_the_sources() {
                let crates = Path::new(env!("CARGO_MANIFEST_DIR"));
                let calls = |call: &str| {
                    let mut found = Vec::new();
                    for part in ["src", "../tod-store-sqlite/src"] {
                        crate::sv_02_args_refused_line::sources(&crates.join(part), &mut found);
                    }
                    found.retain(|(path, _)| {
                        let beneath = path.rsplit_once("/src/").expect("a source").1;
                        !beneath.starts_with("tests")
                    });
                    let count = |(path, text): (String, String)| {
                        let outside = text.split("\n#[cfg(test)]\nmod tests").next().unwrap_or("");
                        let name = path.rsplit_once("/src/").expect("a source").1.to_owned();
                        (name, outside.matches(call).count())
                    };
                    let mut found: Vec<_> = found.into_iter().map(count).collect();
                    found.retain(|(_, count)| *count > 0);
                    found.sort_unstable();
                    found
                };
                let one = |name: &str| (name.to_owned(), 1);
                assert_eq!(calls("across::read("), [one("main.rs")]);
                assert_eq!(calls("across::stamps("), [one("main.rs")]);
                let read = [one("serve/across.rs"), one("trees/cells.rs")];
                assert_eq!(
                    calls("read_cells("),
                    read,
                    "the one call and the reader's own head"
                );
                let main = fs::read_to_string(crates.join("src/main.rs")).expect("the source");
                let word = main.split_once("fn check(").expect("the word's function").1;
                let word = word.split_once("\n}").expect("the function's end").0;
                let at = |text: &str| word.find(text).unwrap_or_else(|| panic!("no {text}"));
                assert!(at("across::stamps(own, &data, &mains)") < at("let ahead = stamps()?;"));
                at("stores::stamps(&main).and_then(others)");
                let counted = ("serve/across.rs".to_owned(), 2);
                let found = calls("counted(").contains(&counted);
                assert!(found, "the head and one read of the sink");
            }

            mod the_payloads_of_the_other_rows {
                use super::*;

                const ABSENT: &[u8] = b"bytes that no file holds";

                fn members(lines: usize) -> String {
                    format!(
                        "events=3 {HELD} cursors=1 apart=0 lines={lines} part=0 receipt={lines} lineless=0 shared=0"
                    )
                }

                fn stored(payload: &[u8]) -> PayloadRef {
                    PayloadRef::Stored(ContentHash::of(payload))
                }

                fn another_compartment() -> CompartmentId {
                    let id = ScopeId::mint(Timestamp::from_millis(START), 98);
                    CompartmentId::of(id.expect("an id"))
                }

                #[test]
                fn an_operation_whose_payload_its_compartment_s_file_lacks_is_refused() {
                    let root = Root::new("others-operation");
                    root.logged().passes(&members(0));
                    let earlier = root.kept("blobs");
                    root.put(root.own, b"sent");
                    let later = root.logged().kept("blobs");
                    let mut sent = root.naming(1, root.own, b"sent");
                    sent.state = OperationState::Dispatched;
                    root.commit(Record::Operation(sent.clone()));
                    root.logged().passes(&members(0));
                    root.lay("blobs", &earlier);
                    root.lacks(&members(0), [1, 0], "operation");

                    root.lay("blobs", &later);
                    let sink = FileDestination::open(&root.sink()).expect("the sink opens");
                    let receipt = sink.deliver(&sent, b"sent").expect("a receipt");
                    (sent.state, sent.receipt) = (OperationState::Confirmed, Some(receipt));
                    root.commit(Record::Operation(sent));
                    root.logged().passes(&members(1));
                    root.lay("blobs", &earlier);
                    root.lacks(&members(1), [1, 0], "operation");

                    let main = root.blobs();
                    root.logged();
                    let main_file = fs::read(&main).expect("the compartment's main file");
                    let cut = fs::metadata(log_of(&main)).expect("the log").len();
                    let [hash, bytes] =
                        [ContentHash::of(b"sent").as_bytes(), &b"sent"[..]].map(support::hex);
                    let insert =
                        format!("INSERT INTO blob (hash, data) VALUES (X'{hash}', X'{bytes}')");
                    held(&main, &insert);
                    let main_alone = fs::read(&main).expect("the compartment's main file");
                    assert_eq!(main_alone, main_file, "the log alone holds the payload");
                    root.passes(&members(1));
                    let log = File::options().write(true).open(log_of(&main));
                    let shortened = log.and_then(|log| log.set_len(cut));
                    shortened.expect("the last commit goes");
                    root.lacks(&members(1), [1, 0], "operation");
                    root.case.finish();
                }

                #[test]
                fn an_operation_is_read_in_each_state() {
                    let root = Root::new("others-states");
                    let states = [
                        OperationState::Intended,
                        OperationState::Dispatched,
                        OperationState::Confirmed,
                        OperationState::Unknown,
                        OperationState::Failed,
                    ];
                    let sound = bytes_under(&root.data);
                    let commit = |draw: u128, state: OperationState| {
                        let mut operation = root.naming(draw, root.own, ABSENT);
                        let tracker = DestinationId::new("tracker").expect("a destination");
                        (operation.state, operation.destination) = (state, tracker);
                        root.commit(Record::Operation(operation));
                    };
                    for state in states {
                        root.lay("", &sound);
                        commit(1, state);
                        root.lacks(&members(0), [1, 0], "operation");
                    }
                    root.lay("", &sound);
                    for (draw, state) in (1..).zip(states) {
                        commit(draw, state);
                    }
                    root.logged().lacks(&members(0), [5, 0], "operation");
                    root.case.finish();
                }

                #[test]
                fn each_row_is_read_against_the_file_of_its_own_compartment() {
                    let root = Root::new("others-compartments");
                    let other = another_compartment();
                    root.put(root.own, b"sent");
                    root.commit(Record::Operation(root.naming(1, other, b"sent")));
                    root.logged().lacks(&members(0), [1, 0], "operation");
                    root.put(other, b"step");
                    root.logged().lacks(&members(0), [1, 0], "operation");
                    root.put(other, b"sent");
                    root.logged().passes(&members(0));
                    root.entry(2, root.own, stored(b"step"));
                    root.logged().lacks(&members(0), [0, 1], "trace");
                    root.put(root.own, b"step");
                    root.logged().passes(&members(0));
                    root.put(root.own, b"alone");
                    root.entry(3, other, stored(b"alone"));
                    root.logged().lacks(&members(0), [0, 1], "trace");
                    root.case.finish();
                }

                #[test]
                fn each_row_of_a_cancelled_task_is_read_in_its_own_compartment_and_counts() {
                    let root = Root::new("others-cancelled");
                    let (at, own) = (Timestamp::from_millis(START), root.own);
                    let mut ended = Task::new(task(1), Serves::Goal, own.scope(), own, at);
                    ended.state = TaskState::Cancelled;
                    root.commit(Record::Task(ended));
                    root.put(own, b"sent");
                    root.event(2, own, b"sent");
                    let members = members(0).replace("events=3", "events=4");
                    root.logged().passes(&members);
                    let other = another_compartment();
                    root.commit(Record::Operation(root.naming(1, other, b"sent")));
                    root.entry(1, other, stored(b"sent"));
                    root.logged().lacks(&members, [1, 1], "operation");
                    root.entry(4, other, stored(b""));
                    root.logged().lacks(&members, [1, 2], "operation");
                    root.commit(Record::Operation(root.naming(3, own, ABSENT)));
                    root.logged().lacks(&members, [2, 2], "operation");
                    root.put(other, b"sent");
                    root.put(other, b"");
                    root.logged().lacks(&members, [1, 0], "operation");
                    root.put(own, ABSENT);
                    root.logged().passes(&members);
                    root.case.finish();
                }

                #[test]
                fn a_commit_that_the_log_holds_in_part_brings_no_payload() {
                    let root = Root::new("others-part");
                    let (main, sent) = (root.blobs(), [b's'; 2_000]);
                    root.commit(Record::Operation(root.naming(1, root.own, &sent)));
                    root.logged().lacks(&members(0), [1, 0], "operation");
                    let hash = ContentHash::of(&sent);
                    let [named, bytes] = [hash.as_bytes(), &sent[..]].map(support::hex);
                    let insert =
                        format!("INSERT INTO blob (hash, data) VALUES (X'{named}', X'{bytes}')");
                    let ahead = fs::metadata(log_of(&main)).expect("the log").len();
                    held(&main, &insert);
                    root.passes(&members(0));
                    let log = fs::read(log_of(&main)).expect("the log");
                    let size = u32::from_be_bytes(log[8..12].try_into().unwrap());
                    let frame = usize::try_from(size).expect("a page's size") + 24;
                    let part = &log[..log.len() - frame];
                    fs::write(log_of(&main), part).expect("the log without its last frame");
                    let behind = &part[usize::try_from(ahead).expect("a length")..];
                    let named = behind.chunks(frame).filter(|frame| {
                        frame[24] == 10 && frame.windows(32).any(|at| at == hash.as_bytes())
                    });
                    assert_eq!(named.count(), 1, "the index's page stands in the log");
                    root.lacks(&members(0), [1, 0], "operation");
                    root.case.finish();
                }

                #[test]
                fn a_compartment_s_file_is_known_by_its_id_and_read_by_its_index() {
                    let root = Root::new("others-index");
                    let main = root.blobs();
                    let page = |tree: &str| {
                        let file = rusqlite::Connection::open(&main).expect("a connection");
                        let sql = "SELECT rootpage FROM sqlite_schema WHERE name = ?1";
                        let page = file.query_row(sql, [tree], |row| row.get::<_, u32>(0));
                        page.expect("the tree's root")
                    };
                    let folded = || {
                        change(&main, "PRAGMA wal_checkpoint(TRUNCATE)");
                        fs::read(&main).expect("the compartment's main file")
                    };
                    let earlier = folded();
                    let size = usize::from(u16::from_be_bytes([earlier[16], earlier[17]]));
                    root.put(root.own, b"sent");
                    root.commit(Record::Operation(root.naming(1, root.own, b"sent")));
                    folded();
                    root.passes(&members(0));
                    let sound = bytes_under(&root.data);

                    let other = another_compartment();
                    root.commit(Record::Operation(root.naming(2, other, b"sent")));
                    let named = root.data.join(format!("blobs/{}.db", other.scope()));
                    fs::copy(&main, named).expect("the file of another compartment");
                    let unjudged = refusal(&format!("not judged: blobs: page {}", page("meta")));
                    assert_eq!(said(&root.case, &root.data), unjudged);

                    root.lay("", &sound);
                    let index = usize::try_from(page("sqlite_autoindex_blob_1")).expect("a page");
                    let at = (index - 1) * size;
                    lay(&main, at as u64, &earlier[at..at + size]);
                    root.lacks(&members(0), [1, 0], "operation");
                    root.case.finish();
                }

                #[test]
                fn a_trace_entry_without_its_bytes_is_refused_and_a_fetchable_one_passes() {
                    let root = Root::new("others-traces");
                    let own = support::rows(&root.stores().records, RecordKind::TraceEntry);
                    let names_bytes = |row: &Record| match row {
                        Record::TraceEntry(entry) => {
                            matches!(entry.payload_ref, PayloadRef::Stored(_))
                        }
                        _ => false,
                    };
                    let some = own.iter().any(names_bytes);
                    assert!(some, "an entry of the service that names stored bytes");
                    let locator = Locator::new("elsewhere/1").expect("a locator");
                    let hash = ContentHash::of(ABSENT);
                    root.entry(1, root.own, PayloadRef::Fetchable { locator, hash });
                    root.logged().passes(&members(0));
                    root.entry(2, root.own, stored(b"step"));
                    root.logged().lacks(&members(0), [0, 1], "trace");
                    root.entry(3, root.own, stored(b"step"));
                    root.logged().lacks(&members(0), [0, 2], "trace");
                    root.put(root.own, b"step");
                    root.logged().passes(&members(0));
                    root.entry(4, root.own, stored(ABSENT));
                    root.commit(Record::Operation(root.naming(5, root.own, ABSENT)));
                    root.logged().lacks(&members(0), [1, 1], "operation");
                    root.case.finish();
                }

                #[test]
                fn a_landed_end_keeps_its_line_beside_what_the_fourth_read_would_tell() {
                    let root = Root::new("others-landed");
                    root.publish([1, 2]);
                    root.logged().passes(&members(2));
                    let sound = bytes_under(&root.data);
                    root.undecode(RecordKind::TraceEntry);
                    let undecoded = refusal("not judged: a stored body");
                    assert_eq!(said(&root.case, &root.data), undecoded, "the control");
                    root.commit(Record::Operation(root.naming(8, root.own, ABSENT)));
                    let told = said(&root.case, &root.data);
                    assert_eq!(told, undecoded, "beside an absent payload");
                    let other = another_compartment();
                    let file = root.data.join(format!("blobs/{}.db", other.scope()));
                    let of_another_layout = || {
                        root.put(other, b"sent");
                        root.commit(Record::Operation(root.naming(8, other, b"sent")));
                        change(&file, "PRAGMA user_version = 2");
                    };
                    root.lay("", &sound);
                    of_another_layout();
                    let layout = refusal("not judged: blobs: layout 2");
                    assert_eq!(said(&root.case, &root.data), layout, "the control");
                    root.commit(Record::Operation(root.naming(7, root.own, ABSENT)));
                    let told = said(&root.case, &root.data);
                    assert_eq!(told, layout, "beside an absent payload");
                    root.undecode(RecordKind::TraceEntry);
                    let told = said(&root.case, &root.data);
                    assert_eq!(told, undecoded, "beside a file of another layout");
                    let absent = || {
                        root.commit(Record::Operation(root.naming(8, root.own, ABSENT)));
                        root.entry(9, root.own, stored(ABSENT));
                    };
                    root.lay("", &sound);
                    absent();
                    root.lacks(&members(2), [1, 1], "operation");

                    let given = |receipt: Option<&str>| {
                        let receipt =
                            receipt.map(|receipt| Receipt::new(receipt).expect("a receipt"));
                        root.operation(3, OperationState::Confirmed, receipt);
                    };
                    let source = support::source();
                    let last = root.spool().last(&source).expect("the last position").get();
                    let held = "events=3 unheld=0 pending_unheld=0 serves=1 cursors=1";
                    let lines = "lines=2 part=0 receipt=2 lineless=0";
                    let ends: [(String, &dyn Fn()); 5] = [
                        (
                            format!(
                                "events=3 unheld=3 pending_unheld=0 serves=1 cursors=1 apart=0 {lines} shared=0 class=payload"
                            ),
                            &|| change(&root.blobs(), "DELETE FROM blob"),
                        ),
                        (
                            format!(
                                "{held} apart=1 {lines} shared=0 class=position cursor={} acked={last} last={last}",
                                last + 1
                            ),
                            &|| root.cursor(&source, last + 1),
                        ),
                        (
                            format!(
                                "{held} apart=0 lines=0 part=0 receipt=2 lineless=2 shared=0 class=receipt task={} task={}",
                                task(2),
                                task(1)
                            ),
                            &|| fs::write(root.sink(), "").expect("a sink of no line"),
                        ),
                        (
                            format!(
                                "{held} apart=0 {lines} shared=1 class=shared task={}",
                                task(3)
                            ),
                            &|| given(Some("line-2")),
                        ),
                        ("not judged: a receipt".to_owned(), &|| given(None)),
                    ];
                    let beside: [(&str, &dyn Fn()); 3] = [
                        ("absent payloads", &absent),
                        ("undecoded entries", &|| {
                            root.undecode(RecordKind::TraceEntry)
                        }),
                        ("a file of another layout", &of_another_layout),
                    ];
                    for (line, bring) in ends {
                        root.lay("", &sound);
                        bring();
                        let (landed, brought) = (refusal(&line), bytes_under(&root.data));
                        assert_eq!(said(&root.case, &root.data), landed, "alone");
                        for (what, disturb) in beside {
                            root.lay("", &brought);
                            disturb();
                            assert_eq!(said(&root.case, &root.data), landed, "beside {what}");
                        }
                    }
                    root.case.finish();
                }
            }

            #[test]
            fn a_refusal_by_receipt_and_one_by_shared_each_name_the_task_that_they_count() {
                let rest = "events=3 unheld=0 pending_unheld=0 serves=1 cursors=1 apart=0";
                let root = Root::new("across-task");
                root.publish([1, 2]);
                let sink = fs::read(root.sink()).expect("the sink");
                let first = sink.iter().position(|byte| *byte == b'\n');
                let first = first.expect("the first line's end") + 1;
                fs::write(root.sink(), &sink[..first]).expect("a sink of one line");
                let members = format!("{rest} lines=1 part=0 receipt=2 lineless=1 shared=0");
                root.refused(&members, &format!("receipt task={}", task(2)));
                root.publish([3]);
                let members = format!("{rest} lines=2 part=0 receipt=2 lineless=0 shared=1");
                root.refused(&members, &format!("shared task={}", task(3)));
                let mut again = root.made(3);
                let effect = EffectKind::new("again").expect("a kind");
                let (own, to) = (root.own, &again.destination);
                again.id = OperationId::derive(own, again.task, Serves::Goal, &effect, to);
                again.state = OperationState::Confirmed;
                again.receipt = Some(Receipt::new("line-2").expect("a receipt"));
                root.commit(Record::Operation(again));
                let members = format!("{rest} lines=2 part=0 receipt=2 lineless=0 shared=2");
                let twice = format!("shared task={} task={}", task(3), task(3));
                root.refused(&members, &twice);
                root.case.finish();
            }

            #[test]
            fn a_refusal_that_counts_three_operations_names_the_tasks_of_the_first_two() {
                let rest = "events=3 unheld=0 pending_unheld=0 serves=1 cursors=1 apart=0";
                let root = Root::new("across-two-tasks");
                root.publish([1]);
                let line = || Some(Receipt::new("line-1").expect("a receipt"));
                for draw in [2, 3, 4] {
                    root.operation(draw, OperationState::Confirmed, line());
                }
                let members = format!("{rest} lines=1 part=0 receipt=1 lineless=0 shared=3");
                let first = format!("shared task={} task={}", task(2), task(3));
                root.refused(&members, &first);
                root.operation(1, OperationState::Dispatched, None);
                fs::write(root.sink(), "").expect("a sink of no line");
                let members = format!("{rest} lines=0 part=0 receipt=1 lineless=3 shared=2");
                let first = format!("receipt task={} task={}", task(2), task(3));
                root.refused(&members, &first);
                root.case.finish();
            }

            #[test]
            fn a_refusal_names_no_task_that_another_class_counts() {
                let root = Root::new("across-other-tasks");
                root.publish([1, 2, 3]);
                root.operation(4, OperationState::Confirmed, Receipt::new("line-1").ok());
                let sink = fs::read(root.sink()).expect("the sink");
                let third = sink[..sink.len() - 1]
                    .iter()
                    .rposition(|byte| *byte == b'\n');
                let third = third.expect("the second line's end") + 1;
                fs::write(root.sink(), &sink[..third]).expect("a sink of two lines");
                let lines = "lines=2 part=0 receipt=3 lineless=1 shared=1";
                let rest = format!("events=3 {HELD} cursors=1");
                let members = format!("{rest} apart=0 {lines}");
                root.refused(&members, &format!("receipt task={}", task(3)));
                let source = support::source();
                let last = root.spool().last(&source).expect("the last position").get();
                root.cursor(&source, last + 1);
                let at = format!("cursor={} acked={last} last={last}", last + 1);
                let members = format!("{rest} apart=1 {lines}");
                root.refused(&members, &format!("position {at}"));
                change(&root.blobs(), "DELETE FROM blob");
                let members = members.replace("events=3 unheld=0", "events=3 unheld=3");
                root.refused(&members, &format!("payload {at}"));
                root.case.finish();
            }

            #[test]
            fn a_file_that_changes_during_a_read_is_told_ahead_of_what_the_read_found() {
                let root = Root::new("across-moved");
                root.publish([1]);
                let own: &'static str = format!("{}.db", root.own.scope()).leak();
                let (whole, calls) = stepped(&root.case, &root.data, &[]);
                assert_eq!(whole.0, Some(0), "the control: {whole:?}");
                let (call, _, fourth) = last(&calls, libc::SYS_openat, own);
                let changed = refusal("not judged: a file changed under the walk");
                let blobs = root.data.join("blobs");
                let [other, aside] = ["other", "aside"].map(|name| root.case.root().join(name));
                let moves = |from: &Path, to: &Path| fs::rename(from, to).expect("a move");
                let exchange = || {
                    moves(&blobs, &aside);
                    moves(&other, &blobs);
                };
                let restore = || {
                    moves(&blobs, &other);
                    moves(&aside, &blobs);
                };
                let hash = support::hex(ContentHash::of(b"report").as_bytes());
                let lacking = format!("DELETE FROM blob WHERE hash = X'{hash}'");
                let layout = "PRAGMA user_version = 2";
                for (sql, end, open) in [
                    (layout, "not judged: blobs: layout 2\n", fourth - 1),
                    (layout, "not judged: blobs: layout 2\n", fourth),
                    (&lacking, "traces_unheld=0 class=operation\n", fourth),
                ] {
                    copied(&blobs, &other);
                    change(&other.join(own), sql);
                    exchange();
                    let (_, _, line) = said(&root.case, &root.data);
                    assert!(line.ends_with(end), "from the start on: {line}");
                    restore();
                    let end = (libc::SYS_exit_group, "", 1);
                    let acts: [Act<'_>; 2] = [((call, own, open), &exchange), (end, &restore)];
                    let (said, _) = stepped(&root.case, &root.data, &acts);
                    assert_eq!(said, changed, "{sql}, at open {open}");
                    fs::remove_dir_all(&other).expect("the other directory goes");
                }
                root.case.finish();
            }

            mod a_sender_s_record {
                use super::*;
                use tod::triage::route::{Routed, Source, route};
                use tod_core::records::WorkerId;
                use tod_core::verbs::RESTART_BOUND;
                use tod_store_sqlite::Value;

                const CLASSES: [&str; 9] = [
                    "absent",
                    "spooled",
                    "unbound",
                    "open",
                    "halted",
                    "published",
                    "cancelled",
                    "other",
                    "done",
                ];
                const BUNDLE: &str =
                    r#"{"seed":300,"build":"build-7","invariant":"i2","artifacts":["a/b"]}"#;

                fn posted(feed: &str, id: &str, body: &str) -> Routed {
                    let body = format!(r#"{{"v":1,"feed":"{feed}","id":"{id}","body":{body}}}"#);
                    route(body.as_bytes()).expect("a body that the door takes")
                }

                fn root_page(main: &Path, tree: &str) -> u32 {
                    let store = rusqlite::Connection::open(main).expect("a connection");
                    let sql = "SELECT rootpage FROM sqlite_schema WHERE name = ?1";
                    let page = store.query_row(sql, [tree], |row| row.get(0));
                    page.expect("the tree's root")
                }

                fn id(id: &str) -> String {
                    format!(r#"{{"id":"{id}"}}"#)
                }

                fn fed(id: &str, feed: &str) -> String {
                    format!(r#"{{"id":"{id}","feed":"{feed}"}}"#)
                }

                fn hashed(id: &str, payload: &[u8]) -> String {
                    let hash = support::hex(ContentHash::of(payload).as_bytes());
                    format!(r#"{{"id":"{id}","hash":"{hash}"}}"#)
                }

                impl Root {
                    fn told(&self, record: impl AsRef<[u8]>) -> Said {
                        let path = self.case.root().join("record");
                        fs::write(&path, record).expect("the record");
                        ran(&self.case, &[&self.data, &path], Stdio::piped())
                    }

                    /// Each line of the record stands beside the class that the word tells for it.
                    fn accounts(&self, lines: &[(String, &str)]) {
                        let (status, whole, _) = said(&self.case, &self.data);
                        assert_eq!(status, Some(0), "the control, with no record");
                        let hashed = lines.iter().filter(|(line, _)| line.contains("\"hash\""));
                        let mut counts = format!("ids={} hashed={}", lines.len(), hashed.count());
                        for name in CLASSES {
                            let count = lines.iter().filter(|(_, class)| *class == name).count();
                            counts += &format!(" {name}={count}");
                        }
                        let mut rows = String::new();
                        for (at, (_, class)) in lines.iter().enumerate() {
                            if *class != "done" {
                                rows += &format!("line={} class={class}\n", at + 1);
                            }
                        }
                        let told = match rows.is_empty() {
                            true => {
                                let whole = format!("{} {counts}\n", whole.trim_end());
                                (Some(0), whole, String::new())
                            }
                            false => (Some(1), rows, format!("tod check: {counts}\n")),
                        };
                        let record: Vec<_> = lines.iter().map(|(line, _)| &line[..]).collect();
                        let record = record.join("\n");
                        assert_eq!(self.told(&record), told, "{record}");
                        assert_eq!(self.told(record + "\n"), told, "with its last line feed");
                    }

                    fn append(&self, Routed { source, arrival }: &Routed) {
                        let appended = self.spool().append(&source.id(), arrival);
                        appended.expect("an append of the case");
                    }

                    /// Stores the event of `posted` through the adapters, beside its payload.
                    fn stored(&self, draw: u128, posted: &Routed, task: Option<TaskId>) {
                        let (at, own) = (Timestamp::from_millis(START), self.own);
                        let Routed { source, arrival } = posted;
                        let put = self.stores().blobs.put(own, arrival.payload());
                        let mut event = Event::new(
                            EventId::mint(at, draw).expect("an id"),
                            DeliveryId::new(source.id(), arrival.key().clone()),
                            arrival.kind().clone(),
                            put.expect("the payload"),
                            own.scope(),
                            own,
                            at,
                        );
                        event.task = task;
                        self.commit(Record::Event(event));
                    }

                    fn task(&self, draw: u128, state: TaskState, grants: u32) -> TaskId {
                        let (at, own) = (Timestamp::from_millis(START), self.own);
                        let id = TaskId::mint(at, draw).expect("an id");
                        let mut task = Task::new(id, Serves::Goal, own.scope(), own, at);
                        (task.state, task.grants_since_step) = (state, grants);
                        if state == TaskState::Running {
                            task.lease_holder = WorkerId::mint(at, draw);
                            task.lease_expires_at = Some(at);
                        }
                        self.commit(Record::Task(task));
                        id
                    }

                    fn beside(&self, draw: u128, effect: &str, to: &str, state: OperationState) {
                        let mut operation = self.made(draw);
                        let effect = EffectKind::new(effect).expect("a kind");
                        let to = DestinationId::new(to).expect("a destination");
                        let (own, task) = (self.own, operation.task);
                        operation.id = OperationId::derive(own, task, Serves::Goal, &effect, &to);
                        (operation.destination, operation.state) = (to, state);
                        self.commit(Record::Operation(operation));
                    }

                    /// Acknowledges every delivery of `source` that stands in the spool, with the cursor behind it.
                    fn taken(&self, source: Source) {
                        let (spool, source) = (self.spool(), source.id());
                        let last = spool.last(&source).expect("the last position");
                        spool.ack(&source, last).expect("the acknowledgement");
                        drop(spool);
                        self.cursor(&source, last.get());
                    }
                }

                #[test]
                fn each_line_takes_one_class_and_the_spool_is_read_with_its_log() {
                    let root = Root::new("account-lines");
                    let long = format!("\"{}\"", "x".repeat(20_000));
                    root.append(&posted("mail", "long", &long));
                    root.append(&posted("ci", "long", "1"));
                    root.append(&posted("mail", "a", "1"));
                    root.logged();
                    let logged = "UPDATE source SET last = last + 1; \
                                  INSERT INTO delivery (source, position, key, kind, subjects, payload) \
                                  SELECT name, last, CAST('logged' AS BLOB), CAST('feed.mail' AS BLOB), x'', x'00' \
                                  FROM source";
                    held(&root.spooled(), logged);
                    let main = fs::read(root.spooled()).expect("the spool's main file");
                    let in_main = main.windows(6).any(|bytes| bytes == b"logged");
                    assert!(!in_main, "the log alone holds the row");
                    let further =
                        r#" {"at":1,"id":"b","body":{"id":"x","feed":[1]},"port":null,"v":1} "#;
                    root.accounts(&[
                        (id("a"), "done"),
                        (id("nothing"), "absent"),
                        (id("long"), "spooled"),
                        (id("logged"), "spooled"),
                        (further.to_owned(), "done"),
                        (fed("long", "mail"), "spooled"),
                        (fed("long", "ci"), "other"),
                        (fed("c", "mail"), "done"),
                        (id("A"), "absent"),
                        (id("a"), "done"),
                        (fed("long", "dst"), "other"),
                    ]);
                    let whole = [
                        (id("c"), "done"),
                        (id("a"), "done"),
                        (id("\\u0061"), "done"),
                    ];
                    root.accounts(&whole);
                    let record = root.case.root().join("record");
                    for lines in [id("c"), id("logged")] {
                        fs::write(&record, lines).expect("the record");
                        let full = File::options().write(true).open("/dev/full");
                        let full = full.expect("the full device").into();
                        let unwritten = ran(&root.case, &[&root.data, &record], full);
                        assert_eq!(unwritten, refusal("standard output failed"));
                    }
                    fs::remove_file(root.sink()).expect("the sink goes");
                    fs::remove_dir_all(root.data.join("spool")).expect("the spool goes");
                    root.accounts(&[(id("logged"), "absent"), (id("a"), "done")]);
                    root.case.finish();
                }

                #[test]
                fn each_class_behind_the_event_is_decided_by_its_rows() {
                    let root = Root::new("account-classes");
                    support::pause(&root.case.layout(), &root.clock);
                    root.take(&["taken"]);
                    root.accounts(&[(id("taken"), "unbound"), (id("a"), "done")]);
                    support::resume(&root.case.layout(), &root.clock);
                    root.accounts(&[(id("taken"), "unbound"), (id("b"), "done")]);

                    let states = [
                        (TaskState::Pending, 0, "open"),
                        (TaskState::Running, 1, "open"),
                        (TaskState::Waiting, 0, "open"),
                        (TaskState::Pending, RESTART_BOUND - 1, "open"),
                        (TaskState::Pending, RESTART_BOUND, "halted"),
                        (TaskState::Running, RESTART_BOUND + 1, "halted"),
                        (TaskState::Pending, 0, "published"),
                        (TaskState::Waiting, RESTART_BOUND, "halted"),
                        (TaskState::Pending, 0, "open"),
                        (TaskState::Pending, 0, "cancelled"),
                        (TaskState::Pending, RESTART_BOUND, "cancelled"),
                        (TaskState::Done, 0, "done"),
                        (TaskState::Done, RESTART_BOUND, "done"),
                    ];
                    let mut lines = Vec::new();
                    for (draw, (state, grants, class)) in (1..).zip(states) {
                        let (task, name) = (root.task(draw, state, grants), format!("t{draw}"));
                        root.stored(draw, &posted("mail", &name, "1"), Some(task));
                        lines.push((id(&name), class));
                    }
                    lines.extend([(id("taken"), "unbound"), (id("c"), "done")]);
                    let beside = |draw: u128, effect: &str, state: OperationState| {
                        root.beside(draw, effect, "tracker", state);
                    };
                    beside(7, "ahead", OperationState::Dispatched);
                    root.publish([7, 8, 10, 12]);
                    beside(7, "again", OperationState::Confirmed);
                    beside(7, "behind", OperationState::Unknown);
                    beside(9, "intended", OperationState::Intended);
                    beside(9, "unknown", OperationState::Unknown);
                    beside(9, "failed", OperationState::Failed);
                    beside(11, "unsent", OperationState::Unknown);
                    root.operation(9, OperationState::Dispatched, None);
                    for draw in [10, 11] {
                        let task = TaskId::mint(Timestamp::from_millis(START), draw);
                        let task = task.expect("an id").to_string();
                        let ran = word("cancel", &root.data, Some(&task));
                        assert_eq!(ran.status.code(), Some(0), "{ran:?}");
                    }
                    root.accounts(&lines);
                    let paused = word("pause", &root.data, None);
                    assert_eq!(paused.status.code(), Some(0), "{paused:?}");
                    for (_, class) in &mut lines[..9] {
                        *class = "halted";
                    }
                    root.accounts(&lines);
                    root.case.finish();
                }

                #[test]
                fn a_body_of_another_feed_ends_unbound_on_a_root_of_both_sources() {
                    let root = Root::bare("account-sources");
                    let mail = posted("mail", "mail-1", "\"b\"");
                    let bundle = posted("dst", "bundle-1", BUNDLE);
                    let empty = posted("dst", "empty-1", "null");
                    let sources = [&mail, &bundle, &empty].map(|posted| posted.source);
                    assert_eq!(sources, [Source::Held, Source::Triage, Source::Triage]);
                    for posted in [&mail, &bundle, &empty] {
                        root.append(posted);
                    }
                    let lines = |classes: [&'static str; 3]| {
                        let ids = ["mail-1", "bundle-1", "empty-1"].map(id);
                        ids.into_iter().zip(classes).collect::<Vec<_>>()
                    };
                    root.accounts(&lines(["spooled"; 3]));
                    root.stored(1, &mail, None);
                    let done = root.task(2, TaskState::Done, 0);
                    root.stored(2, &bundle, Some(done));
                    root.stored(3, &empty, None);
                    root.taken(Source::Held);
                    root.taken(Source::Triage);
                    root.accounts(&lines(["unbound", "done", "unbound"]));
                    root.case.finish();
                }

                #[test]
                fn a_delivery_is_a_source_and_a_key_and_the_least_far_find_decides() {
                    let root = Root::bare("account-keys");
                    let done = root.task(1, TaskState::Done, 0);
                    let sent = |id: &str| [posted("mail", id, "\"b\""), posted("dst", id, BUNDLE)];
                    let [mail, bundle] = sent("held-last");
                    root.stored(1, &mail, None);
                    root.stored(2, &bundle, Some(done));
                    let [other_mail, other_bundle] = sent("held-first");
                    root.stored(3, &other_mail, Some(done));
                    root.stored(4, &other_bundle, None);
                    let [unread, handled] = sent("held-in-the-spool");
                    root.append(&unread);
                    root.stored(5, &handled, Some(done));
                    let held = posted("dst", "same-feed", "1");
                    let same_feed = posted("dst", "same-feed", BUNDLE);
                    assert_eq!(
                        [held.source, same_feed.source],
                        [Source::Held, Source::Triage]
                    );
                    root.stored(6, &same_feed, Some(done));
                    let hash = |id: &str, posted: &Routed| hashed(id, posted.arrival.payload());
                    let both = |id: &str, feed: &str, posted: &Routed| {
                        let feed = format!(r#"{{"feed":"{feed}","#);
                        hash(id, posted).replacen('{', &feed, 1)
                    };
                    root.accounts(&[
                        (id("held-last"), "unbound"),
                        (fed("held-last", "mail"), "unbound"),
                        (fed("held-last", "dst"), "done"),
                        (hash("held-last", &mail), "unbound"),
                        (hash("held-last", &bundle), "done"),
                        (id("held-first"), "unbound"),
                        (fed("held-first", "mail"), "done"),
                        (fed("held-first", "dst"), "unbound"),
                        (hash("held-first", &other_mail), "done"),
                        (hash("held-first", &other_bundle), "unbound"),
                        (id("held-in-the-spool"), "spooled"),
                        (fed("held-in-the-spool", "mail"), "spooled"),
                        (fed("held-in-the-spool", "dst"), "done"),
                        (hash("held-in-the-spool", &handled), "spooled"),
                        (fed("held-last", "ci"), "other"),
                        (fed("held-in-the-spool", "ci"), "other"),
                        (fed("held-in-the-spool", "Not a label"), "other"),
                        (fed("held-last", "Not a label"), "other"),
                        (fed("held-last", ""), "other"),
                        (fed("nowhere", "mail"), "absent"),
                        (both("held-last", "mail", &mail), "unbound"),
                        (both("held-last", "dst", &bundle), "done"),
                        (both("held-last", "dst", &mail), "other"),
                        (both("held-last", "mail", &bundle), "other"),
                        (both("held-in-the-spool", "mail", &handled), "spooled"),
                        (both("held-in-the-spool", "dst", &handled), "done"),
                        (both("held-in-the-spool", "dst", &unread), "other"),
                        (both("held-in-the-spool", "ci", &unread), "other"),
                        (fed("same-feed", "dst"), "done"),
                        (hash("same-feed", &held), "other"),
                    ]);
                    root.case.finish();
                }

                #[test]
                fn another_hash_is_other_and_an_equal_one_keeps_the_event_s_class() {
                    let root = Root::new("account-hashes");
                    let twice = ["1", "2"].map(|body| posted("mail", "twice", body));
                    twice.iter().for_each(|posted| root.append(posted));
                    let [first, second] = twice.each_ref().map(|posted| {
                        let payload = posted.arrival.payload();
                        hashed("twice", payload)
                    });
                    root.accounts(&[(second.clone(), "spooled"), (id("a"), "done")]);
                    assert_eq!(start(&root.case), 0, "both posts are taken in");
                    root.append(&twice[1]);
                    support::append(&root.case.layout(), &["unread"]);
                    let own = support::arrival("a");
                    root.accounts(&[
                        (first.clone(), "done"),
                        (second, "other"),
                        (id("twice"), "done"),
                        (hashed("a", own.payload()), "done"),
                        (hashed("a", b"another body"), "other"),
                        (hashed("unread", b"another body"), "spooled"),
                        (hashed("nothing", b"another body"), "absent"),
                    ]);
                    root.accounts(&[(first, "done")]);
                    let projected = fed("twice", "mail");
                    root.accounts(&[(projected.clone(), "done"), (projected, "done")]);
                    let events = ["7", "8", "9"].map(|body| posted("mail", "events", body));
                    let [least, second, third] = &events;
                    root.stored(8, second, None);
                    let done = root.task(7, TaskState::Done, 0);
                    root.stored(7, least, Some(done));
                    root.stored(9, third, None);
                    let hash = |event: &Routed| hashed("events", event.arrival.payload());
                    root.accounts(&[
                        (id("events"), "done"),
                        (hash(least), "done"),
                        (hash(second), "other"),
                        (hash(third), "other"),
                    ]);
                    root.case.finish();
                }

                #[test]
                fn a_record_is_judged_ahead_of_the_mark_the_lock_and_the_root() {
                    let root = Root::new("account-refused");
                    let refused = |reason: &str| {
                        let line = format!("tod check: the record: {reason}\n");
                        (Some(2), String::new(), line)
                    };
                    let padded = |length: usize| format!("{:length$}", id("a"));
                    let longest = format!(r#"{{"id":"{}"}}"#, "\u{e9}".repeat(128));
                    let digits = "0123456789abcdef".repeat(4);
                    let hash = |hash: &str| format!(r#"{{"id":"a","hash":"{hash}"}}"#);
                    let form = |members: &str| (format!("{{{members}}}"), "line 1: form");
                    let mut rows = vec![
                        (String::new(), "no line"),
                        ("\n".to_owned(), "line 1: form"),
                        (format!("{}\n\n{}", id("a"), id("")), "line 2: form"),
                        (padded(4_097), "line 1: long"),
                        (format!("{}\n{}\n", id("a"), padded(4_097)), "line 2: long"),
                        ("x".repeat(9_000), "line 1: long"),
                        (id(""), "line 1: id"),
                        (id(&"x".repeat(257)), "line 1: id"),
                        (format!(r#"{{"id":"","hash":"{digits}0"}}"#), "line 1: id"),
                        (hash(&digits[1..]), "line 1: hash"),
                        (hash(&format!("{digits}0")), "line 1: hash"),
                        (hash(&digits.to_uppercase()), "line 1: hash"),
                        (hash(&digits.replace('a', "g")), "line 1: hash"),
                        (hash(&digits.replace("ab", "\u{e9}")), "line 1: hash"),
                        (hash(""), "line 1: hash"),
                        (
                            [id("a"), hash("0"), "[]".to_owned()].join("\n"),
                            "line 2: hash",
                        ),
                        (r#"["a"]"#.to_owned(), "line 1: form"),
                        (format!("{} {}", id("a"), id("b")), "line 1: form"),
                        (r#""a""#.to_owned(), "line 1: form"),
                    ];
                    rows.extend(
                        [
                            r#""feed":"mail""#,
                            r#""id":1"#,
                            r#""id":null"#,
                            r#""id":"a","id":"a""#,
                            r#""id":"a","feed":"mail","feed":"mail""#,
                            r#""id":"a","feed":null"#,
                            r#""id":"a","feed":["mail"]"#,
                            r#""id":"a","hash":null"#,
                            r#""id":"a","hash":7"#,
                            r#""id":"a","project":"a/b","project":"a/b""#,
                            r#""id":"a","project":null,"project":null"#,
                            r#""id":"","project":1"#,
                            r#""id":"a","hash":"0","project":1"#,
                            r#""id":"a","other":}"#,
                        ]
                        .map(form),
                    );
                    let twice = format!(r#""id":"a","hash":"{digits}","hash":"{digits}""#);
                    rows.push(form(&twice));
                    let part = "b".repeat(100);
                    let named = |name: &str| format!(r#"{{"id":"a","project":"{name}"}}"#);
                    let unhashed =
                        |name: &str| format!(r#"{{"id":"a","hash":"0","project":"{name}"}}"#);
                    rows.extend([
                        (named("tod"), "line 1: project"),
                        (named(&format!("a/{part}b")), "line 1: project"),
                        (r#"{"id":"","project":"tod"}"#.to_owned(), "line 1: id"),
                        (unhashed("tod"), "line 1: project"),
                        (unhashed("a/b"), "line 1: hash"),
                    ]);

                    let record = root.case.root().join("record");
                    let absent = root.case.root().join("absent");
                    let mark = root.case.layout().tod().join("restoring");
                    let ran =
                        |at: &Path, record: &Path| ran(&root.case, &[at, record], Stdio::piped());
                    let each_is_refused = |at: &Path, what: &str| {
                        for (text, reason) in &rows {
                            fs::write(&record, text).expect("the record");
                            assert_eq!(ran(at, &record), refused(reason), "{what}: {text:?}");
                        }
                        fs::write(&record, b"{\"id\":\"\xff\"}").expect("the record");
                        assert_eq!(ran(at, &record), refused("line 1: form"), "{what}: no text");
                    };
                    each_is_refused(&root.data, "a whole root");
                    each_is_refused(&absent, "an absent root");
                    fs::write(&mark, "").expect("the mark");
                    each_is_refused(&root.data, "under the mark");
                    fs::remove_file(&mark).expect("the mark goes");
                    let lease = stores::lock(&root.data).expect("the case's lease");
                    each_is_refused(&root.data, "a held root");
                    drop(lease);
                    let unread = refused("a read failed: entity not found");
                    assert_eq!(ran(&root.data, &absent), unread, "no record");
                    let unread = refused("a read failed: is a directory");
                    assert_eq!(ran(&root.data, &root.data), unread, "a directory");

                    root.accounts(&[
                        (padded(4_096), "done"),
                        (longest, "absent"),
                        (hash(&digits), "other"),
                        (format!("{}\r", id("a")), "done"),
                        (r#"{"id":"a","project":null}"#.to_owned(), "done"),
                    ]);
                    let further = named(&format!("a/{part}"));
                    let lacking = refusal("not judged: a project of the record");
                    assert_eq!(root.told(&further), lacking);
                    let stray = SourceId::new("stray").expect("a source");
                    let base = root.spool().last(&stray).expect("the base's position");
                    root.cursor(&stray, base.get());
                    let null = |id: &str| format!(r#"{{"id":"{id}","project":null}}"#);
                    root.accounts(&[(null("a"), "done"), (null("nothing"), "absent")]);
                    assert_eq!(root.told(id("a")), refusal("not judged: a stored project"));
                    let absent = TaskId::mint(Timestamp::from_millis(START), 99);
                    root.stored(2, &posted("mail", "unnamed", "1"), absent);
                    let both = format!("{}\n{further}", null("unnamed"));
                    assert_eq!(root.told(both), lacking, "ahead of a stored task");
                    root.undecode(RecordKind::Task);
                    assert_eq!(root.told(&further), refusal("not judged: a stored body"));
                    change(&root.blobs(), "DELETE FROM blob");
                    let landed = said(&root.case, &root.data);
                    assert!(landed.2.contains(" class=payload"), "{landed:?}");
                    assert_eq!(root.told(named("a/b")), landed, "behind each class");
                    root.case.finish();
                }

                #[test]
                fn a_record_holds_1_048_576_lines_and_none_more() {
                    let root = Root::new("account-many");
                    let (line, most) = (id("a") + "\n", 1 << 20);
                    let whole = said(&root.case, &root.data).1;
                    let told = root.told(line.repeat(most));
                    let counts = "absent=0 spooled=0 unbound=0 open=0 halted=0 published=0 cancelled=0 other=0";
                    let whole = format!(
                        "{} ids={most} hashed=0 {counts} done={most}\n",
                        whole.trim_end()
                    );
                    assert_eq!(told, (Some(0), whole, String::new()));
                    let lease = stores::lock(&root.data).expect("the case's lease");
                    let many = root.told(line.repeat(most) + "x");
                    drop(lease);
                    let refused = |reason: &str| {
                        let line = format!("tod check: the record: line {}: {reason}\n", most + 1);
                        (Some(2), String::new(), line)
                    };
                    assert_eq!(many, refused("many"));
                    let long = root.told(line.repeat(most) + &"x".repeat(4_097));
                    assert_eq!(long, refused("long"));
                    root.case.finish();
                }

                #[test]
                fn a_record_from_a_pipe_is_accounted_for_as_the_same_lines_of_a_file() {
                    use std::io::Write;

                    let root = Root::new("account-pipe");
                    let record = [id("nothing"), id("a"), id("nothing")].join("\n");
                    let told = root.told(&record);
                    assert_eq!(told.1, "line=1 class=absent\nline=3 class=absent\n");
                    let (mut ahead, mut behind) = (Vec::new(), Vec::new());
                    entries(root.case.root(), &mut ahead);
                    let (read, mut write) = std::io::pipe().expect("a pipe");
                    write.write_all(record.as_bytes()).expect("the record");
                    drop(write);
                    let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
                    command.arg("check").arg(&root.data).arg("/dev/stdin");
                    command.stdin(read).stdout(Stdio::piped());
                    command.stderr(Stdio::piped());
                    let ran = support::Child::start(command, "check").ended();
                    entries(root.case.root(), &mut behind);
                    unmoved(&ahead, &behind, &ran.stderr);
                    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("a line");
                    let piped = (ran.status.code(), text(ran.stdout), text(ran.stderr));
                    assert_eq!(piped, told);
                    root.case.finish();
                }

                #[test]
                fn each_landed_end_keeps_its_status_and_its_line_with_a_record() {
                    let root = Root::new("account-landed");
                    root.publish([1, 2]);
                    root.logged();
                    let sound = bytes_under(&root.data);
                    let record = [id("nothing"), id("a")].join("\n");
                    let mark = root.case.layout().tod().join("restoring");
                    let ends: [(i32, &str, &dyn Fn()); 6] = [
                        (1, "records=torn tree=", &|| {
                            let at = u64::from(root_page(&root.main, PRIMARY) - 1);
                            change(&root.main, "PRAGMA wal_checkpoint(TRUNCATE)");
                            lay(&root.main, at * PAGE as u64, &[0]);
                        }),
                        (
                            1,
                            "spool: the main file and its log are not of one life",
                            &|| {
                                fs::remove_file(log_of(&root.spooled())).unwrap();
                                lay_an_older_main_file_beside_the_log_of_a_later_life(
                                    &root.spooled(),
                                );
                            },
                        ),
                        (1, "events=3 unheld=3 ", &|| {
                            change(&root.blobs(), "DELETE FROM blob");
                            change(&root.spooled(), "DROP TABLE delivery");
                        }),
                        (1, "not judged: a receipt\n", &|| {
                            root.operation(2, OperationState::Confirmed, None);
                        }),
                        (1, "not judged: layout 3\n", &|| {
                            change(&root.main, "PRAGMA user_version = 3");
                        }),
                        (1, "the stores did not open\n", &|| {
                            fs::write(&mark, "").unwrap();
                        }),
                    ];
                    for (status, end, bring) in ends {
                        root.lay("", &sound);
                        assert_eq!(root.told(&record).0, Some(1), "{end}: the control");
                        bring();
                        let landed = said(&root.case, &root.data);
                        let line = landed
                            .2
                            .strip_prefix("tod check: ")
                            .expect("the word's line");
                        assert!(line.starts_with(end), "{end}: {line}");
                        assert_eq!((landed.0, &landed.1[..]), (Some(status), ""), "{end}");
                        assert_eq!(root.told(&record), landed, "{end}");
                    }
                    fs::remove_file(&mark).expect("the mark goes");
                    root.lay("", &sound);
                    let lease = stores::lock(&root.data).expect("the case's lease");
                    let held = said(&root.case, &root.data);
                    assert_eq!(held.0, Some(3), "a held root: {held:?}");
                    assert_eq!(root.told(&record), held);
                    drop(lease);
                    root.accounts(&[(id("nothing"), "absent"), (id("a"), "done")]);
                    root.case.finish();
                }

                #[test]
                fn an_account_that_cannot_judge_ends_with_its_reason_and_no_line() {
                    let root = Root::new("account-unjudged");
                    let mail = |id: &str| posted("mail", id, "1");
                    let done = root.task(1, TaskState::Done, 0);
                    root.stored(1, &mail("named"), Some(done));
                    let absent = TaskId::mint(Timestamp::from_millis(START), 99);
                    root.stored(2, &mail("unnamed"), absent);
                    let pending = root.task(2, TaskState::Pending, 0);
                    root.stored(5, &mail("waits"), Some(pending));
                    root.operation(4, OperationState::Dispatched, None);
                    support::append(&root.case.layout(), &["unread"]);
                    word("pause", &root.data, None);
                    root.logged();
                    let sound = bytes_under(&root.data);
                    let store = format!("X'{}'", "f".repeat(32));
                    let laid = |kind: RecordKind, key: &str, column: &str, value: &str| {
                        let kind = kind.code();
                        let sql = format!(
                            "UPDATE record SET {column} = {value} WHERE kind = {kind} AND key {key}"
                        );
                        change(&root.main, &sql);
                    };
                    let undecoded = |kind: RecordKind, key: &str| laid(kind, key, "body", "x'00'");
                    let swapped = |kind: RecordKind, key: &str, other: &str| {
                        let from = format!("kind = {} AND key {other}", kind.code());
                        let body = format!("(SELECT body FROM record WHERE {from} LIMIT 1)");
                        laid(kind, key, "body", &body);
                    };
                    let event = |draw: u128| {
                        let id = EventId::mint(Timestamp::from_millis(START), draw);
                        format!("X'{}'", id.expect("an id"))
                    };
                    let named_event = format!("= {}", event(1));
                    let done_task = format!("= X'{done}'");
                    let moved = mail("moved").arrival.key().clone();
                    let moved = DeliveryId::new(Source::Held.id(), moved).to_bytes();
                    let moved = format!("X'{}'", support::hex(&moved));
                    let unkept =
                        "UPDATE delivery SET key = zeroblob(600), payload = zeroblob(7550)";
                    let page = root_page(&root.spooled(), "delivery");
                    let page = format!("spool: page {page}");
                    let rows: [(&str, &str, &dyn Fn()); 21] = [
                        ("a stored body", "waits", &|| {
                            laid(RecordKind::Scope, &format!("= {store}"), "key", "X'01'");
                        }),
                        ("a stored body", "waits", &|| {
                            let long = format!("X'{}'", "f".repeat(34));
                            laid(RecordKind::Scope, &format!("= {store}"), "key", &long);
                        }),
                        ("a stored body", "waits", &|| {
                            let text = "PRAGMA writable_schema = ON; UPDATE sqlite_schema \
                                        SET sql = replace(sql, 'key BLOB', 'key ANY') WHERE name = 'record'";
                            change(&root.main, text);
                            let text = "'sixteen letters.'";
                            laid(RecordKind::Scope, &format!("= {store}"), "key", text);
                        }),
                        ("a stored body", "waits", &|| {
                            laid(RecordKind::Scope, &format!("= {store}"), "kind", "99");
                        }),
                        ("a stored body", "named", &|| {
                            laid(RecordKind::Event, &named_event, "kind", "0");
                        }),
                        ("a stored body", "named", &|| {
                            undecoded(RecordKind::Task, &format!("<> X'{done}'"));
                        }),
                        ("a stored body", "named", &|| {
                            undecoded(RecordKind::Scope, &format!("= {store}"));
                        }),
                        ("a stored body", "unnamed", &|| {
                            undecoded(RecordKind::Scope, &format!("= {store}"));
                            change(&root.spooled(), "DROP TABLE delivery");
                        }),
                        ("a stored body", "named", &|| {
                            swapped(RecordKind::Event, &named_event, &format!("= {}", event(2)));
                        }),
                        ("a stored body", "moved", &|| {
                            laid(RecordKind::Event, &named_event, "delivery", &moved);
                        }),
                        ("a stored body", "named", &|| {
                            laid(RecordKind::Event, &named_event, "key", &event(9));
                        }),
                        ("a stored body", "named", &|| {
                            swapped(RecordKind::Task, &done_task, &format!("= X'{pending}'"));
                        }),
                        ("a stored body", "named", &|| {
                            laid(
                                RecordKind::Task,
                                &done_task,
                                "claimable_from",
                                "zeroblob(8)",
                            );
                        }),
                        ("a stored body", "named", &|| {
                            let key = format!("= X'{pending}'");
                            laid(RecordKind::Task, &key, "claimable_from", "NULL");
                        }),
                        ("a stored body", "named", &|| {
                            let task = format!("X'{done}'");
                            laid(
                                RecordKind::Operation,
                                "IS NOT NULL",
                                "operation_task",
                                &task,
                            );
                        }),
                        ("a stored body", "named", &|| {
                            let (key, other) = (format!("= {store}"), format!("<> {store}"));
                            swapped(RecordKind::Scope, &key, &other);
                        }),
                        ("a stored task", "unnamed", &|| ()),
                        ("a stored task", "named", &|| {
                            root.stored(3, &mail("named"), absent);
                            change(&root.spooled(), "DROP TABLE delivery");
                        }),
                        (&page, "named", &|| change(&root.spooled(), unkept)),
                        (&page, "named", &|| {
                            let text = "PRAGMA writable_schema = ON; UPDATE sqlite_schema \
                                        SET sql = replace(sql, 'key BLOB', 'key ANY') WHERE name = 'delivery'";
                            change(&root.spooled(), text);
                            change(&root.spooled(), "UPDATE delivery SET key = 'unread'");
                        }),
                        ("spool: the schema page", "named", &|| {
                            change(&root.spooled(), "DROP TABLE delivery");
                        }),
                    ];
                    for (at, (reason, named, unjudge)) in rows.into_iter().enumerate() {
                        let row = format!("row {at}, {reason}");
                        root.lay("", &sound);
                        root.accounts(&[
                            (id("named"), "done"),
                            (id("nothing"), "absent"),
                            (id("waits"), "halted"),
                        ]);
                        unjudge();
                        assert_eq!(said(&root.case, &root.data).0, Some(0), "{row}: no record");
                        let record = [id("nothing"), id(named)].join("\n");
                        let line = refusal(&format!("not judged: {reason}"));
                        assert_eq!(root.told(record), line, "{row}");
                    }
                    root.lay("", &sound);
                    undecoded(RecordKind::Scope, &format!("<> {store}"));
                    root.accounts(&[(id("named"), "done"), (id("unread"), "spooled")]);
                    root.case.finish();
                }

                #[test]
                fn a_task_whose_time_cells_are_not_those_of_its_body_is_not_judged() {
                    let root = Root::new("account-times");
                    let made = [
                        ("ended", TaskState::Done, 0, "done"),
                        ("below", TaskState::Pending, RESTART_BOUND - 1, "open"),
                        ("bound", TaskState::Pending, RESTART_BOUND, "halted"),
                    ];
                    let (mut tasks, mut sound) = (Vec::new(), Vec::new());
                    for (draw, (name, state, grants, class)) in (1..).zip(made) {
                        let task = root.task(draw, state, grants);
                        root.stored(draw, &posted("mail", name, "1"), Some(task));
                        tasks.push(task);
                        sound.push((id(name), class));
                    }
                    let kept = bytes_under(&root.data);
                    let claimable = "claimable_from";
                    let bound = "at_restart_bound";
                    let rows = [
                        (0, claimable, "ANY", "7"),
                        (0, claimable, "ANY", "'a text.'"),
                        (1, bound, "BLOB", claimable),
                        (1, bound, "ANY", "7"),
                        (0, bound, "BLOB", "zeroblob(8)"),
                        (2, bound, "BLOB", "zeroblob(8)"),
                        (2, bound, "BLOB", "NULL"),
                        (2, bound, "ANY", "CAST(claimable_from AS TEXT)"),
                    ];
                    let unjudged = |at: usize, row: &str| {
                        assert_eq!(said(&root.case, &root.data).0, Some(0), "{row}: no record");
                        let line = refusal("not judged: a stored body");
                        assert_eq!(root.told(&sound[at].0), line, "{row}");
                    };
                    root.accounts(&sound);
                    for (at, column, class, value) in rows {
                        root.lay("", &kept);
                        root.accounts(&sound[at..=at]);
                        let text = format!(
                            "PRAGMA writable_schema = ON; UPDATE sqlite_schema \
                             SET sql = replace(sql, '{column} BLOB', '{column} {class}') WHERE name = 'record'"
                        );
                        change(&root.main, &text);
                        let (kind, key) = (RecordKind::Task.code(), tasks[at]);
                        let cell = format!(
                            "UPDATE record SET {column} = {value} WHERE kind = {kind} AND key = X'{key}'"
                        );
                        change(&root.main, &cell);
                        unjudged(at, &format!("{} with {column} {value}", made[at].0));
                    }

                    let short = "DROP INDEX record_at_restart_bound; \
                                 ALTER TABLE record DROP COLUMN at_restart_bound;";
                    let again = "ALTER TABLE record ADD COLUMN at_restart_bound BLOB; \
                                 CREATE INDEX record_at_restart_bound ON record (at_restart_bound, key, kind) \
                                 WHERE at_restart_bound IS NOT NULL;";
                    root.lay("", &kept);
                    change(&root.main, &format!("{short} {again}"));
                    unjudged(2, "no value at the bound");

                    root.lay("", &kept);
                    let back = "PRAGMA user_version = 3; UPDATE meta SET layout = 3;";
                    change(&root.main, &format!("{short} {back}"));
                    drop(root.stores());
                    let mut held = [0; 3];
                    let main = File::open(&root.main).expect("the main file");
                    let read = read_trees(&main, None, &mut |values| {
                        let kind = Value::Integer(RecordKind::Task.code().into());
                        let own = |task: &TaskId| values[1] == Value::Blob(&task.to_bytes());
                        if let Some(at) = tasks.iter().position(own).filter(|_| values[0] == kind) {
                            held[at] = values.len();
                        }
                    });
                    assert!(read.is_ok(), "a judged store: {read:?}");
                    assert_eq!(
                        held,
                        [18, 18, 19],
                        "the step fills the row at the bound alone"
                    );
                    root.accounts(&sound);
                    root.case.finish();
                }

                #[test]
                fn the_account_and_its_reader_have_one_caller_by_the_sources() {
                    let crates = Path::new(env!("CARGO_MANIFEST_DIR"));
                    let calls = |call: &str| {
                        let mut found = Vec::new();
                        for part in ["src", "../tod-store-sqlite/src"] {
                            crate::sv_02_args_refused_line::sources(&crates.join(part), &mut found);
                        }
                        let count = |(path, text): (String, String)| {
                            let name = path.rsplit_once("/src/").expect("a source").1.to_owned();
                            (name, text.matches(call).count())
                        };
                        let mut found: Vec<_> = found.into_iter().map(count).collect();
                        found.retain(|(name, count)| *count > 0 && !name.starts_with("tests"));
                        found.sort_unstable();
                        found
                    };
                    let one = |name: &str| (name.to_owned(), 1);
                    let reader = [one("serve/account.rs"), one("trees/cells.rs")];
                    assert_eq!(calls("read_first_values("), reader, "the call and the head");
                    let word = [one("main.rs")];
                    assert_eq!(calls("Account::of"), word);
                    assert_eq!(calls("account.row("), word);
                    assert_eq!(calls("account.read("), word);
                    let main = fs::read_to_string(crates.join("src/main.rs")).expect("the source");
                    let (_, body) = main.split_once("fn check(").expect("the word's function");
                    let (body, _) = body.split_once("\n}").expect("the function's end");
                    for call in ["Account::of", "account.row(", "account.read("] {
                        assert!(body.contains(call), "the word's function calls {call}");
                    }
                }

                #[test]
                fn a_hash_is_compared_in_each_digit_and_beside_a_feed() {
                    let root = Root::new("account-hash-digit");
                    let own = support::arrival("a");
                    let hash = support::hex(ContentHash::of(own.payload()).as_bytes());
                    let turned = |at: usize| {
                        let mut digits = hash.clone().into_bytes();
                        digits[at] = if digits[at] == b'0' { b'1' } else { b'0' };
                        String::from_utf8(digits).expect("digits")
                    };
                    let line = |hash: &str| format!(r#"{{"id":"a","hash":"{hash}"}}"#);
                    let both = |feed: &str, hash: &str| {
                        format!(r#"{{"id":"a","feed":"{feed}","hash":"{hash}"}}"#)
                    };
                    root.accounts(&[
                        (line(&hash), "done"),
                        (line(&turned(0)), "other"),
                        (line(&turned(1)), "other"),
                        (line(&turned(62)), "other"),
                        (line(&turned(63)), "other"),
                        (both("mail", &hash), "done"),
                        (both("ci", &hash), "other"),
                        (both("mail", &turned(63)), "other"),
                    ]);
                    root.case.finish();
                }

                #[test]
                fn a_record_that_its_owner_cannot_write_is_read() {
                    let root = Root::new("account-read-only");
                    let whole = said(&root.case, &root.data).1;
                    let record = root.case.root().join("kept");
                    fs::write(&record, id("a")).expect("the record");
                    mode(&record, 0o400);
                    let counts = "absent=0 spooled=0 unbound=0 open=0 halted=0 published=0 cancelled=0 other=0";
                    let whole = format!("{} ids=1 hashed=0 {counts} done=1\n", whole.trim_end());
                    let told = ran(&root.case, &[&root.data, &record], Stdio::piped());
                    assert_eq!(told, (Some(0), whole, String::new()));
                    root.case.finish();
                }

                #[test]
                fn a_bundle_in_the_spool_beside_a_held_event_of_its_id_is_spooled() {
                    let root = Root::bare("account-bundle-row");
                    let mail = posted("mail", "shared", "\"b\"");
                    let bundle = posted("dst", "shared", BUNDLE);
                    assert_eq!([mail.source, bundle.source], [Source::Held, Source::Triage]);
                    root.stored(1, &mail, None);
                    root.append(&bundle);
                    root.accounts(&[
                        (id("shared"), "spooled"),
                        (fed("shared", "mail"), "unbound"),
                        (fed("shared", "dst"), "spooled"),
                        (fed("shared", "mai"), "other"),
                        (fed("shared", "ds"), "other"),
                        (fed("shared", "mail2"), "other"),
                        (fed("nowhere", "Not a label"), "absent"),
                    ]);
                    root.case.finish();
                }

                #[test]
                fn a_stored_body_is_told_ahead_of_a_stored_task() {
                    let root = Root::new("account-first-reason");
                    let absent = TaskId::mint(Timestamp::from_millis(START), 99);
                    root.stored(2, &posted("mail", "unnamed", "1"), absent);
                    let task = refusal("not judged: a stored task");
                    assert_eq!(root.told(id("unnamed")), task, "the control");
                    let kind = RecordKind::Task.code();
                    let sql = format!("UPDATE record SET body = x'00' WHERE kind = {kind}");
                    change(&root.main, &sql);
                    assert_eq!(said(&root.case, &root.data).0, Some(0), "no record");
                    let body = refusal("not judged: a stored body");
                    assert_eq!(root.told(id("unnamed")), body);
                    root.case.finish();
                }

                #[test]
                fn a_root_that_the_three_reads_refuse_prints_no_row_of_the_account() {
                    let root = Root::new("account-refused-reads");
                    let record = [id("nothing"), id("a")].join("\n");
                    let sound = root.told(&record);
                    let row = "line=1 class=absent\n";
                    assert_eq!((sound.0, &sound.1[..]), (Some(1), row), "the control");
                    change(&root.blobs(), "DELETE FROM blob");
                    use support::watch::{CLOSE_NOWRITE, OPEN, during};
                    let spool = [root.spooled()];
                    let (landed, base_reads) =
                        during(root.case.root(), &spool, OPEN | CLOSE_NOWRITE, || {
                            said(&root.case, &root.data)
                        });
                    let line = landed.2.strip_prefix("tod check: ");
                    let line = line.expect("the word's line");
                    assert!(line.starts_with("events=3 unheld=3 "), "{line}");
                    assert_eq!((landed.0, &landed.1[..]), (Some(1), ""));
                    let (with_record, reads) =
                        during(root.case.root(), &spool, OPEN | CLOSE_NOWRITE, || {
                            root.told(&record)
                        });
                    assert_eq!(with_record, landed);
                    assert_eq!(
                        reads, base_reads,
                        "a refused root needs no further spool read"
                    );
                    root.case.finish();
                }

                #[test]
                fn an_account_runs_on_no_root_that_the_fourth_read_refuses() {
                    let root = Root::new("account-fourth");
                    let record = [id("nothing"), id("a"), id("unnamed")].join("\n");
                    root.publish([1]);
                    root.accounts(&[(id("a"), "done"), (id("b"), "done")]);
                    root.accounts(&[(id("nothing"), "absent"), (id("a"), "done")]);
                    let absent = TaskId::mint(Timestamp::from_millis(START), 99);
                    root.stored(2, &posted("mail", "unnamed", "1"), absent);
                    let task = refusal("not judged: a stored task");
                    assert_eq!(root.told(&record), task, "the control");
                    root.commit(Record::Operation(root.naming(3, root.own, b"absent")));
                    let members = format!(
                        "events=4 {HELD} cursors=1 apart=0 lines=1 part=0 receipt=1 lineless=0 shared=0"
                    );
                    root.lacks(&members, [1, 0], "operation");
                    let refused = said(&root.case, &root.data);
                    assert_eq!(root.told(&record), refused);
                    let (alone, reads) = spool_reads(&root, || said(&root.case, &root.data));
                    let beside = spool_reads(&root, || root.told(id("a")));
                    assert_eq!(beside, (alone, reads), "a line that reads done");
                    root.case.finish();
                }

                #[test]
                fn an_account_runs_on_no_root_that_a_trace_entry_alone_refuses() {
                    let root = Root::new("account-trace");
                    root.accounts(&[(id("a"), "done")]);
                    root.accounts(&[(id("nothing"), "absent"), (id("a"), "done")]);
                    let sound = bytes_under(&root.data);
                    let entry = || {
                        let absent = PayloadRef::Stored(ContentHash::of(b"absent"));
                        root.entry(3, root.own, absent);
                        root.lacks(
                            &format!("events=3 {HELD} cursors=1 apart=0 {UNSENT}"),
                            [0, 1],
                            "trace",
                        );
                        said(&root.case, &root.data)
                    };
                    let refused = entry();
                    for record in [id("a"), [id("nothing"), id("a")].join("\n")] {
                        assert_eq!(root.told(&record), refused, "{record}");
                    }
                    root.lay("", &sound);
                    let kind = RecordKind::Task.code();
                    let undecoded = format!("UPDATE record SET body = x'00' WHERE kind = {kind}");
                    change(&root.main, &undecoded);
                    let body = refusal("not judged: a stored body");
                    assert_eq!(root.told(id("a")), body, "the control");
                    assert_eq!(entry(), refused);
                    assert_eq!(root.told(id("a")), refused, "ahead of the account's reason");
                    root.case.finish();
                }

                fn spool_reads(
                    root: &Root,
                    word: impl FnOnce() -> Said,
                ) -> (Said, Vec<support::watch::Event>) {
                    use support::watch::{CLOSE_NOWRITE, OPEN, during};
                    let spool = [root.spooled()];
                    during(root.case.root(), &spool, OPEN | CLOSE_NOWRITE, word)
                }

                fn gain_a_project(root: &Root) -> SourceId {
                    use tod::serve::projects::{gain, judged, label};
                    use tod_core::ports::clock::InMemoryClock;
                    use tod_core::ports::entropy::InMemoryEntropy;
                    use tod_core::records::{Authority, Budget, Scope};

                    let (at, cap) = (Timestamp::from_millis(START), Cost::from_billionths(9));
                    let scope = ScopeId::mint(at, 97).expect("an id");
                    let own = CompartmentId::of(scope);
                    let private = DestinationId::new("private").expect("a destination");
                    let authority = Authority::empty().with_read(own).with_publish(private);
                    let budget = Budget::capped_at(cap);
                    root.put(own, b"");
                    root.commit(Record::Scope(Scope::new(scope, authority, budget, own, at)));
                    let cursor = SourceCursor::new(Source::Triage.id(), 60_000, scope, own, at);
                    root.commit(Record::SourceCursor(cursor));
                    root.accounts(&[(id("a"), "done"), (id("nothing"), "absent")]);
                    let project = judged(Some("acme/alpha:1".as_ref()), cap).expect("a project");
                    let ids = (InMemoryClock::new(at), InMemoryEntropy::new(653));
                    gain(&root.data, (&ids.0, &ids.1), &project).expect("the gain");
                    SourceId::new(&label("acme/alpha")).expect("a source")
                }

                #[test]
                fn a_record_on_a_root_that_holds_a_project_is_not_judged() {
                    let root = Root::new("account-project");
                    let source = gain_a_project(&root);
                    let unjudged = refusal("not judged: a stored project");
                    assert_eq!(root.told(id("a")), unjudged, "a project with no delivery");
                    let held = support::arrival("held");
                    root.spool().append(&source, &held).expect("an append");
                    for line in [id("held"), id("a"), id("nothing")] {
                        assert_eq!(root.told(&line), unjudged, "{line}");
                    }
                    let (_, alone) = spool_reads(&root, || said(&root.case, &root.data));
                    let (_, beside) = spool_reads(&root, || root.told(id("held")));
                    assert_eq!(beside, alone, "the account reads no row of the spool");
                    let malformed = "tod check: the record: line 1: form\n".to_owned();
                    assert_eq!(root.told("{}"), (Some(2), String::new(), malformed));
                    let sound = bytes_under(&root.data);
                    root.undecode(RecordKind::Task);
                    assert_eq!(root.told(id("a")), unjudged, "ahead of the other reasons");
                    root.lay("", &sound);
                    root.commit(Record::Operation(root.naming(1, root.own, b"absent")));
                    let refused = said(&root.case, &root.data);
                    assert!(refused.2.ends_with(" class=operation\n"), "{refused:?}");
                    assert_eq!(root.told(id("a")), refused, "behind each class");
                    root.case.finish();
                }

                #[test]
                fn a_record_beside_a_cursor_of_no_project_is_not_judged() {
                    let root = Root::new("account-stray-cursor");
                    root.accounts(&[(id("a"), "done")]);
                    let stray = SourceId::new("stray").expect("a source");
                    let base = root.spool().last(&stray).expect("the base's position");
                    root.cursor(&stray, base.get());
                    let members = format!("events=3 {HELD} cursors=2 apart=0 {UNSENT}");
                    root.logged().passes(&members);
                    let unjudged = refusal("not judged: a stored project");
                    assert_eq!(root.told(id("a")), unjudged);
                    root.case.finish();
                }

                #[test]
                fn a_cursor_of_any_further_source_ends_a_record_behind_each_landed_class() {
                    let root = Root::new("account-further");
                    root.publish([1]);
                    root.accounts(&[(id("a"), "done"), (id("nothing"), "absent")]);
                    let further = SourceId::new("elsewhere").expect("a source");
                    let base = root.spool().last(&further).expect("the base").get();
                    let alone = bytes_under(&root.data);
                    let unjudge = || {
                        let absent = TaskId::mint(Timestamp::from_millis(START), 99);
                        root.stored(2, &posted("mail", "unnamed", "1"), absent);
                        change(&root.spooled(), "DROP TABLE delivery");
                    };
                    unjudge();
                    let task = refusal("not judged: a stored task");
                    assert_eq!(root.told(id("unnamed")), task, "the control");
                    let unjudged = refusal("not judged: a stored project");
                    root.cursor(&further, base);
                    assert_eq!(
                        root.told(id("unnamed")),
                        unjudged,
                        "ahead of each other reason"
                    );
                    root.lay("", &alone);
                    root.cursor(&further, base);
                    assert_eq!(root.told(id("a")), unjudged, "the control");
                    let sound = bytes_under(&root.data);
                    let source = support::source();
                    let ends: [(&str, &dyn Fn()); 4] = [
                        ("payload", &|| change(&root.blobs(), "DELETE FROM blob")),
                        ("position", &|| root.cursor(&source, base)),
                        ("receipt", &|| {
                            fs::write(root.sink(), "").expect("a sink of no line");
                        }),
                        ("shared", &|| {
                            let first = Receipt::new("line-1").ok();
                            root.operation(2, OperationState::Confirmed, first);
                        }),
                    ];
                    for (class, bring) in ends {
                        root.lay("", &sound);
                        bring();
                        let landed = said(&root.case, &root.data);
                        let named = landed.2.contains(&format!(" class={class}"));
                        assert!(named, "{class}: {landed:?}");
                        assert_eq!(root.told(id("a")), landed, "{class}");
                    }
                    root.case.finish();
                }

                #[test]
                fn a_root_that_holds_a_project_reads_as_any_whole_root_with_no_record() {
                    let root = Root::new("account-project-alone");
                    let source = gain_a_project(&root);
                    let members = format!("events=3 {HELD} cursors=3 apart=0 {UNSENT}");
                    root.logged().passes(&members);
                    let held = support::arrival("held");
                    root.spool().append(&source, &held).expect("an append");
                    root.logged().passes(&members);
                    root.case.finish();
                }

                #[test]
                fn the_row_at_the_least_position_decides_for_its_key() {
                    let root = Root::new("account-least-row");
                    root.append(&posted("mail", "twice", "1"));
                    root.append(&posted("ci", "twice", "1"));
                    let least = "(SELECT min(position) FROM delivery)";
                    let last = format!("UPDATE delivery SET rowid = 9 WHERE position = {least}");
                    change(&root.spooled(), &last);
                    root.accounts(&[
                        (id("twice"), "spooled"),
                        (fed("twice", "mail"), "spooled"),
                        (fed("twice", "ci"), "other"),
                    ]);
                    assert_eq!(start(&root.case), 0, "the take-in");
                    let mut events = support::events(&root.stores().records);
                    events.retain(|event| event.delivery_id.key().as_str() == "twice");
                    let kinds: Vec<_> = events.iter().map(|event| event.kind.as_str()).collect();
                    assert_eq!(kinds, ["feed.mail"], "the first feed's event alone");
                    root.accounts(&[
                        (id("twice"), "done"),
                        (fed("twice", "mail"), "done"),
                        (fed("twice", "ci"), "other"),
                    ]);
                    root.case.finish();
                }

                #[test]
                fn a_done_task_beside_an_operation_that_is_not_confirmed_is_not_judged() {
                    let root = Root::new("account-done-unconfirmed");
                    for (draw, name) in [(1, "bare"), (2, "confirmed"), (3, "both")] {
                        let task = root.task(draw, TaskState::Done, 0);
                        root.stored(draw, &posted("mail", name, "1"), Some(task));
                    }
                    root.publish([2, 3]);
                    root.task(4, TaskState::Done, 0);
                    root.operation(4, OperationState::Dispatched, None);
                    let early = TaskId::mint(Timestamp::from_millis(START), 5);
                    root.stored(5, &posted("mail", "early", "1"), early);
                    root.task(5, TaskState::Done, 0);
                    let sound = bytes_under(&root.data);
                    let names = ["bare", "confirmed", "both", "early"];
                    let done = names.map(|name| (id(name), "done"));
                    let task = refusal("not judged: a stored task");
                    let states = [
                        OperationState::Intended,
                        OperationState::Dispatched,
                        OperationState::Failed,
                        OperationState::Unknown,
                    ];
                    for state in states {
                        for (draw, name, effect) in [
                            (1, "bare", "one"),
                            (3, "both", "one"),
                            (3, "both", "two"),
                            (5, "early", "one"),
                        ] {
                            let row = format!("{state:?}, {name}, {effect}");
                            root.lay("", &sound);
                            root.accounts(&done);
                            root.beside(draw, effect, "private", state);
                            assert_eq!(said(&root.case, &root.data).0, Some(0), "{row}");
                            assert_eq!(root.told(id(name)), task, "{row}");
                            root.accounts(&[(id("confirmed"), "done")]);
                        }
                        let row = format!("{state:?} and another, ahead of a confirmed one");
                        root.lay("", &sound);
                        root.beside(1, "one", "private", state);
                        root.beside(1, "two", "private", OperationState::Dispatched);
                        root.publish([1]);
                        assert_eq!(said(&root.case, &root.data).0, Some(0), "{row}");
                        assert_eq!(root.told(id("bare")), task, "{row}");
                        root.accounts(&[(id("confirmed"), "done")]);
                    }
                    root.case.finish();
                }

                #[test]
                fn a_row_whose_own_fields_do_not_read_is_not_judged() {
                    let root = Root::new("account-unread-fields");
                    let longest = "k".repeat(256);
                    root.stored(1, &posted("mail", &longest, "1"), None);
                    root.append(&posted("mail", "unread", "1"));
                    let sound = bytes_under(&root.data);
                    let page = root_page(&root.spooled(), "delivery");
                    let page = format!("spool: page {page}");
                    let spool = |column: &str, value: &str| {
                        let sql = format!("UPDATE delivery SET {column} = {value}");
                        change(&root.spooled(), &sql);
                    };
                    let event = |value: &str| {
                        let id = EventId::mint(Timestamp::from_millis(START), 1);
                        let id = id.expect("an id");
                        let sql =
                            format!("UPDATE record SET delivery = {value} WHERE key = X'{id}'");
                        change(&root.main, &sql);
                    };
                    let text = |text: &str| format!("CAST('{text}' AS BLOB)");
                    let lines = [id("unread"), fed("unread", "mail"), id("nothing")];
                    let taken: [(&dyn Fn(), [&str; 3]); 5] = [
                        (&|| (), ["spooled", "spooled", "absent"]),
                        (
                            &|| spool("kind", &text("feed.ci")),
                            ["spooled", "other", "absent"],
                        ),
                        (&|| spool("key", &text("Another key")), ["absent"; 3]),
                        (&|| spool("source", &text("project-7")), ["absent"; 3]),
                        (
                            &|| event("X'046D61696C0162'"),
                            ["spooled", "spooled", "absent"],
                        ),
                    ];
                    for (lay, classes) in taken {
                        root.lay("", &sound);
                        lay();
                        let lines: Vec<_> = lines.iter().cloned().zip(classes).collect();
                        root.accounts(&lines);
                    }
                    let refused: [(&str, &dyn Fn()); 11] = [
                        (&page, &|| spool("kind", &text("Feed.mail"))),
                        (&page, &|| spool("kind", "X'FF'")),
                        (&page, &|| spool("kind", "X''")),
                        (&page, &|| spool("key", "X''")),
                        (&page, &|| spool("key", "X'FF'")),
                        (&page, &|| spool("source", "X''")),
                        ("a stored body", &|| event("NULL")),
                        ("a stored body", &|| event("X''")),
                        ("a stored body", &|| event("X'046D61696C'")),
                        ("a stored body", &|| event("X'046D61696C0262'")),
                        ("a stored body", &|| event("X'046D61696C00'")),
                    ];
                    for (at, (reason, damage)) in refused.into_iter().enumerate() {
                        root.lay("", &sound);
                        damage();
                        let row = format!("row {at}, {reason}");
                        assert_eq!(said(&root.case, &root.data).0, Some(0), "{row}");
                        for line in &lines {
                            let unjudged = refusal(&format!("not judged: {reason}"));
                            assert_eq!(root.told(line), unjudged, "{row}: {line}");
                        }
                    }
                    root.case.finish();
                }
            }
        }
    }
}

mod a_seeking_pass_over_the_file_store {
    use super::*;
    use tod_core::ports::record_store::RecordStore;
    use tod_core::records::Key;

    #[test]
    fn a_start_with_nothing_unread_commits_the_source_s_row_only_past_the_bound_of_its_check() {
        let case = Case::new("serve-seek-fresh-check");
        let row = || {
            let records = support::open_records(&case.layout(), &StoreClock::at(START));
            let row = records.get(&Key::SourceCursor(support::source()));
            row.expect("a read").expect("the source's row")
        };
        assert_eq!(start(&case), 0);
        let first = row();
        for (age, commits) in [(0, 0), (937, 0), (938, 1)] {
            let log = Log::default();
            let later = StoreClock::at(START + age);
            let host = support::host(&later, log.wait(|_| Woke::Done), log.stops());
            assert_eq!(support::entry(support::line(), case.root(), host), 0);
            let seen = log.seen();
            assert!(
                matches!(&seen[..], [Seen::Stepped(only), Seen::Waited(_)] if support::idle(only)),
                "one pass with nothing unread at {age}: {seen:?}"
            );
            assert_eq!(row().version(), first.version() + commits, "{age}");
            assert_eq!(row() == first, commits == 0, "{age}");
        }
        case.finish();
    }
}

mod a_due_wait_beside_a_planted_failed_read {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use tod::serve::{run::Stepper, setup, wire};
    use tod_core::port_error::{PortError, PortErrorKind};
    use tod_core::ports::intake::{Batch, Intake};
    use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
    use tod_core::records::{
        CancelRule, CompartmentId, CorrelationId, Key, Position, Serves, SourceId, Task, TaskId,
        TaskState, Timestamp, Trigger, Wait, WaitState,
    };

    struct FailsFirst(Arc<dyn Intake>, AtomicBool);

    impl Intake for FailsFirst {
        fn read(&self, source: &SourceId, at: Position, max: usize) -> Result<Batch, PortError> {
            if self.1.swap(true, Ordering::SeqCst) {
                return self.0.read(source, at, max);
            }
            let kind = PortErrorKind::Unavailable;
            Err(PortError::new(kind, "the planted first read fails"))
        }

        fn ack(&self, source: &SourceId, through: Position) -> Result<(), PortError> {
            self.0.ack(source, through)
        }

        fn last(&self, source: &SourceId) -> Result<Position, PortError> {
            self.0.last(source)
        }
    }

    #[test]
    fn is_completed_by_its_answer_at_the_service_s_next_step() {
        let case = Case::new("serve-due-beside-unread");
        let clock = StoreClock::at(START);
        let wired = support::wired(&case, &clock);
        let records = &wired.opened.records;
        let (at, due) = [START, START + 1_000].map(Timestamp::from_millis).into();
        let (_, root) = setup::intake_root(&**records).expect("the registration");
        let (scope, home) = (root.id, CompartmentId::of(root.id));
        let id = TaskId::mint(at, 0x771).expect("a task id");
        let awaited = CorrelationId::mint(at, 0x771).expect("a correlation id");
        let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
        let wait = Wait::new(awaited, id, trigger, due, rule, scope, home, at);
        let mut task = Task::new(id, Serves::Goal, scope, home, at);
        task.state = TaskState::Waiting;
        let rows = Transaction::new()
            .put(Record::Task(task), Expect::Absent)
            .put(Record::Wait(wait), Expect::Absent);
        records.commit(rows).expect("the parked task and its wait");
        let answer = support::arrival("answer").with_correlation_id(awaited);
        let pushed = wired.opened.spool.append(&support::source(), &answer);
        pushed.expect("the answer stands ahead of the deadline");
        clock.advance(1_000);
        let (host_clock, entropy) = (wired.clock.clone(), wired.entropy.clone());
        let mut ports = wire::service_ports(&wired.opened, &wired.fixed, host_clock, entropy);
        ports.intake = Arc::new(FailsFirst(ports.intake, AtomicBool::new(false)));
        let mut stepper = Stepper::new(ports, wired.fixed.runner.clone()).expect("a worker");
        let read = [(); 2].map(|()| {
            stepper.step();
            let row = records.get(&Key::Wait(awaited)).expect("a read");
            match row.expect("the wait's row").into_record() {
                Record::Wait(wait) => wait.state,
                other => panic!("{other:?} under a wait's key"),
            }
        });
        assert_eq!(read, [WaitState::Open, WaitState::Completed]);
        drop((stepper, wired));
        case.finish();
    }
}

mod a_chunk_through_the_wiring_reaches_the_file_adapters_batch {
    use super::*;
    use std::collections::BTreeSet;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tod::serve::layout::Layout;
    use tod::serve::run::Stepper;
    use tod::serve::wire;
    use tod_blob_fs::{Durability, FsBlobStore};
    use tod_core::port_error::PortError;
    use tod_core::ports::blob_store::{BlobStore, BoundedBlob};
    use tod_core::ports::runner::Runner;
    use tod_core::ports::wiring::Ports;
    use tod_core::records::{CompartmentId, ContentHash, DeliveryId};

    /// `PutByPut` exercises the default `BlobStore::put_batch`, which calls `put` once a payload.
    struct PutByPut(Arc<FsBlobStore>);

    impl BlobStore for PutByPut {
        fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
            self.0.put(compartment, bytes)
        }

        fn get(
            &self,
            compartment: CompartmentId,
            hash: &ContentHash,
        ) -> Result<Option<Vec<u8>>, PortError> {
            self.0.get(compartment, hash)
        }
    }

    /// The commit hook observes only the connection adopted for `compartment`.
    fn counted(blobs: &Path, compartment: CompartmentId) -> (Arc<FsBlobStore>, Arc<AtomicUsize>) {
        let file = blobs.join(format!("{}.db", compartment.scope()));
        let mut connection =
            rusqlite::Connection::open(file).expect("the compartment's file opens");
        let commits = Arc::new(AtomicUsize::new(0));
        let seen = Arc::clone(&commits);
        connection
            .commit_hook(Some(move || {
                seen.fetch_add(1, Ordering::SeqCst);
                false
            }))
            .expect("the commit hook");
        let handle = Arc::new(FsBlobStore::open(blobs).expect("a second handle"));
        handle
            .adopt(compartment, connection)
            .expect("the adopted connection");
        (handle, commits)
    }

    fn chunk(name: &str) -> Vec<String> {
        (0..30).map(|nth| format!("{name}-{nth}")).collect()
    }

    fn commits_in_one_step(
        layout: &Layout,
        ports: Ports,
        runner: Arc<dyn Runner>,
        ids: &[String],
        commits: &AtomicUsize,
    ) -> usize {
        let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
        support::append(layout, &ids);
        let mut stepper = Stepper::new(ports, runner).expect("a worker");
        let before = commits.load(Ordering::SeqCst);
        let stepped = stepper.step();
        let after = commits.load(Ordering::SeqCst);
        assert!(
            matches!(&stepped, Stepped::Paused(took) if took.stored == ids.len()),
            "the step took in the whole chunk: {stepped:?}"
        );
        after - before
    }

    #[test]
    fn a_chunk_is_one_commit_through_the_wiring_and_one_a_payload_through_the_ports_default() {
        let case = Case::new("serve-chunk-batch");
        let clock = StoreClock::at(START);
        let mut wired = support::wired(&case, &clock);
        let layout = wired.layout.clone();
        let compartment = CompartmentId::of(support::registered(&*wired.opened.records));
        let (handle, commits) = counted(&layout.data().join("blobs"), compartment);
        assert_eq!(handle.durability(), Durability::Full);
        wired.opened.blobs = Arc::clone(&handle);
        support::pause(&layout, &clock);
        let (host_clock, entropy) = (wired.clock.clone(), wired.entropy.clone());
        let ports = wire::service_ports(&wired.opened, &wired.fixed, host_clock, entropy);
        let mut control = ports.clone();
        control.blob_store = Arc::new(PutByPut(handle));
        let (through_wiring, through_default) = (chunk("wired"), chunk("default"));
        let runner = wired.fixed.runner.clone();
        assert_eq!(
            commits_in_one_step(&layout, ports, runner.clone(), &through_wiring, &commits),
            1,
            "one commit for the chunk through the wiring's ports"
        );
        assert_eq!(
            commits_in_one_step(&layout, control, runner, &through_default, &commits),
            30,
            "one commit a payload through the port's default batch"
        );
        drop(wired);
        let stores = tod::stores::open_on(layout.data(), clock.host()).expect("the stores open");
        let events = support::events(&stores.records);
        assert_eq!(events.len(), 60, "{events:?}");
        let mut hashes = BTreeSet::new();
        for id in through_wiring.iter().chain(&through_default) {
            let arrival = support::arrival(id);
            let delivery = DeliveryId::new(support::source(), arrival.key().clone());
            let found: Vec<_> = events
                .iter()
                .filter(|event| event.delivery_id == delivery)
                .collect();
            assert_eq!(found.len(), 1, "{id}: {events:?}");
            let (hash, home) = (found[0].payload_hash, found[0].compartment);
            assert_eq!(home, compartment, "{id}: the registered compartment");
            assert_eq!(hash, ContentHash::of(arrival.payload()), "{id}");
            assert!(hashes.insert(hash), "{id}: a hash of its own");
            let bound = arrival.payload().len() as u64;
            match stores.blobs.get_within(home, &hash, bound).expect("a read") {
                BoundedBlob::Within(stored) => assert_eq!(stored, arrival.payload(), "{id}"),
                answer @ (BoundedBlob::Longer(_) | BoundedBlob::Absent) => {
                    panic!("{id}: {answer:?} within {bound} bytes under {home:?} and {hash:?}")
                }
            }
        }
        drop(stores);
        case.finish();
    }
}

mod the_loop_notes_arrivals_at_the_blob_store_s_handle {
    use super::*;
    use tod::serve::run::{Faults, Stepper};
    use tod::serve::wire::{self, Wired};
    use tod_blob_fs::FsBlobStore;
    use tod_core::port_error::PortError;
    use tod_core::ports::blob_store::BlobStore;
    use tod_core::ports::runner::{InMemoryRunner, PeerMove, ScriptedPeer};
    use tod_core::records::{CompartmentId, ContentHash};
    use tod_core::run::RunReply;

    #[test]
    fn an_empty_first_pass_makes_no_note_and_the_first_delivery_makes_one() {
        one_delivery("serve-arrivals-empty", false);
    }

    #[test]
    fn one_delivery_is_one_note_in_a_run_of_three_steps_or_more() {
        one_delivery("serve-arrivals-note", true);
    }

    fn one_delivery(name: &str, preloaded: bool) {
        let case = Case::new(name);
        let clock = StoreClock::at(START);
        let wired = support::wired(&case, &clock);
        let layout = wired.layout.clone();
        if preloaded {
            support::append(&layout, &["a"]);
        }
        let Wired {
            mut health,
            opened,
            fixed,
            clock: host_clock,
            entropy,
            producer,
            ..
        } = wired;
        health.write(Status::Healthy).expect("the settled line");
        let ports = wire::service_ports(&opened, &fixed, host_clock, entropy);
        let faults = Faults::of(&opened, &producer);
        let stepper = Stepper::new(ports, fixed.runner.clone()).expect("a worker");
        let board = support::board(&stepper, &health, &opened.spool);
        let log = Log::default();
        let blobs = opened.blobs.clone();
        let wait = log.wait(move |waits| {
            if waits == 1 {
                assert_eq!(blobs.notes(), u64::from(preloaded), "at the first wait");
                if !preloaded {
                    support::append(&layout, &["a"]);
                }
                Woke::Again
            } else {
                Woke::Done
            }
        });
        let (wait, stops) = support::guarded(wait, log.stops());
        let status = support::looped(stepper, &faults, wait, &stops, &mut health, &board);
        let steps = log.steps();
        assert_eq!((status, opened.blobs.notes()), (0, 1), "{steps:?}");
        assert!(steps.len() >= 3, "{steps:?}");
        drop((health, faults, stops, opened));
        support::delivered(&case.layout(), &clock, &["a"]);
        case.finish();
    }

    struct Noting(Arc<FsBlobStore>, Arc<Mutex<Vec<u64>>>);

    impl BlobStore for Noting {
        fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
            let mut read = self.1.lock().unwrap_or_else(PoisonError::into_inner);
            read.push(self.0.notes());
            drop(read);
            self.0.put(compartment, bytes)
        }

        fn get(
            &self,
            compartment: CompartmentId,
            hash: &ContentHash,
        ) -> Result<Option<Vec<u8>>, PortError> {
            self.0.get(compartment, hash)
        }
    }

    #[test]
    fn the_note_of_a_moved_cursor_stands_ahead_of_the_next_step_s_put() {
        let case = Case::new("serve-arrivals-order");
        let clock = StoreClock::at(START);
        let wired = support::wired(&case, &clock);
        let layout = wired.layout.clone();
        support::pause(&layout, &clock);
        support::append(&layout, &["a"]);
        let Wired {
            mut health,
            opened,
            fixed,
            clock: host_clock,
            entropy,
            producer,
            ..
        } = wired;
        health.write(Status::Healthy).expect("the settled line");
        let read = Arc::new(Mutex::new(Vec::new()));
        let mut ports = wire::service_ports(&opened, &fixed, host_clock, entropy);
        ports.blob_store = Arc::new(Noting(Arc::clone(&opened.blobs), Arc::clone(&read)));
        let faults = Faults::of(&opened, &producer);
        let stepper = Stepper::new(ports, fixed.runner.clone()).expect("a worker");
        let board = support::board(&stepper, &health, &opened.spool);
        let second = Mutex::new(Some("b"));
        let stops = support::stops(move |stop| {
            if let Stop::Stepped(_) = stop
                && let Some(id) = second.lock().unwrap_or_else(PoisonError::into_inner).take()
            {
                support::append(&layout, &[id]);
            }
        });
        let (wait, stops) = support::guarded(support::done_at_first_wait(), stops);
        let status = support::looped(stepper, &faults, wait, &stops, &mut health, &board);
        let read = read.lock().unwrap_or_else(PoisonError::into_inner).clone();
        assert_eq!((status, read), (0, vec![0, 1]), "the notes at each put");
        drop((health, faults, stops, opened));
        case.finish();
    }

    struct Hanging;

    impl ScriptedPeer for Hanging {
        fn next(&mut self, _: Option<&RunReply>) -> PeerMove {
            PeerMove::Hang
        }
    }

    #[test]
    fn a_take_in_of_an_idle_step_is_one_note_ahead_of_the_wait() {
        let case = Case::new("serve-arrivals-idle");
        let clock = StoreClock::at(START);
        let wired = support::wired(&case, &clock);
        let layout = wired.layout.clone();
        support::append(&layout, &["a"]);
        let Wired {
            mut health,
            opened,
            fixed,
            clock: host_clock,
            entropy,
            producer,
            ..
        } = wired;
        health.write(Status::Healthy).expect("the settled line");
        let ports = wire::service_ports(&opened, &fixed, host_clock, entropy);
        let faults = Faults::of(&opened, &producer);
        let runner = InMemoryRunner::default();
        runner.on_submit(Box::new(|_| Box::new(Hanging)));
        let stepper = Stepper::new(ports, Arc::new(runner)).expect("a worker");
        let board = support::board(&stepper, &health, &opened.spool);
        let log = Log::default();
        let read = Arc::new(Mutex::new(Vec::new()));
        let (notes, blobs, later) = (Arc::clone(&read), opened.blobs.clone(), clock.clone());
        let wait = log.wait(move |waits| {
            let mut notes = notes.lock().unwrap_or_else(PoisonError::into_inner);
            notes.push(blobs.notes());
            if waits == 1 {
                support::append(&layout, &["b"]);
                later.advance(1_000);
            }
            if waits < 3 { Woke::Again } else { Woke::Done }
        });
        let (wait, stops) = support::guarded(wait, log.stops());
        let status = support::looped(stepper, &faults, wait, &stops, &mut health, &board);
        let steps = log.steps();
        let idle: Vec<_> = steps.iter().map(support::idle).collect();
        assert_eq!(idle, [false, false, true, true, true], "{steps:?}");
        let read = read.lock().unwrap_or_else(PoisonError::into_inner).clone();
        assert_eq!((status, read), (0, vec![1, 2, 2]), "the notes at each wait");
        assert_eq!(support::events(&*opened.records).len(), 2, "both taken in");
        drop((health, faults, stops, opened));
        case.finish();
    }

    #[test]
    fn a_step_that_reads_no_store_row_makes_no_note() {
        use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
        use tod_core::records::{Budget, Cost, Scope, Timestamp};

        let case = Case::new("serve-arrivals-unread");
        let clock = StoreClock::at(START);
        let wired = support::wired(&case, &clock);
        support::append(&wired.layout, &["a"]);
        let Wired {
            mut health,
            opened,
            fixed,
            clock: host_clock,
            entropy,
            producer,
            ..
        } = wired;
        let mut row = Scope::store(Timestamp::from_millis(START));
        row.budget = Budget::capped_at(Cost::from_billionths(1));
        let planted = Transaction::new().put(Record::Scope(row), Expect::Absent);
        opened.records.commit(planted).expect("the planted row");
        health.write(Status::Healthy).expect("the settled line");
        let ports = wire::service_ports(&opened, &fixed, host_clock, entropy);
        let faults = Faults::of(&opened, &producer);
        let stepper = Stepper::new(ports, fixed.runner.clone()).expect("a worker");
        let board = support::board(&stepper, &health, &opened.spool);
        let log = Log::default();
        let wait = log.wait(|waits| if waits < 2 { Woke::Again } else { Woke::Done });
        let (wait, stops) = support::guarded(wait, log.stops());
        let status = support::looped(stepper, &faults, wait, &stops, &mut health, &board);
        let steps = log.steps();
        assert_eq!(steps, [Stepped::Unread, Stepped::Unread], "{steps:?}");
        assert_eq!((status, opened.blobs.notes()), (0, 0), "{steps:?}");
        assert!(
            support::events(&*opened.records).is_empty(),
            "none taken in"
        );
        drop((health, faults, stops, opened));
        case.finish();
    }
}

mod the_state_directories_at_the_entry {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn a_root_that_does_not_resolve_is_named_on_standard_error() {
        let case = Case::new("serve-root-gone");
        let ran = support::spawn("child", "gone", case.root(), &LINE);
        assert_eq!(ran.status.code(), Some(1), "{ran:?}");
        let absent = std::io::Error::from_raw_os_error(2);
        assert_eq!(stderr(&ran), format!("tod serve: root: .: {absent}\n"));
        let left = support::listing(case.root());
        assert_eq!(left, Vec::new(), "no var and no working directory");
        case.finish();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_failed_read_of_the_run_s_user_is_named_on_standard_error() {
        let case = Case::new("serve-run-user");
        let command = support::rerun("child", "no user", case.root(), &LINE);
        let ran = support::ran(capped(&command), "no user");
        assert_eq!(ran.status.code(), Some(1), "{}", stderr(&ran));
        let full = std::io::Error::from_raw_os_error(24);
        let line = format!("tod serve: root: the run's user: {full}\n");
        assert_eq!(stderr(&ran), line);
        assert_eq!(support::listing(case.root()), Vec::new(), "no var");
        case.finish();
    }

    fn mode(path: &Path) -> u32 {
        let found = std::fs::symlink_metadata(path).expect("the directory reads");
        found.permissions().mode() & 0o7777
    }

    fn set(dir: &Path, mode: u32) {
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(mode)).expect("a mode");
    }

    #[test]
    fn a_var_or_var_tod_with_a_bit_for_a_group_or_others_ends_the_start_with_nothing_written() {
        for (at, opened) in [("var", 0o750), ("var/tod", 0o705)] {
            let case = Case::new("serve-state-dirs");
            let dir = case.root().join(at);
            support::private_dirs(&dir);
            set(&dir, opened);
            let (stops, written) = support::written();
            let clock = StoreClock::at(START);
            let host = support::host(&clock, support::done_at_first_wait(), stops);
            assert_eq!(
                support::entry(support::line(), case.root(), host),
                1,
                "{at}"
            );
            assert_eq!(
                support::words_of(&written),
                Vec::<&str>::new(),
                "{at}: no write"
            );
            assert!(!case.layout().health().exists(), "{at}: no health file");
            assert_eq!(mode(&dir), opened, "{at}: the mode stands");
            assert_eq!(
                support::listing(&dir),
                Vec::new(),
                "{at}: nothing is made in it"
            );
            set(&dir, 0o700);
            assert_eq!(start(&case), 0, "{at}: the control starts");
            assert_eq!(support::status(&case.layout()), support::healthy(), "{at}");
            case.finish();
        }
    }

    #[test]
    fn a_refused_state_directory_is_named_on_standard_error() {
        let denied = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        for row in [
            "var 0750",
            "var/tod 0705",
            "var a link",
            "no var",
            "var 0055",
        ] {
            let case = Case::new("serve-state-dirs-named");
            let (var, uid) = (case.root().join("var"), user(&case));
            let (dir, found) = match row {
                "var a link" => {
                    let elsewhere = case.root().join("elsewhere");
                    support::private_dirs(&elsewhere);
                    std::os::unix::fs::symlink(&elsewhere, &var).expect("a link at var");
                    let refused = std::io::Error::from(std::io::ErrorKind::NotADirectory);
                    (var.clone(), format!("a link: {refused}"))
                }
                "no var" => {
                    set(case.root(), 0o500);
                    let absent = std::fs::symlink_metadata(&var).expect_err("no var");
                    let refused = match std::fs::create_dir(&var) {
                        Err(refused) => refused,
                        Ok(()) => {
                            std::fs::remove_dir(&var).expect("the probe's var is removed");
                            set(case.root(), 0o700);
                            let arm = "no var: the process makes var under a root of mode 0500";
                            support::waived("serve-state-dirs-no-var", arm);
                            case.finish();
                            continue;
                        }
                    };
                    (var.clone(), format!("{absent}: {refused}"))
                }
                _ => {
                    let (at, opened) = row.split_once(' ').expect("a row");
                    let opened = u32::from_str_radix(opened, 8).expect("a mode");
                    let dir = case.root().join(at);
                    support::private_dirs(&dir);
                    set(&dir, opened);
                    let state = format!("a directory, mode {opened:04o}, user {uid}");
                    (dir, format!("{state}: {denied}"))
                }
            };
            let ran = support::spawn("child", CHILD, case.root(), &LINE);
            assert_eq!(ran.status.code(), Some(1), "{row}: {ran:?}");
            let line = format!("tod serve: root: {}: {found}\n", dir.display());
            assert_eq!(stderr(&ran), line, "{row}");
            set(case.root(), 0o700);
            if dir.is_dir() {
                set(&dir, 0o700);
            }
            let health = std::fs::symlink_metadata(case.layout().health());
            let absent = health.is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound);
            assert!(absent, "{row}: no health file");
            case.finish();
        }
    }
}

mod the_set_ups_syncs_at_the_entry {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::os::unix::fs::MetadataExt;
    use std::path::PathBuf;
    use tod::serve::layout::{HEALTH, SINK, SPOOL};

    type Identity = (u64, u64);

    thread_local! {
        static CALLS: RefCell<Vec<Identity>> = const { RefCell::new(Vec::new()) };
        static FAIL_AT: Cell<usize> = const { Cell::new(0) };
        static ASKS: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
    }

    fn asked(dir: &Path) -> Option<String> {
        ASKS.with_borrow_mut(|asks| asks.push(dir.to_path_buf()));
        Some(tod::serve::host::XFS.to_owned())
    }

    fn failing(file: &std::fs::File) -> std::io::Result<()> {
        let found = file.metadata()?;
        let calls = CALLS.with_borrow_mut(|calls| {
            calls.push((found.dev(), found.ino()));
            calls.len()
        });
        if calls == FAIL_AT.get() {
            return Err(std::io::Error::other("a planted failed sync"));
        }
        file.sync_all()
    }

    fn start_failing(case: &Case, at: usize) -> (u8, Vec<Identity>) {
        FAIL_AT.set(at);
        CALLS.with_borrow_mut(Vec::clear);
        ASKS.with_borrow_mut(Vec::clear);
        let clock = StoreClock::at(START);
        let mut host = support::host(&clock, support::done_at_first_wait(), support::no_stops());
        host.fns.sync = failing;
        host.fns.file_system = asked;
        let status = support::entry(support::line(), case.root(), host);
        (status, CALLS.take())
    }

    fn identity(path: &Path) -> Identity {
        let found = std::fs::symlink_metadata(path).expect("the name reads");
        (found.dev(), found.ino())
    }

    fn names(dir: &Path) -> Vec<String> {
        let listing = support::listing(dir);
        sv_05_setup_acts_by_what_it_finds::names(&listing)
            .into_iter()
            .map(str::to_owned)
            .collect()
    }

    fn tree(dir: &Path) -> Vec<(PathBuf, Identity)> {
        let mut tree = Vec::new();
        let mut pending = vec![dir.to_path_buf()];
        while let Some(path) = pending.pop() {
            let found = std::fs::symlink_metadata(&path).expect("the name reads");
            if found.is_dir() {
                for entry in std::fs::read_dir(&path).expect("a listing") {
                    pending.push(entry.expect("an entry").path());
                }
            }
            tree.push((path, (found.dev(), found.ino())));
        }
        tree.sort();
        tree
    }

    #[test]
    fn a_failed_sync_of_the_sink_or_of_the_staging_directory_ends_the_start_with_sink() {
        for at in [1, 2] {
            let case = Case::new("serve-sync-sink");
            let (status, calls) = start_failing(&case, at);
            assert_eq!(status, 1, "sync {at}");
            assert_eq!(
                support::status(&case.layout()),
                support::unhealthy("sink"),
                "sync {at}"
            );
            let tod = case.layout().tod().to_path_buf();
            let left = names(&tod);
            let staging = left.iter().find(|name| name.starts_with("setup-"));
            let staging = tod.join(staging.expect("one staging directory"));
            assert_eq!(left.len(), 2, "{left:?}: the health file and one leftover");
            assert!(left.contains(&HEALTH.to_owned()), "{left:?}");
            assert_eq!(names(&staging), [SINK], "sync {at}: the sink's file alone");
            let handed = [identity(&staging.join(SINK)), identity(&staging)];
            assert_eq!(
                calls,
                handed[..at],
                "sync {at}: the failed call is the last"
            );
            assert_eq!(start(&case), 0, "sync {at}: the next start");
            assert_eq!(
                support::status(&case.layout()),
                support::healthy(),
                "sync {at}"
            );
            case.finish();
        }
    }

    #[test]
    fn a_failed_sync_of_var_tod_ends_the_start_with_stores_and_leaves_data_as_it_stands() {
        let case = Case::new("serve-sync-tod");
        let layout = case.layout();
        let (status, calls) = start_failing(&case, 3);
        assert_eq!(status, 1, "a first start");
        assert_eq!(
            support::status(&case.layout()),
            support::unhealthy("stores"),
            "a first start"
        );
        assert_eq!(
            names(layout.data()),
            ["blobs", "records", SINK, SPOOL],
            "data stands whole"
        );
        let handed = [
            layout.data().join(SINK),
            layout.data().to_path_buf(),
            layout.tod().to_path_buf(),
        ];
        assert_eq!(
            calls,
            handed.map(|path| identity(&path)),
            "the failed call is the last"
        );
        let asked = ASKS.take();
        assert_eq!(asked, [layout.tod()], "no ask behind the failed sync");
        assert_eq!(start(&case), 0, "the next start");
        assert_eq!(support::status(&layout), support::healthy());
        let before = tree(layout.data());
        let (status, calls) = start_failing(&case, 1);
        assert_eq!(status, 1, "a standing root");
        assert_eq!(
            support::status(&case.layout()),
            support::unhealthy("stores"),
            "a standing root"
        );
        assert_eq!(
            calls,
            [identity(layout.tod())],
            "the failed call is the last"
        );
        assert_eq!(
            ASKS.take(),
            Vec::<PathBuf>::new(),
            "no ask on a standing root"
        );
        assert_eq!(
            tree(layout.data()),
            before,
            "no name or inode under data changes"
        );
        assert_eq!(start(&case), 0, "the next start on the standing root");
        assert_eq!(support::status(&layout), support::healthy());
        case.finish();
    }
}

#[cfg(target_os = "linux")]
mod the_word_replace_spool_on_a_stopped_root {
    use super::cq_17_a_root_has_one_owning_process::{holder, queue, released};
    use super::sv_05_setup_acts_by_what_it_finds::names;
    use super::sv_10_the_start_reads_the_registration_it_set_up::admitted;
    use super::the_status_judges_a_root_as_a_start_does::{at_the_ceiling, word};
    use super::*;
    use std::any::Any;
    use std::fs::{self, Permissions};
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::PathBuf;
    use std::process::{Command, Stdio};
    use support::{OUT, watch};
    use tod::serve::replace::replace;
    use tod::stores;
    use tod_core::records::Timestamp;
    use tod_intake_spool::{FILE_NAME, IntakeSpool, LOCK_FILE};

    const BASE: u64 = START << 20;
    const DRAINED: (u64, &str, u64) = (1_048_573, "open", BASE + 3);
    const WHOLE: &str = "the spool's whole range is left (left=1048576); nothing is to replace";
    const ALONE: &str = "TOD_SERVE_REPLACE_ALONE";
    const ENTERED: &str = "@replace alone";

    type Said = (Option<i32>, String, String);
    type Listed = Vec<(String, u64)>;
    type Reading = ((Listed, Listed), (u64, u64, u64));

    fn data(case: &Case) -> PathBuf {
        case.layout().data().to_path_buf()
    }

    fn drained(case: &Case) {
        assert_eq!(start(case), 0);
        support::append(&case.layout(), &["a", "b", "c"]);
        assert_eq!(start(case), 0);
    }

    fn positions(spool: &Path) -> (u64, u64, u64) {
        let spool = IntakeSpool::open(spool).expect("the case's spool handle");
        let source = support::source();
        let left = spool.left(&source).expect("what is left");
        let last = spool.last(&source).expect("the last position");
        let acked = spool.acked(&source).expect("the acknowledged position");
        (left, last.get(), acked.get())
    }

    fn listed(case: &Case) -> (Listed, Listed) {
        let data = data(case);
        (
            support::listing(&data),
            support::listing(&data.join("spool")),
        )
    }

    fn ahead(case: &Case) -> Reading {
        let positions = positions(&data(case).join("spool"));
        let status = word("status", &data(case), None);
        assert_eq!(status.status.code(), Some(0), "{status:?}");
        (listed(case), positions)
    }

    fn behind(case: &Case) -> Reading {
        let listed = listed(case);
        (listed, positions(&data(case).join("spool")))
    }

    fn said(root: &Path) -> Said {
        let ran = word("replace-spool", root, None);
        let out = String::from_utf8_lossy(&ran.stdout).into_owned();
        (ran.status.code(), out, stderr(&ran))
    }

    fn refusal(text: &str) -> Said {
        let line = format!("tod replace-spool: {text}\n");
        (Some(1), String::new(), line)
    }

    fn unread(count: u64, acked: u64, found: &str) -> Said {
        refusal(&format!(
            "{count} deliveries of the spool are not acknowledged (acknowledged={acked} last={}); start the \
             service, stop it once it has taken the spool in and tod status reads unread=0, and say the word \
             again found={found}",
            acked + count
        ))
    }

    fn retired_at(out: &str) -> u64 {
        let ms = out.split_once(" retired=spool-retired-");
        let ms = ms.and_then(|(_, rest)| rest.split(' ').next()?.parse().ok());
        ms.unwrap_or_else(|| panic!("a retired name: {out}"))
    }

    fn unexchanged(root: &Path, opened: tod::serve::setup::Opened) -> Result<String, String> {
        let now = Timestamp::from_millis(START + 2);
        replace(root, opened, now, |_, _| panic!("an exchange"))
    }

    fn replaced(case: &Case, ahead: (u64, &str, u64), found: &str) -> u64 {
        let (left, range, last) = ahead;

        let (status, out, err) = said(&data(case));
        assert_eq!((status, err.as_str()), (Some(0), ""), "{out}");
        let ms = retired_at(&out);
        let line = format!(
            "spool source=intake left_ahead={left} left_behind=1048576 range_ahead={range} range_behind=open \
             last_ahead={last} last_behind={} retired=spool-retired-{ms} found={found}\n",
            ms << 20
        );
        assert_eq!(out, line);
        ms
    }

    #[test]
    fn a_root_spelled_through_the_old_spool_finishes_the_retiring_rename() {
        let case = Case::new("replace-through-old-spool");
        drained(&case);
        let data = data(&case);
        let spool = data.join("spool");
        let old = support::inode(&spool);
        let extra = spool.join("extra");
        fs::create_dir(&extra).expect("a directory in the old spool");
        let (status, out, err) = said(&extra.join("../.."));
        assert_eq!(status, Some(0), "{err}");
        assert!(err.is_empty(), "{err}");
        let ms = retired_at(&out);
        let retired = data.join(format!("spool-retired-{ms}"));
        assert_eq!(support::inode(&retired), old);
        assert!(retired.join("extra").is_dir());
        assert_ne!(support::inode(&spool), old);
        assert!(!data.join(format!("spool-next-{ms}")).exists());
        case.finish();
    }

    #[test]
    fn a_drained_spool_is_replaced_and_kept_and_the_next_start_serves_the_new_one() {
        let case = Case::new("replace-drained");
        drained(&case);
        let (data, layout) = (data(&case), case.layout());
        let old = support::inode(&data.join("spool"));
        let mut moves = watch::Queue::new(vec![data.clone()], watch::MOVED_FROM | watch::MOVED_TO);
        let ms = replaced(&case, DRAINED, "-");
        let (next, retired) = (format!("spool-next-{ms}"), format!("spool-retired-{ms}"));
        let moved = [["spool", &next], [&next, "spool"], [&next, &retired]].map(|[from, to]| {
            let event = |mask, name: &str| (data.clone(), mask | watch::IS_DIR, name.to_owned());
            [event(watch::MOVED_FROM, from), event(watch::MOVED_TO, to)]
        });
        assert_eq!(moves.drain(), moved.concat(), "one exchange, one rename");
        let (root, spool) = listed(&case);
        let parts = ["blobs", "records", "sink.jsonl", "spool", &retired];
        assert_eq!(names(&root), parts);
        assert_eq!(names(&spool), [FILE_NAME, LOCK_FILE]);
        assert_eq!(support::inode(&data.join(&retired)), old);
        let kept = positions(&data.join(&retired));
        assert_eq!(kept, (1_048_573, BASE + 3, BASE + 3), "the retired spool");
        let status = word("status", &data, None);
        let out = String::from_utf8_lossy(&status.stdout);
        let lines: Vec<&str> = out
            .lines()
            .filter(|line| line.starts_with("spool "))
            .collect();
        let line = "spool source=intake layout=1 left=1048576 unread=0 range=open \
                    append_failure_kind=- append_failure_age_ms=-";
        assert_eq!((status.status.code(), lines), (Some(0), vec![line]));
        let before = ahead(&case);
        assert_eq!(said(&data), refusal(&format!("{WHOLE} found={retired}")));
        assert_eq!(behind(&case), before, "the root behind the second word");
        support::append(&layout, &["a", "d"]);
        let (clock, log) = (StoreClock::at(START), Log::default());
        let host = support::host(&clock, support::done_at_first_wait(), log.stops());
        assert_eq!(support::entry(support::line(), case.root(), host), 0);
        let runs = log.steps().iter().filter(|step| finished(step)).count();
        assert_eq!(runs, 1, "one finished run");
        support::delivered(&layout, &clock, &["a", "b", "c", "d"]);
        let end = (ms << 20) + 2;
        assert_eq!(positions(&data.join("spool")), (1_048_574, end, end));
        case.finish();
    }

    #[test]
    fn a_spool_with_unread_deliveries_is_refused_until_a_start_has_taken_them_in() {
        let case = Case::new("replace-unread");
        assert_eq!(start(&case), 0);
        support::append(&case.layout(), &["a", "b", "c"]);
        for name in ["spool-next-1", "spool-a b"] {
            fs::create_dir(data(&case).join(name)).expect("a left-over");
        }
        let before = ahead(&case);
        let found = r"spool-a\x20b,spool-next-1";
        assert_eq!(said(&data(&case)), unread(3, BASE, found));
        assert_eq!(behind(&case), before, "the root behind the refusal");
        assert_eq!(start(&case), 0);
        let ms = replaced(&case, DRAINED, found);
        let text = format!("{WHOLE} found={found},spool-retired-{ms}");
        assert_eq!(said(&data(&case)), refusal(&text), "the three names stand");
        case.finish();
    }

    #[test]
    fn a_spool_acknowledged_below_the_cursor_is_refused_where_the_status_reads_nothing_unread() {
        let case = Case::new("replace-behind-the-cursor");
        let keys = ["a", "b", "c"];
        admitted(&case, &StoreClock::at(START), &keys, &keys);
        let status = word("status", &data(&case), None);
        let out = String::from_utf8_lossy(&status.stdout);
        assert!(out.contains(" left=1048573 unread=0 range=open "), "{out}");
        assert_eq!(said(&data(&case)), unread(3, BASE, "-"));
        assert_eq!(start(&case), 0);
        replaced(&case, DRAINED, "-");
        case.finish();
    }

    #[test]
    fn one_delivery_behind_three_acknowledged_ones_is_refused_and_counted_alone() {
        let case = Case::new("replace-one-unread");
        drained(&case);
        support::append(&case.layout(), &["d"]);
        let before = ahead(&case);
        assert_eq!(said(&data(&case)), unread(1, BASE + 3, "-"));
        assert_eq!(behind(&case), before, "the root behind the refusal");
        case.finish();
    }

    #[test]
    fn a_spool_at_its_range_s_end_is_replaced_and_a_start_over_the_empty_new_one_is_healthy() {
        let case = Case::new("replace-ended");
        drained(&case);
        let ceiling = BASE + (1 << 20);
        at_the_ceiling(&case, i64::try_from(ceiling).expect("a position"));
        let ms = replaced(&case, (0, "ended", ceiling), "-");
        assert_eq!(start(&case), 0, "a start over the empty new spool");
        assert_eq!(support::status(&case.layout()), support::healthy());
        support::append(&case.layout(), &["a", "d"]);
        assert_eq!(start(&case), 0);
        support::delivered(
            &case.layout(),
            &StoreClock::at(START),
            &["a", "b", "c", "d"],
        );
        let end = (ms << 20) + 2;
        let spool = data(&case).join("spool");
        assert_eq!(positions(&spool), (1_048_574, end, end));
        case.finish();
    }

    #[test]
    fn a_success_line_that_does_not_go_out_ends_at_status_1_behind_the_replacement() {
        let case = Case::new("replace-unwritten");
        drained(&case);
        let full = fs::File::options().write(true).open("/dev/full");
        let ran = Command::new(env!("CARGO_BIN_EXE_tod"))
            .arg("replace-spool")
            .arg(data(&case))
            .stdin(Stdio::null())
            .stdout(full.expect("the full device"))
            .output()
            .expect("the word runs");
        let err = String::from_utf8_lossy(&ran.stderr);
        let line = "tod replace-spool: standard output failed\n";
        assert_eq!((ran.status.code(), &*err), (Some(1), line));
        let (root, spool) = listed(&case);
        let retired = names(&root)
            .into_iter()
            .filter(|name| name.starts_with("spool-retired-"));
        assert_eq!(retired.count(), 1, "{root:?}");
        assert_eq!(names(&spool), [FILE_NAME, LOCK_FILE], "the new spool");
        case.finish();
    }

    fn reran_alone(name: &str) -> bool {
        let (_, module) = module_path!().split_once("::").expect("the case's module");
        let name = format!("{module}::{name}");
        let thread = std::thread::current();
        let caller = thread.name().expect("the test case's name");
        let flags = ["--include-ignored", "--nocapture", "--test-threads=1"];
        let exact = ["--exact", caller].into_iter().chain(flags);
        if let Ok(parent) = std::env::var(ALONE)
            && std::env::args_os().skip(1).eq(exact)
        {
            assert_eq!(parent, caller, "the guard names its own case");
            assert_eq!(name, caller, "the guard names its own case");
            println!("\n{ENTERED}");
            return false;
        }
        let ran = Command::new(std::env::current_exe().expect("the test binary's path"))
            .args(["--exact", &name])
            .args(flags)
            .env(ALONE, caller)
            .output()
            .expect("the isolated case runs");
        let out = String::from_utf8_lossy(&ran.stdout);
        let err = String::from_utf8_lossy(&ran.stderr);
        let entered = out.lines().filter(|line| *line == ENTERED).count();
        assert_eq!(
            (ran.status.code(), entered),
            (Some(0), 1),
            "{name}: {}\n{out}\n{err}",
            ran.status
        );
        eprint!("{err}");
        true
    }

    #[test]
    fn the_word_beside_a_live_holder_ends_at_status_3_behind_the_lease_s_look_alone() {
        if reran_alone(
            "the_word_beside_a_live_holder_ends_at_status_3_behind_the_lease_s_look_alone",
        ) {
            return;
        }

        let case = Case::new("replace-held");
        let mut holder = holder(&case, "hold");
        holder.line(OUT, "@waiting");
        let mut queue = queue(&case, &[]);
        let said = said(&data(&case));
        let events = queue.drain();
        let text = "the root is not stopped: another process holds its lease";
        let line = format!("tod replace-spool: {text}\n");
        assert_eq!(said, (Some(3), String::new(), line));
        assert_eq!(events, watch::looked(&data(&case)));
        released(holder);
        case.finish();
    }

    #[test]
    fn a_root_that_the_status_does_not_open_or_that_holds_two_stores_alone_is_refused() {
        let case = Case::new("replace-refused");
        assert_eq!(start(&case), 0);
        let mark = case.layout().tod().join("restoring");
        fs::write(&mark, "").expect("the mark");
        assert_eq!(said(&data(&case)), refusal("the stores did not open"));
        fs::remove_file(&mark).expect("the mark is removed");
        let main = data(&case).join("spool").join(FILE_NAME);
        fs::set_permissions(&main, Permissions::from_mode(0o400)).expect("a mode");
        let status = stderr(&word("status", &data(&case), None));
        let text = status.strip_prefix("tod status: ");
        let text = text.and_then(|text| text.strip_suffix('\n'));
        let text = text.unwrap_or_else(|| panic!("the status's line: {status:?}"));
        let named = format!("the stores did not open: spool: {}: ", main.display());
        assert!(text.starts_with(&named), "{text}");
        assert_eq!(said(&data(&case)), refusal(text));
        let bare = case.root().join("ba\r\nre");
        drop(stores::create(&bare).expect("two stores alone"));
        let text = "the root is no data directory of a service";
        assert_eq!(said(&bare), refusal(text));
        let main = bare.join("records").join("store.db");
        let log = bare.join("records").join("store.db-wal");
        fs::write(log, "x").expect("a log that holds a byte");
        let reader = fs::File::open(&main).expect("another open of the store's file");
        let dir = case.root().display();
        let text = format!(
            r"the stores did not open: no sole lease stood on {dir}/ba\r\nre/records/store.db or its log"
        );
        assert_eq!(said(&bare), refusal(&text), "a path with a line end");
        drop(reader);
        let absent = said(&case.root().join("absent"));
        let text = "the stores did not open: the root: entity not found";
        assert_eq!(absent, refusal(text));
        case.finish();
    }

    #[test]
    fn a_refused_exchange_leaves_the_replacement_unused_and_the_spool_under_its_name() {
        let case = Case::new("replace-no-exchange");
        drained(&case);
        let data = data(&case);
        let next = "spool-next-1750000000002";
        let (spool, unused) = (data.join("spool"), data.join(next));
        let old = support::inode(&spool);
        let opened = support::service_root(&case, &StoreClock::at(START));
        let mut calls = Vec::new();
        let now = Timestamp::from_millis(START + 2);
        let answer = replace(&data, opened, now, |first, second| {
            let held = watch::descriptors_under(&data);
            calls.push((first.to_path_buf(), second.to_path_buf(), held));
            Err(std::io::Error::other("a planted refusal"))
        });
        let call = (spool.clone(), unused, vec![data.clone()]);
        assert_eq!(
            calls,
            [call],
            "one call, beside the lease's descriptor alone"
        );
        let text = "no exchange; the replacement stands unused at";
        let text = format!("{text} {next}: a planted refusal found=-");
        assert_eq!(answer, Err(text));
        assert_eq!(support::inode(&spool), old);
        let parts = ["blobs", "records", "sink.jsonl", "spool", next];
        assert_eq!(names(&listed(&case).0), parts);
        assert_eq!(start(&case), 0, "a start beside the unused replacement");
        assert_eq!(support::status(&case.layout()), support::healthy());
        replaced(&case, DRAINED, next);
        case.finish();
    }

    #[test]
    fn a_failed_retiring_leaves_the_new_spool_in_service_and_the_old_one_at_the_next_name() {
        let case = Case::new("replace-no-retiring");
        drained(&case);
        let data = data(&case);
        let (next, retired) = ("spool-next-1750000000002", "spool-retired-1750000000002");
        let old = support::inode(&data.join("spool"));
        let opened = support::service_root(&case, &StoreClock::at(START));
        let now = Timestamp::from_millis(START + 2);
        let answer = replace(&data, opened, now, |first, second| {
            tod_host_os::exchange::names(first, second)?;
            fs::create_dir_all(data.join(retired).join("held"))
        });
        let line = answer.expect_err("a rename onto a directory that holds an entry");
        let text = "the new spool stands under its name, and the old one's retiring to";
        let text = format!("{text} {retired} did not end: ");
        assert!(line.starts_with(&text), "{line}");
        assert!(line.ends_with(" found=-"), "{line}");
        assert_eq!(support::inode(&data.join(next)), old, "the old spool");
        assert_eq!(start(&case), 0, "a start over the new spool");
        assert_eq!(support::status(&case.layout()), support::healthy());
        let text = format!("{WHOLE} found={next},{retired}");
        assert_eq!(said(&data), refusal(&text));
        case.finish();
    }

    #[test]
    fn a_root_that_does_not_open_behind_the_retiring_is_named_and_a_start_serves_the_new_spool() {
        let case = Case::new("replace-no-sync");
        drained(&case);
        let data = data(&case);
        let retired = "spool-retired-1750000000002";
        let old = support::inode(&data.join("spool"));
        let opened = support::service_root(&case, &StoreClock::at(START));
        let now = Timestamp::from_millis(START + 2);
        let mode = fs::metadata(&data).expect("the root").permissions();
        let mut error = None;
        let answer = replace(&data, opened, now, |first, second| {
            tod_host_os::exchange::names(first, second)?;
            fs::set_permissions(&data, Permissions::from_mode(0o300))?;
            error = fs::File::open(&data).err();
            Ok(())
        });
        fs::set_permissions(&data, mode).expect("the root's mode again");
        let error = error.expect("a user that the mode binds");
        assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
        let text = "the new spool stands under its name, and the old one's retiring to";
        let text = format!("{text} {retired} did not end: {error} found=-");
        assert_eq!(answer, Err(text));
        assert_eq!(support::inode(&data.join(retired)), old, "the old spool");
        assert_eq!(start(&case), 0, "a start over the new spool");
        assert_eq!(said(&data), refusal(&format!("{WHOLE} found={retired}")));
        case.finish();
    }

    #[test]
    fn a_root_that_does_not_list_is_refused_with_no_list_and_nothing_is_made() {
        let case = Case::new("replace-unlisted");
        drained(&case);
        let data = data(&case);
        let before = support::listing(&data);
        let opened = support::service_root(&case, &StoreClock::at(START));
        let mode = fs::metadata(&data).expect("the root").permissions();
        fs::set_permissions(&data, Permissions::from_mode(0o300)).expect("a mode");
        let error = fs::read_dir(&data).err();
        let answer = error.is_some().then(|| unexchanged(&data, opened));
        fs::set_permissions(&data, mode).expect("the root's mode again");
        let error = error.expect("a user that the mode binds");
        assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
        let text = format!("the root did not list: {error}");
        assert_eq!(answer, Some(Err(text)));
        assert_eq!(support::listing(&data), before);
        case.finish();
    }

    #[test]
    fn positions_that_do_not_read_are_refused_and_nothing_is_made() {
        let case = Case::new("replace-unreadable");
        drained(&case);
        let data = data(&case);
        let before = support::listing(&data);
        let opened = support::service_root(&case, &StoreClock::at(START));
        let damage = support::orphan(&case.layout());
        let text = "the source's positions did not read found=-";
        assert_eq!(unexchanged(&data, opened), Err(text.to_owned()));
        assert_eq!(support::listing(&data), before);
        drop(damage);
        support::repaired(&case.layout());
        case.finish();
    }

    #[test]
    fn a_spool_handle_of_its_own_stops_the_exchange_and_its_delivery_is_served() {
        let case = Case::new("replace-second-handle");
        drained(&case);
        let data = data(&case);
        let (spool, next) = (data.join("spool"), "spool-next-1750000000002");
        let old = support::inode(&spool);
        let opened = support::service_root(&case, &StoreClock::at(START));
        let producer = IntakeSpool::open(&spool).expect("a second handle");
        let text = "no exchange; the replacement stands unused at";
        let text = format!("{text} {next}: another open handle holds the spool found=-");
        assert_eq!(unexchanged(&data, opened), Err(text));
        assert_eq!(support::inode(&spool), old);
        let parts = ["blobs", "records", "sink.jsonl", "spool", next];
        assert_eq!(names(&listed(&case).0), parts);
        let accepted = producer.append(&support::source(), &support::arrival("d"));
        accepted.expect("an append through the second handle");
        drop(producer);
        assert_eq!(start(&case), 0);
        support::delivered(
            &case.layout(),
            &StoreClock::at(START),
            &["a", "b", "c", "d"],
        );
        replaced(&case, (1_048_572, "open", BASE + 4), next);
        case.finish();
    }

    #[test]
    fn a_handle_that_another_owner_shares_is_refused_and_nothing_is_made() {
        let case = Case::new("replace-shared");
        drained(&case);
        let data = data(&case);
        let before = support::listing(&data);
        for at in 0..4 {
            let opened = support::service_root(&case, &StoreClock::at(START));
            let handles: [Arc<dyn Any>; 4] = [
                opened.records.clone(),
                opened.blobs.clone(),
                opened.spool.clone(),
                opened.sink.clone(),
            ];
            let shared = handles.into_iter().nth(at);
            let text = "another owner shares a handle of the root; nothing was made found=-";
            assert_eq!(unexchanged(&data, opened), Err(text.to_owned()), "{at}");
            assert_eq!(support::listing(&data), before, "{at}");
            let lease = stores::lock(&data);
            drop(lease.expect("the refusal ends the lease beside the shared handle"));
            drop(shared);
        }
        case.finish();
    }

    #[test]
    fn a_root_other_than_the_leased_directory_is_refused_and_keeps_its_spool() {
        let (case, other) = (Case::new("replace-leased"), Case::new("replace-other"));
        drained(&case);
        assert_eq!(start(&other), 0);
        support::append(&other.layout(), &["a", "b"]);
        let root = data(&case);
        let opened = support::service_root(&case, &StoreClock::at(START));
        fs::rename(&root, case.root().join("aside")).expect("the leased directory moves");
        fs::rename(data(&other), &root).expect("another directory takes its name");
        let before = listed(&case);
        let text = "the root does not read as the directory under the lease; nothing was made";
        assert_eq!(unexchanged(&root, opened), Err(text.to_owned()));
        let unread = (1_048_574, BASE + 2, BASE);
        assert_eq!(behind(&case), (before, unread), "the other root");
        other.finish();
        case.finish();
    }

    #[test]
    fn an_entry_at_the_retired_name_is_refused_and_stands() {
        type Act = fn(&Path) -> std::io::Result<()>;
        let case = Case::new("replace-taken");
        drained(&case);
        let data = data(&case);
        let name = "spool-retired-1750000000002";
        let rows: [(&str, Act, Act); 3] = [
            (
                "an empty directory",
                |at| fs::create_dir(at),
                |at| fs::remove_dir(at),
            ),
            (
                "a file",
                |at| fs::write(at, "kept"),
                |at| fs::remove_file(at),
            ),
            (
                "a link to nothing",
                |at| symlink("absent", at),
                |at| fs::remove_file(at),
            ),
        ];
        for (what, made, removed) in rows {
            made(&data.join(name)).expect(what);
            let before = support::listing(&data);
            let opened = support::service_root(&case, &StoreClock::at(START));
            let text = format!("an entry stands at {name}; nothing was made found={name}");
            assert_eq!(unexchanged(&data, opened), Err(text), "{what}");
            assert_eq!(support::listing(&data), before, "{what}");
            removed(&data.join(name)).expect(what);
        }
        case.finish();
    }

    #[test]
    fn a_time_that_the_library_refuses_makes_no_replacement() {
        let case = Case::new("replace-library");
        drained(&case);
        let data = data(&case);
        let opened = support::service_root(&case, &StoreClock::at(START));
        let before = support::listing(&data);
        let answer = replace(&data, opened, Timestamp::from_millis(START), |_, _| {
            panic!("an exchange behind the library's refusal")
        });
        let text = "the library made no replacement at spool-next-1750000000000: the creation time is less \
                    than 2 milliseconds after the earlier spool's creation time of 1750000000000 \
                    milliseconds found=-";
        assert_eq!(answer, Err(text.to_owned()));
        assert_eq!(support::listing(&data), before);
        case.finish();
    }

    #[test]
    fn a_spool_with_one_acknowledged_delivery_is_replaced() {
        let case = Case::new("replace-one-used");
        assert_eq!(start(&case), 0);
        support::append(&case.layout(), &["a"]);
        assert_eq!(start(&case), 0);
        replaced(&case, (1_048_575, "open", BASE + 1), "-");
        case.finish();
    }

    #[test]
    fn the_lease_is_locked_at_the_exchange_and_closes_behind_the_retiring_and_the_root_s_open() {
        let case = Case::new("replace-lease");
        drained(&case);
        let data = data(&case);
        let (next, retired) = ("spool-next-1750000000002", "spool-retired-1750000000002");
        let opened = support::service_root(&case, &StoreClock::at(START));
        let now = Timestamp::from_millis(START + 2);
        let mut seen = None;
        let answer = replace(&data, opened, now, |first, second| {
            tod_host_os::exchange::names(first, second)?;
            let lease = stores::lock(&data).map(drop);
            let mask = watch::MOVED_FROM | watch::MOVED_TO | watch::OPEN | watch::CLOSE_NOWRITE;
            seen = Some((lease, watch::Queue::new(vec![data.clone()], mask)));
            Ok(())
        });
        let (lease, mut queue) = seen.expect("one exchange");
        let events = queue.drain();
        let line = answer.expect("a replacement");
        let end = format!(" retired={retired} found=-");
        assert!(line.ends_with(&end), "{line}");
        let held = Err(stores::Unlocked::Held);
        assert_eq!(lease, held, "the lease at the exchange");
        let event = |mask, name: &str| (data.clone(), mask | watch::IS_DIR, name.to_owned());
        let ordered = [
            event(watch::MOVED_FROM, next),
            event(watch::MOVED_TO, retired),
            event(watch::OPEN, ""),
            event(watch::CLOSE_NOWRITE, ""),
        ];
        let what =
            "the retiring, the root's open, and its close with the lease's as one equal event";
        assert_eq!(events, ordered, "{what}");
        drop(stores::lock(&data).expect("the lease ended with the word"));
        case.finish();
    }
}
