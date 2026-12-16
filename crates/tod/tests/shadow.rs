#![cfg(target_os = "linux")]

#[path = "service/support.rs"]
mod support;

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use std::sync::{Arc, Mutex, PoisonError};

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
        let Ok(fd) = entry.file_name().to_string_lossy().parse::<i32>() else {
            continue;
        };
        let Ok(target) = fs::read_link(entry.path()) else {
            continue;
        };
        if target
            == Path::new("/proc")
                .join(std::process::id().to_string())
                .join("fd")
        {
            continue;
        }
        let Ok(info) = fs::read_to_string(format!("/proc/self/fdinfo/{fd}")) else {
            continue;
        };
        let flags = info
            .lines()
            .find_map(|line| line.strip_prefix("flags:"))
            .and_then(|flags| u32::from_str_radix(flags.trim(), 8).ok())
            .expect("the descriptor's flags");
        held.insert(fd, (target, flags & 0o3 == 0));
    }
    held
}

fn outside(before: &Held, tod: &Path) -> Vec<(PathBuf, bool)> {
    let new = descriptors()
        .into_iter()
        .filter(|(fd, held)| before.get(fd) != Some(held));
    new.map(|(_, held)| held)
        .filter(|(target, _)| !target.starts_with(tod))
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

fn admitted(outside: &[(PathBuf, bool)]) -> bool {
    let device = (PathBuf::from(tod_host_os::RANDOM_DEVICE), true);
    outside.len() <= 1 && outside.iter().all(|held| *held == device)
}

#[test]
fn under_shadow_the_wiring_writes_and_opens_under_var_tod_alone() {
    let case = Case::new("shadow");
    let clock = StoreClock::at(START);
    fs::create_dir(case.root().join("var")).expect("var");
    fs::write(case.root().join("planted"), "a file of the root").expect("a planted file");
    fs::write(case.root().join("var").join("planted"), "a file of var").expect("a planted file");
    let tod = case.layout().tod().to_path_buf();
    let (before, listed) = (descriptors(), observed(case.root(), &tod));

    let fresh = support::wired(&case, &clock);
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
    } = support::wired(&case, &clock);
    let mut live = live;
    live.push((outside(&before, &tod), observed(case.root(), &tod)));
    for (held, listing) in &live {
        assert!(admitted(held), "a live wiring: {held:?}");
        assert_eq!(held.len(), 1, "the random device's descriptor: {held:?}");
        assert_eq!(
            *listing, listed,
            "the root outside var/tod beside a live wiring"
        );
    }
    assert_eq!(layout.tod(), tod);
    drop((health, records, blobs, spool, sink));
    drop((runner, model_access, sandbox, compute, host_clock, entropy));
    assert_eq!(
        outside(&before, &tod),
        Vec::new(),
        "the wirings closed what they opened"
    );

    let seen = Arc::new(Mutex::new(Vec::new()));
    let (log, root, kept) = (Arc::clone(&seen), case.root().to_path_buf(), tod.clone());
    let (appended, at) = (case.layout(), clock.clone());
    let wait = Box::new(move |_| {
        let mut log = log.lock().unwrap_or_else(PoisonError::into_inner);
        log.push((outside(&before, &kept), observed(&root, &kept)));
        if log.len() == 1 {
            support::append(&appended, &["a"]);
            return Woke::Again;
        }
        let beside = root.join("spool-beside");
        let control = IntakeSpool::create(&beside, Timestamp::from_millis(at.now()));
        let control = control.expect("the control's spool");
        log.push((outside(&before, &kept), observed(&root, &kept)));
        drop(control);
        Woke::Done
    });
    let host = support::host(&clock, wait, support::no_stops());
    assert_eq!(tod::serve::entry(support::line(), case.root(), host), 0);
    support::delivered(&case.layout(), &clock, &["a"]);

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
        assert_eq!(held.len(), 1, "the random device's descriptor: {held:?}");
        assert_eq!(*listing, listed, "the root outside var/tod");
    }
    let mut files = Vec::new();
    support::files_under(case.root(), &mut files);
    let planted = [
        case.root().join("planted"),
        case.root().join("var").join("planted"),
    ];
    let beside = case.root().join("spool-beside");
    let stray: Vec<_> = files
        .iter()
        .filter(|file| {
            !file.starts_with(&tod) && !planted.contains(file) && !file.starts_with(&beside)
        })
        .collect();
    assert!(stray.is_empty(), "{stray:?}");
    assert!(
        !admitted(control_held),
        "the descriptor observer fails the control"
    );
    assert_ne!(
        *control_listing, listed,
        "the listing observer fails the control"
    );
    case.finish();
}
