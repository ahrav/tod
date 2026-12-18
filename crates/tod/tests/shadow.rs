#![cfg(target_os = "linux")]

#[path = "service/support.rs"]
mod support;

use std::collections::BTreeMap;
use std::fs;
use std::net::Ipv4Addr;
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use std::sync::{Arc, Mutex, PoisonError};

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
            true => (PathBuf::from(LISTENER), read_only),
            false => (target, read_only),
        })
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

fn listening(target: &Path) -> bool {
    let inode = target
        .to_str()
        .and_then(|target| target.strip_prefix("socket:["));
    let Some(inode) = inode.and_then(|inode| inode.strip_suffix(']')) else {
        return false;
    };
    let table = fs::read_to_string("/proc/self/net/tcp").expect("the TCP table");
    let local = format!("{:08X}:", u32::from_ne_bytes(Ipv4Addr::LOCALHOST.octets()));
    table.lines().skip(1).any(|line| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let loopback = fields
            .get(1)
            .is_some_and(|address| address.starts_with(&local));
        loopback && fields.get(3) == Some(&"0A") && fields.get(9) == Some(&inode)
    })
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
    let clock = StoreClock::at(START);
    let root = case.root().join("service");
    let beside = case.root().join("spool-beside");
    assert_eq!(
        beside.parent(),
        root.parent(),
        "the control is a sibling of the service root"
    );
    fs::create_dir_all(root.join("var")).expect("var");
    let planted = [root.join("planted"), root.join("var").join("planted")];
    for path in &planted {
        fs::write(path, "a planted file").expect("a planted file");
    }
    let service = Layout::new(&root).expect("the case root resolves");
    let tod = service.tod().to_path_buf();
    let (before, listed) = (descriptors(), observed(case.root(), &tod));

    let table = fs::File::open("/proc/self/fd").expect("a second descriptor for the table");
    assert!(descriptors().contains_key(&table.as_raw_fd()));
    drop(table);

    let args = tod::serve::args::parse(support::line()).expect("the deployment's line");
    let keys = support::keys();
    let mut stand_in = support::StandIn::new();
    let mut wired = || {
        stand_in.serve(&keys);
        let reads = support::reads(&stand_in);
        tod::serve::wire::wire(&args, &root, &clock.host(), &support::no_stops(), reads)
            .expect("the service root wires")
    };
    let fresh = wired();
    let live = vec![(outside(&before, &tod), observed(case.root(), &tod))];
    drop(fresh);
    let Wired {
        layout,
        health,
        opened:
            Opened {
                records,
                blobs,
                spool,
                sink,
            },
        fixed:
            Fixed {
                runner,
                model_access,
                sandbox,
                compute,
            },
        clock: host_clock,
        entropy,
        reader,
        listener,
        producer,
    } = wired();
    let mut live = live;
    live.push((outside(&before, &tod), observed(case.root(), &tod)));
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
    drop((health, records, blobs, spool, sink, producer));
    drop((
        runner,
        model_access,
        sandbox,
        compute,
        host_clock,
        entropy,
        reader,
    ));
    drop(listener);
    assert_eq!(
        outside(&before, &tod),
        Vec::new(),
        "the wirings closed what they opened"
    );

    let seen = Arc::new(Mutex::new(Vec::new()));
    let returned = before.clone();
    let (log, scope, kept) = (Arc::clone(&seen), case.root().to_path_buf(), tod.clone());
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
        tod::serve::entry(support::line(), &root, host, references, program),
        0
    );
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
    support::files_under(case.root(), &mut files);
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
    case.finish();
}
