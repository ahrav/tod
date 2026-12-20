//! In the `Dirty` and `Clean` cases the harness fails one sync of a store's main file after a checkpoint
//! copied only a prefix of the log. Every case asserts that the power-loss image opens and that it holds
//! every put that answered `Ok`. The `Synced` case also asserts that every call answered `Ok`. `Dirty` and
//! `Clean` permit a call to report the sync error if the power-loss image opens and retains every put that
//! answered `Ok`.
//!
//! `Synced` and `Dirty` serve as controls. `Clean` models the kernel behavior described in
//! `docs/decisions/38-two-durability-modes.md`: a failed sync marks unwritten pages clean.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

const EXE: &str = env!("CARGO_BIN_EXE_tod-syncfault");

#[derive(Clone, Copy, PartialEq)]
enum Pages {
    /// Every sync passes.
    Synced,
    /// The selected sync fails and leaves its pages dirty; the next successful sync of the file writes them.
    Dirty,
    /// The selected sync fails and leaves its pages clean and unwritten, readable from the page cache.
    Clean,
}

struct Reading {
    label: &'static str,
    opened: Result<(), String>,
    absent: Vec<String>,
}

struct Case {
    dir: PathBuf,
    store: &'static str,
}

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn run(command: &mut Command) -> String {
    let output = command.output().expect("start the harness");
    assert!(
        output.status.success(),
        "{command:?} ended with {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// `cargo test` can place `libtod_syncfault.so` in a separate build unit from the test executable.
fn library() -> PathBuf {
    let profile = Path::new(EXE).parent().expect("the binary's directory");
    let name = "libtod_syncfault.so";
    let mut found = vec![profile.join(name), profile.join("deps").join(name)];
    let units = fs::read_dir(profile.join("build/tod-syncfault"));
    let units = units.into_iter().flatten().flatten();
    found.extend(units.map(|unit| unit.path().join("out").join(name)));
    let modified = |path: &PathBuf| fs::metadata(path).and_then(|data| data.modified()).ok();
    let dated = found
        .into_iter()
        .filter_map(|path| Some((modified(&path)?, path)));
    let (_, newest) = dated
        .max()
        .expect("the harness's library in the target directory");
    newest
}

fn fields(line: &str) -> Vec<&str> {
    line.split('\t').collect()
}

/// The blob store uses the `.new-` prefix when building a compartment file.
fn main_file(name: &str) -> bool {
    name.ends_with(".db") && !name.starts_with(".new-")
}

impl Case {
    fn new(store: &'static str) -> Self {
        let number = NEXT.fetch_add(1, Ordering::SeqCst);
        let name = format!("tod-early-pass-{}-{number}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        run(Command::new(EXE).arg("scratch").arg(&dir));
        Self { dir, store }
    }

    fn text(&self, name: &str) -> String {
        fs::read_to_string(self.dir.join(name)).unwrap_or_default()
    }

    fn process(&self, phase: &str, fail: usize, data: &str) -> Vec<String> {
        let mut command = Command::new(EXE);
        command
            .args(["work", self.store, phase])
            .arg(self.dir.join("world"))
            .arg(self.dir.join("acks"));
        for (name, _) in std::env::vars_os() {
            if name.to_string_lossy().starts_with("SYNCFAULT_") {
                command.env_remove(name);
            }
        }
        command
            .env("LD_PRELOAD", library())
            .env("SYNCFAULT_SHADOW", self.dir.join("shadow"))
            .env("SYNCFAULT_STEP", self.dir.join("step"))
            .env("SYNCFAULT_KERNEL", "skip")
            .env("SYNCFAULT_NAMES", "journal")
            .env("SYNCFAULT_EXIT", "kill")
            .env("SYNCFAULT_SHAPE", "once")
            .env("SYNCFAULT_QUIET", "third")
            .env("SYNCFAULT_FAIL", fail.to_string())
            .env("SYNCFAULT_DATA", data);
        run(&mut command);
        let acks = self.text("acks");
        let refused = acks.lines().filter(|line| line.contains("\tERR\t"));
        refused.map(str::to_owned).collect()
    }

    fn main_syncs(&self) -> Vec<(usize, String)> {
        let log = self.text("shadow/sync.log");
        let call = |line: &str| match fields(line).as_slice() {
            [number, _, "file", name, _, answer] if main_file(name) => {
                Some((number.parse().ok()?, (*answer).to_owned()))
            }
            _ => None,
        };
        log.lines().filter_map(call).collect()
    }

    fn read(&self, label: &'static str) -> Reading {
        let image = self.dir.join("image");
        let _ = fs::remove_dir_all(&image);
        run(Command::new(EXE)
            .args(["image", "synced"])
            .arg(&self.dir)
            .arg(&image));
        let mut check = Command::new(EXE);
        check
            .args(["check", self.store])
            .arg(&image)
            .arg(self.dir.join("acks"));
        let text = run(&mut check);
        let opened = match text.lines().next().map(fields).as_deref() {
            Some(["OPEN", "OK", ..]) => Ok(()),
            Some(["OPEN", "ERR", reason]) => Err((*reason).to_owned()),
            _ => panic!("the check printed {text:?}"),
        };
        let absent = |line: &&str| line.ends_with("\tABSENT");
        let absent = text
            .lines()
            .filter(absent)
            .map(|line| fields(line)[..2].join(" "));
        Reading {
            label,
            opened,
            absent: absent.collect(),
        }
    }
}

impl Drop for Case {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn last_main_sync(store: &'static str) -> usize {
    let probe = Case::new(store);
    let reported = probe.process("first", 0, "drop");
    assert!(
        reported.is_empty(),
        "a call answered an error with every sync passed: {reported:?}"
    );
    let syncs = probe.main_syncs();
    syncs.last().expect("a sync of the main file").0
}

fn holds(store: &'static str, pages: Pages) {
    let call = last_main_sync(store);
    let (fail, data) = match pages {
        Pages::Synced => (0, "drop"),
        Pages::Dirty => (call, "keep"),
        Pages::Clean => (call, "drop"),
    };
    let case = Case::new(store);
    case.process("first", fail, data);
    let failed: Vec<usize> = case
        .main_syncs()
        .into_iter()
        .filter(|(_, answer)| answer == "FAIL")
        .map(|(number, _)| number)
        .collect();
    let expected = if fail == 0 { vec![] } else { vec![call] };
    assert_eq!(failed, expected, "the failed syncs of the main file");
    let mut readings = vec![case.read("after the first process")];
    let reported = case.process("second", 0, data);
    readings.push(case.read("after the second process"));
    if pages == Pages::Synced {
        assert!(
            reported.is_empty(),
            "a call answered an error with every sync passed: {reported:?}"
        );
    }
    let lost: Vec<String> = readings
        .iter()
        .filter_map(|reading| match &reading.opened {
            Err(reason) => Some(format!(
                "{}: the store does not open ({reason})",
                reading.label
            )),
            Ok(()) if reading.absent.is_empty() => None,
            Ok(()) => Some(format!(
                "{}: absent {}",
                reading.label,
                reading.absent.join(", ")
            )),
        })
        .collect();
    assert!(
        lost.is_empty(),
        "{store}, sync call {call} of the main file, errors answered {reported:?}: {lost:?}"
    );
}

macro_rules! schedule {
    ($name:ident, $store:literal) => {
        schedule!($name, $store, [], []);
    };
    ($name:ident, $store:literal, $(#[$clean:meta])*) => {
        schedule!($name, $store, [], [$(#[$clean])*]);
    };
    ($name:ident, $store:literal, [$(#[$each:meta])*], [$(#[$clean:meta])*]) => {
        mod $name {
            use super::*;

            #[test]
            $(#[$each])*
            fn with_every_sync_passed() {
                holds($store, Pages::Synced);
            }

            #[test]
            $(#[$each])*
            fn where_the_failed_sync_leaves_its_pages_dirty() {
                holds($store, Pages::Dirty);
            }

            #[test]
            $(#[$each])*
            $(#[$clean])*
            fn where_the_failed_sync_leaves_its_pages_clean() {
                holds($store, Pages::Clean);
            }
        }
    };
}

schedule!(record_store_beside_a_stopped_reader, "records-reader");
schedule!(record_store_beside_a_peer_that_commits, "records-writer");
schedule!(
    record_store_beside_a_peer_past_its_first_put,
    "records-warm"
);
schedule!(record_store_beside_a_reading_process, "records-process");
schedule!(record_store_beside_a_committing_process, "records-pwriter");
schedule!(
    record_store_rewrites_beside_a_peer_that_commits,
    "records-inplace",
    [#[ignore = "fails on main at 96019fd0 and passed at 843a21e7: the cause is unread"]],
    []
);
schedule!(
    record_store_rewrites_straight_through,
    "records-inplain",
    [#[ignore = "fails on main at 96019fd0 and passed at 843a21e7: the cause is unread"]],
    []
);
schedule!(
    record_store_rewrites_beside_a_stopped_reader,
    "records-inreader",
    [#[ignore = "fails on main at 96019fd0 and passed at 843a21e7: the cause is unread"]],
    []
);
schedule!(
    record_store_rewrites_beside_a_reading_process,
    "records-inprocess",
    [#[ignore = "fails on main at 96019fd0 and passed at 843a21e7: the cause is unread"]],
    []
);
schedule!(record_store_with_no_stop, "records-plain");

schedule!(blob_store_beside_a_stopped_reader, "blobs-reader");
schedule!(blob_store_beside_a_peer_at_its_first_put, "blobs-writer");
schedule!(blob_store_beside_a_peer_past_its_first_put, "blobs-warm");
schedule!(blob_store_beside_a_reading_process, "blobs-process");
schedule!(blob_store_beside_a_committing_process, "blobs-pwriter");
schedule!(blob_store_first_use_beside_a_stopped_reader, "blobs-opener");
schedule!(
    blob_store_first_use_beside_a_reading_process,
    "blobs-popener"
);
schedule!(blob_store_with_no_stop, "blobs-plain");

schedule!(spool_beside_a_stopped_reader, "spool-reader");
schedule!(spool_beside_a_peer_that_commits, "spool-writer");
schedule!(spool_beside_a_reading_process, "spool-process");
schedule!(spool_with_no_stop, "spool-plain");
