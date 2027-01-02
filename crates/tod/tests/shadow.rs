#![cfg(target_os = "linux")]

#[path = "service/support.rs"]
mod support;

use std::collections::BTreeMap;
use std::fs;
use std::net::Ipv4Addr;
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use tod::serve::layout::Layout;
use tod::serve::run::Woke;
use tod::serve::setup::Opened;
use tod::serve::wire::{Fixed, Wired};
use tod_core::records::Timestamp;
use tod_intake_spool::IntakeSpool;

use support::{Case, START, StoreClock};

type Held = BTreeMap<i32, (PathBuf, bool)>;

fn descriptors() -> Held {
    let mut held = BTreeMap::new();
    for entry in fs::read_dir("/proc/self/fd").expect("the descriptor table") {
        let entry = entry.expect("an entry");
        let fd = entry
            .file_name()
            .to_string_lossy()
            .parse::<i32>()
            .expect("a descriptor number");
        let target =
            fs::read_link(entry.path()).unwrap_or_else(|e| panic!("read descriptor {fd}: {e}"));
        let info = fs::read_to_string(format!("/proc/self/fdinfo/{fd}"))
            .unwrap_or_else(|e| panic!("read descriptor {fd} flags: {e}"));
        let flags = info
            .lines()
            .find_map(|line| line.strip_prefix("flags:"))
            .and_then(|flags| u32::from_str_radix(flags.trim(), 8).ok())
            .expect("the descriptor's flags");
        held.insert(fd, (target, flags & 0o3 == 0));
    }
    // Dropping ReadDir closes its descriptor. Other live handles to the table remain observable.
    let table = PathBuf::from(format!("/proc/{}/fd", std::process::id()));
    let count = held.len();
    held.retain(|fd, (target, _)| {
        target != &table
            || !fs::symlink_metadata(table.join(fd.to_string()))
                .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
    });
    assert_eq!(
        count - held.len(),
        1,
        "only the enumeration descriptor closed"
    );
    held
}

fn outside(before: &Held, tod: &Path) -> Vec<(PathBuf, bool)> {
    let new = descriptors()
        .into_iter()
        .filter(|(fd, held)| before.get(fd) != Some(held));
    new.map(|(_, held)| held)
        .filter(|(target, _)| !target.starts_with(tod))
        .map(|(target, read_only)| match listening(&target) {
            Some(_) => (PathBuf::from(LISTENER), read_only),
            None => (target, read_only),
        })
        .collect()
}

/// `ports` returns the local port of each descriptor that `outside` names as a listener.
fn ports(before: &Held, tod: &Path) -> Vec<u16> {
    let new = descriptors()
        .into_iter()
        .filter(|(fd, held)| before.get(fd) != Some(held));
    new.map(|(_, (target, _))| target)
        .filter(|target| !target.starts_with(tod))
        .filter_map(|target| listening(&target))
        .collect()
}

fn listing(root: &Path, tod: &Path, found: &mut Vec<(PathBuf, u64, u64, i64, i64)>) {
    for entry in fs::read_dir(root).expect("a listing") {
        let path = entry.expect("an entry").path();
        if path == tod {
            continue;
        }
        let meta = fs::symlink_metadata(&path).expect("the name reads");
        if meta.is_dir() {
            found.push((path.clone(), meta.ino(), 0, 0, 0));
            listing(&path, tod, found);
        } else {
            found.push((
                path.clone(),
                meta.ino(),
                meta.size(),
                meta.mtime(),
                meta.mtime_nsec(),
            ));
        }
    }
}

fn observed(root: &Path, tod: &Path) -> Vec<(PathBuf, u64, u64, i64, i64)> {
    let mut found = Vec::new();
    listing(root, tod, &mut found);
    found.sort();
    found
}

/// `listening` returns the local port when `/proc/self/net/tcp` lists `target`'s socket inode in the state
/// LISTEN on 127.0.0.1.
fn listening(target: &Path) -> Option<u16> {
    let at = support::listening(target)?;
    (*at.ip() == Ipv4Addr::LOCALHOST).then_some(at.port())
}

const LISTENER: &str = "a socket that listens on 127.0.0.1";

fn admitted(outside: &[(PathBuf, bool)]) -> bool {
    let device = (PathBuf::from("/dev/urandom"), true);
    let devices = outside.iter().filter(|held| **held == device).count();
    let listener = (PathBuf::from(LISTENER), false);
    let sockets = outside.iter().filter(|held| **held == listener).count();
    devices <= 1 && sockets <= 1 && devices + sockets == outside.len()
}

#[test]
fn under_shadow_the_wiring_writes_and_opens_under_var_tod_alone() {
    let case = Case::new("shadow");
    let root = case.root().join("service");
    fs::create_dir(&root).expect("the service root");
    let name = stringify!(shadow_child);
    let mut command = support::rerun(name, name, case.root(), &[]);
    command
        .arg("--ignored")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let run = support::Child::grouped(command, name).ended();
    assert!(run.status.success(), "{run:?}");
    assert!(String::from_utf8_lossy(&run.stdout).contains("test result: ok. 1 passed;"));
    case.finish();
}

/// In the role `WRITERS` the child starts a stand-in whose three writers wait to open their pipes, prints the
/// writers' process ids and the stand-in's directory on one line, and parks.
const WRITERS: &str = "writers";

const ESRCH: i32 = 3;

/// A process that has ended holds the state `Z` in `/proc/<pid>/stat` until its parent reaps it. The state
/// follows the command name, which stands in parentheses.
fn ended(pid: u32) -> bool {
    match fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => stat
            .rsplit_once(") ")
            .is_some_and(|(_, state)| state.starts_with('Z')),
        Err(error) => {
            error.kind() == std::io::ErrorKind::NotFound || error.raw_os_error() == Some(ESRCH)
        }
    }
}

#[test]
fn a_stop_by_the_guard_ends_the_writers_of_the_childs_stand_in() {
    use std::os::unix::process::ExitStatusExt;
    let case = Case::new("shadow-stop");
    let mut command = support::rerun(stringify!(shadow_child), WRITERS, case.root(), &[]);
    command
        .arg("--ignored")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = support::Child::grouped(command, WRITERS);
    let leader = child.id().to_string();
    let line = child.line(support::ERR, "@writers ");
    let mut fields = line["@writers ".len()..].splitn(4, ' ');
    let pids = fields.by_ref().take(3);
    let pids: Vec<u32> = pids.map(|pid| pid.parse().expect("a process id")).collect();
    let root = PathBuf::from(fields.next().expect("the stand-in's directory"));
    assert_eq!(pids.len(), 3, "{line}");
    assert!(
        !pids.iter().any(|pid| ended(*pid)),
        "each writer of {pids:?} waits to open its pipe"
    );
    child.expire_in(Duration::ZERO);
    let stopped = child.read_line(support::ERR, "@");
    let stopped = stopped.expect_err("the guard stops the child at its deadline");
    assert_eq!(stopped.status.signal(), Some(9), "{}", stopped.why);
    let deadline = Instant::now() + support::DEADLINE;
    while !pids.iter().all(|pid| ended(*pid)) {
        assert!(
            Instant::now() < deadline,
            "a writer of {pids:?} outlives the guard's stop"
        );
        std::thread::yield_now();
    }
    let name = root.file_name().and_then(|name| name.to_str());
    assert!(
        root.parent() == case.root().parent()
            && name.is_some_and(|name| support::case_name(name, &leader)),
        "{} is a case directory of the stopped child",
        root.display()
    );
    fs::remove_dir_all(&root).expect("the stopped child's stand-in directory is removed");
    case.finish();
}

#[test]
#[ignore = "the parent starts this child in its case directory"]
fn shadow_child() {
    let (role, _) = support::role().expect("the parent names the child's role");
    if role == WRITERS {
        let mut stand_in = support::StandIn::new();
        stand_in.serve(&support::keys());
        let pids: Vec<String> = stand_in.writers().iter().map(u32::to_string).collect();
        eprintln!("@writers {} {}", pids.join(" "), stand_in.root().display());
        loop {
            std::thread::park();
        }
    }
    assert_eq!(role, stringify!(shadow_child));
    let case = std::env::current_dir().expect("the case directory");
    let root = case.join("service");
    std::env::set_current_dir(&root).expect("the child enters the service root");
    let clock = StoreClock::at(START);
    let beside = case.join("spool-beside");
    assert_eq!(
        beside.parent(),
        root.parent(),
        "the control is a sibling of the service root"
    );
    support::private_dirs(&root.join("var"));
    assert_eq!(std::env::current_dir().expect("the fixture cwd"), root);
    let planted = [root.join("planted"), root.join("var").join("planted")];
    for path in &planted {
        fs::write(path, "a planted file").expect("a planted file");
    }
    let service = Layout::new(&root).expect("the case root resolves");
    let tod = service.tod().to_path_buf();
    let (before, listed) = (descriptors(), observed(&case, &tod));
    let relative = Path::new("relative-write-control");
    fs::write(relative, "control").expect("a write relative to the working directory");
    assert!(
        observed(&case, &tod)
            .iter()
            .any(|(path, ..)| path == &root.join(relative)),
        "the case listing sees the relative write in the service root"
    );
    fs::remove_file(relative).expect("remove the relative-write control");
    assert_eq!(observed(&case, &tod), listed);

    let table = fs::File::open("/proc/self/fd").expect("a second descriptor for the table");
    assert!(descriptors().contains_key(&table.as_raw_fd()));
    drop(table);

    let args = tod::serve::args::parse(support::line()).expect("the deployment's line");
    let keys = support::keys();
    let mut stand_in = support::StandIn::new();
    let order = [support::KEY, support::CHAIN, support::ANCHOR];
    let mut wired = |start| {
        stand_in.serve(&keys);
        let reads = support::reads(&stand_in);
        let wiring = tod::serve::wire::wire(
            &args,
            &root,
            &clock.host(),
            &support::no_stops(),
            reads,
            support::fns(),
        )
        .expect("the service root wires");
        assert_eq!(stand_in.order(), order.repeat(start), "wire start {start}");
        wiring
    };
    let fresh = wired(1);
    let live = vec![(outside(&before, &tod), observed(&case, &tod))];
    assert_eq!(
        ports(&before, &tod),
        [fresh.listener.address().port()],
        "the first wiring's one new listening socket holds the port of the listener's address"
    );
    drop(fresh);
    let Wired {
        layout,
        health,
        producer,
        opened:
            Opened {
                records,
                blobs,
                spool,
                sink,
                sink_identity: _,
                lease,
            },
        fixed:
            Fixed {
                runner,
                model_access,
                sandbox,
                compute,
            },
        agent,
        clock: host_clock,
        entropy,
        reader,
        listener,
        projects: _,
        lock,
    } = wired(2);
    let mut live = live;
    live.push((outside(&before, &tod), observed(&case, &tod)));
    for (held, listing) in &live {
        assert!(admitted(held), "a live wiring: {held:?}");
        assert_eq!(
            held.len(),
            2,
            "the random device's and the listener's: {held:?}"
        );
        assert_eq!(
            *listing, listed,
            "the root outside var/tod beside a live wiring"
        );
    }
    assert_eq!(layout.tod(), tod);
    assert_eq!(listener.address().ip(), std::net::Ipv4Addr::LOCALHOST);
    assert_eq!(
        ports(&before, &tod),
        [listener.address().port()],
        "the one new listening socket holds the port of the listener's address"
    );
    assert!(
        listener.wired(),
        "the gate holds the trust anchor that the reader read"
    );
    let mut names: Vec<_> = fs::read_dir(&tod)
        .expect("var/tod lists")
        .map(|entry| entry.expect("an entry").file_name())
        .collect();
    names.sort();
    assert_eq!(
        names,
        ["client", "data", "health.json"],
        "var/tod after a start"
    );
    drop((health, records, blobs, spool, sink, producer, lease));
    drop((
        runner,
        model_access,
        sandbox,
        compute,
        agent,
        host_clock,
        entropy,
        reader,
    ));
    drop((listener, lock));
    assert_eq!(
        outside(&before, &tod),
        Vec::new(),
        "the wirings closed what they opened"
    );

    let seen = Arc::new(Mutex::new(Vec::new()));
    let returned = before.clone();
    let (log, scope, kept) = (Arc::clone(&seen), case.clone(), tod.clone());
    let (appended, at, control_path) = (service.clone(), clock.clone(), beside.clone());
    let wait = Box::new(move |_| {
        let mut log = log.lock().unwrap_or_else(PoisonError::into_inner);
        log.push((outside(&before, &kept), observed(&scope, &kept)));
        if log.len() == 1 {
            support::append(&appended, &["a"]);
            return Woke::Again;
        }
        let control = IntakeSpool::create(&control_path, Timestamp::from_millis(at.now()));
        let control = control.expect("the control's spool");
        log.push((outside(&before, &kept), observed(&scope, &kept)));
        drop(control);
        Woke::Done
    });
    let host = support::host(&clock, wait, support::no_stops());
    stand_in.serve(&keys);
    let (references, program) = (support::references(), stand_in.program());
    assert_eq!(
        tod::serve::entry(
            support::line(),
            &root,
            host,
            references,
            program,
            Default::default()
        ),
        0
    );
    assert_eq!(stand_in.order(), order.repeat(3), "entry start");
    assert_eq!(
        outside(&returned, &tod),
        Vec::new(),
        "the entry closed its listener and its random device when it returned"
    );
    support::delivered(&service, &clock, &["a"]);

    let seen = seen.lock().unwrap_or_else(PoisonError::into_inner).clone();
    let [clean @ .., (control_held, control_listing)] = &seen[..] else {
        panic!("the observations: {seen:?}");
    };
    assert_eq!(
        clean.len(),
        2,
        "before and after the arrival's run: {seen:?}"
    );
    for (held, listing) in clean {
        assert!(admitted(held), "{held:?}");
        assert_eq!(
            held.len(),
            2,
            "the random device's and the listener's: {held:?}"
        );
        assert_eq!(*listing, listed, "the root outside var/tod");
    }
    let mut files = Vec::new();
    support::files_under(&case, &mut files);
    let stray: Vec<_> = files
        .iter()
        .filter(|file| {
            !file.starts_with(&tod) && !planted.contains(file) && !file.starts_with(&beside)
        })
        .collect();
    assert!(stray.is_empty(), "{stray:?}");
    assert!(
        !admitted(control_held)
            && control_held
                .iter()
                .any(|(target, _)| target.starts_with(&beside)),
        "the descriptor observer fails the control"
    );
    assert_ne!(
        *control_listing, listed,
        "the listing observer fails the control"
    );
    assert!(control_listing.iter().any(|(path, ..)| path == &beside));
}
