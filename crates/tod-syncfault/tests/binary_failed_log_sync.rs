//! The cases check how the binary `tod` ends behind a failed sync of a store's log, and what the next
//! `tod status` then prints and keeps.
//!
//! A case makes a root through the wiring's `create` and runs the operator's commands as processes under
//! the sync-fault library. One command meets a failed sync of a log: of the record store's log or of a
//! blob compartment's log. The fault lasts for that one call, or from that call to the process's end. The
//! binary returns from `main` either way, which drops both handles. The case then runs the next command
//! on the root, builds the image a power loss leaves, and runs `tod status` on the image and on the root.
//!
//! Each case asserts the binary's promise behind a status of 0. The next command runs. On the image,
//! `tod status` runs, the stores open, the engine's integrity check of each store file answers ok, and the
//! record store's index of a task's open waits agrees with a scan of the waits. And
//! the image holds what the root holds once every command has ended: `tod status` prints the same state,
//! and every record stands at the same version. An image of a power loss inside the next command is held
//! to the first three alone, since that command had not ended.
//!
//! A scenario has three cases, one for each rule of the kernel in [`Pages`], and each case fails every log
//! sync of the command in turn. `Synced` and `Dirty` are the controls. `Clean` models the rule that
//! `docs/decisions/38-two-durability-modes.md` names: the kernel marks the failed sync's pages clean, and a
//! new sync covers nothing.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

const HARNESS: &str = env!("CARGO_BIN_EXE_tod-syncfault");
/// The binary crate's `main.rs`, built as a target of this package.
const TOD: &str = env!("CARGO_BIN_EXE_tod-under-syncfault");

/// `Pages` selects the sync behavior the harness models for the faulted command's log.
#[derive(Clone, Copy, PartialEq)]
enum Pages {
    /// Every sync passes.
    Synced,
    /// The selected sync fails and leaves its pages dirty; the next successful sync of the file writes them.
    Dirty,
    /// The selected sync fails and leaves its pages clean and unwritten, readable from the page cache.
    Clean,
}

/// `Span` selects how long the device fails: for one sync call, or from that call to the command's end.
#[derive(Clone, Copy, PartialEq)]
enum Span {
    Call,
    Rest,
}

/// `Image` selects the instant of the power loss: behind the next command, or inside it, ahead of a write
/// to a store's main file.
#[derive(Clone, Copy, PartialEq)]
enum Image {
    Behind,
    Inside,
}

/// `ahead` runs with every sync passed before the faulted command `word`, and `next` behind it. A `cancel`
/// names the task of the root's fixture. `closing` names a command that runs between `ahead` and `word`
/// with the device failed from the last sync of the record store's log, a sync of its close, to that
/// command's end: the command answers 0 and leaves its log, whose frames the device holds.
#[derive(Clone, Copy)]
struct Scenario {
    ahead: &'static [&'static str],
    closing: Option<&'static str>,
    word: &'static str,
    next: &'static str,
    span: Span,
    image: Image,
}

struct Ran {
    code: i32,
    out: String,
    err: String,
}

struct Reading {
    label: String,
    broken: Option<String>,
}

struct Case {
    dir: PathBuf,
    task: String,
}

static NEXT: AtomicUsize = AtomicUsize::new(0);

/// `cargo test` can place `libtod_syncfault.so` in a separate build unit from the test executable.
fn library() -> PathBuf {
    let profile = Path::new(HARNESS).parent().expect("the binary's directory");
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

fn harness(command: &mut Command) -> String {
    let output = command.output().expect("start the harness");
    assert!(
        output.status.success(),
        "{command:?} ended with {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// The lines of a status print without the fields that hold the time of the call or an age at that time.
fn state(out: &str) -> Vec<String> {
    let timed = |field: &&str| {
        ["at_ms=", "_age_ms="]
            .iter()
            .any(|name| field.starts_with(name) || field.contains(name))
            && !field.starts_with("paused_at_ms=")
    };
    out.lines()
        .map(|line| {
            let kept: Vec<&str> = line.split(' ').filter(|field| !timed(field)).collect();
            kept.join(" ")
        })
        .collect()
}

impl Case {
    fn new() -> Self {
        let number = NEXT.fetch_add(1, Ordering::SeqCst);
        let name = format!("tod-binary-log-sync-{}-{number}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        harness(Command::new(HARNESS).arg("scratch").arg(&dir));
        let mut case = Self {
            dir,
            task: String::new(),
        };
        let mut make = Command::new(HARNESS);
        make.arg("root").arg(case.root());
        case.under(&mut make, &[]);
        case.task = harness(&mut make).trim().to_owned();
        case
    }

    fn root(&self) -> PathBuf {
        self.dir.join("world/root")
    }

    fn text(&self, name: &str) -> String {
        fs::read_to_string(self.dir.join(name)).unwrap_or_default()
    }

    fn under(&self, command: &mut Command, settings: &[(&str, String)]) {
        // `SYNCFAULT_DIRECT` alone passes from the test's own environment to the command.
        let direct = std::env::var_os("SYNCFAULT_DIRECT");
        for (name, _) in std::env::vars_os() {
            if name.to_string_lossy().starts_with("SYNCFAULT_") {
                command.env_remove(name);
            }
        }
        command.envs(direct.map(|value| ("SYNCFAULT_DIRECT", value)));
        command
            .env("LD_PRELOAD", library())
            .env("SYNCFAULT_SHADOW", self.dir.join("shadow"))
            .env("SYNCFAULT_KERNEL", "skip")
            .env("SYNCFAULT_NAMES", "journal");
        for (name, value) in settings {
            command.env(name, value);
        }
    }

    /// Runs `tod <word>` on `root`, under the library where `settings` is given.
    fn tod(&self, word: &str, root: &Path, settings: Option<&[(&str, String)]>) -> Ran {
        let mut command = Command::new(TOD);
        command.arg(word).arg(root);
        if word == "cancel" {
            command.arg(&self.task);
        }
        if let Some(settings) = settings {
            self.under(&mut command, settings);
        }
        let output = command.output().expect("start the binary");
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim_end().to_owned();
        Ran {
            // The library ends a process ahead of a chosen event with a status of its own.
            code: output.status.code().unwrap_or(-1),
            out: text(&output.stdout),
            err: text(&output.stderr),
        }
    }

    /// The log syncs of the last process in `sync.log`: the call's number and the file's name.
    fn log_syncs(&self, from: usize) -> Vec<(usize, String)> {
        let log = self.text("shadow/sync.log");
        let calls = log.lines().skip(from);
        calls
            .filter_map(|line| match fields(line).as_slice() {
                [number, _, "file", name, ..] if name.ends_with("-wal") => {
                    Some((number.parse().ok()?, (*name).to_owned()))
                }
                _ => None,
            })
            .collect()
    }

    fn sync_calls(&self) -> usize {
        self.text("shadow/sync.log").lines().count()
    }

    /// The logs that hold bytes in the live root.
    fn logs(&self) -> Vec<String> {
        let mut found = Vec::new();
        for store in ["records", "blobs"] {
            let entries = fs::read_dir(self.root().join(store));
            for entry in entries.into_iter().flatten().flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                let len = entry.metadata().map_or(0, |data| data.len());
                if name.ends_with("-wal") && len > 0 {
                    found.push(format!("{name} ({len} bytes)"));
                }
            }
        }
        found.sort();
        found
    }

    /// Builds the image `kind` of the root a second time under `name`, since a command that opens an
    /// image folds its logs.
    fn image(&self, kind: &str, name: &str) -> PathBuf {
        let image = self.dir.join(format!("image-{name}"));
        harness(
            Command::new(HARNESS)
                .args(["image", kind])
                .arg(&self.dir)
                .arg(&image),
        );
        image.join("root")
    }

    /// What the harness's `dump` prints of a root: the open's answer, every record and each file's check.
    fn dump(&self, root: &Path) -> Vec<String> {
        let text = harness(Command::new(HARNESS).arg("dump").arg(root));
        text.lines().map(str::to_owned).collect()
    }
}

impl Drop for Case {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// Runs the scenario's commands up to the faulted one, which meets the fault at sync call `call` (0: none).
/// Answers the case, the faulted command's result and a label of what it left.
/// Runs the commands of `ahead` on a new root and answers the count of sync calls so far.
fn ahead(scenario: Scenario) -> (Case, usize) {
    let case = Case::new();
    for word in scenario.ahead {
        let ran = case.tod(word, &case.root(), Some(&[]));
        assert_eq!(ran.code, 0, "tod {word} ahead of the fault: {}", ran.err);
    }
    let calls = case.sync_calls();
    (case, calls)
}

/// Runs the scenario's commands ahead of the faulted one on a new root.
fn prelude(scenario: Scenario, pages: Pages) -> Case {
    let (case, from) = ahead(scenario);
    let Some(word) = scenario.closing else {
        return case;
    };
    let call = if pages == Pages::Synced {
        0
    } else {
        // The close's sync of the record store's log is the last one of a run with every sync passed.
        let (probe, from) = ahead(scenario);
        probe.tod(word, &probe.root(), Some(&[]));
        let syncs = probe.log_syncs(from);
        let own = syncs.iter().rev().find(|(_, name)| name == "store.db-wal");
        own.expect("the command syncs the record store's log").0
    };
    let data = if pages == Pages::Dirty {
        "keep"
    } else {
        "drop"
    };
    let settings = [
        ("SYNCFAULT_FAIL", call.to_string()),
        ("SYNCFAULT_DATA", data.to_owned()),
        ("SYNCFAULT_SHAPE", "rest".to_owned()),
    ];
    let ran = case.tod(word, &case.root(), Some(&settings));
    assert_eq!(ran.code, 0, "tod {word}, whose close fails: {}", ran.err);
    if call > 0 {
        let log = case.text("shadow/sync.log");
        let failed = log.lines().skip(from).find(|line| line.ends_with("\tFAIL"));
        let close = failed.is_some_and(|line| fields(line)[3] == "store.db-wal");
        assert!(
            close,
            "the first failed call is a sync of the record store's log: {failed:?}"
        );
        assert!(!case.logs().is_empty(), "tod {word} leaves its log");
    }
    case
}

fn faulted(scenario: Scenario, pages: Pages, call: usize) -> (Case, Ran, String) {
    let case = prelude(scenario, pages);
    let data = if pages == Pages::Dirty {
        "keep"
    } else {
        "drop"
    };
    let shape = if scenario.span == Span::Rest {
        "rest"
    } else {
        "once"
    };
    let settings = [
        ("SYNCFAULT_FAIL", call.to_string()),
        ("SYNCFAULT_DATA", data.to_owned()),
        ("SYNCFAULT_SHAPE", shape.to_owned()),
    ];
    let ran = case.tod(scenario.word, &case.root(), Some(&settings));
    let left = case.logs();
    let label = format!(
        "tod {} ended with status {} ({}) and left {}",
        scenario.word,
        ran.code,
        if ran.code == 0 { &ran.out } else { &ran.err },
        if left.is_empty() {
            "no log".to_owned()
        } else {
            left.join(", ")
        }
    );
    (case, ran, label)
}

/// The promise behind the next command, which ran to its end or ended ahead of event `cut`. The root's
/// own `tod status` runs behind the image, so the image holds what the next command left.
fn reading(case: &Case, next: &str, label: String, cut: Option<(usize, String)>) -> Reading {
    let mut settings = vec![("SYNCFAULT_EVENTS", "1".to_owned())];
    if let Some((event, _)) = &cut {
        settings.push(("SYNCFAULT_CUT_EVENT", event.to_string()));
    }
    let ran = case.tod(next, &case.root(), Some(&settings));
    if let Some((event, traced)) = &cut {
        let record = cut_record(&case.text("shadow/events.log"), *event, true);
        if record.as_ref() != Some(traced) {
            let broken = format!(
                "no cut record matches event {event}: the run was cut at {record:?}, the traced event is {traced:?}"
            );
            return Reading {
                label,
                broken: Some(broken),
            };
        }
    }
    if cut.is_none() && ran.code != 0 {
        let broken = format!("the next tod {next} ended with {}: {}", ran.code, ran.err);
        return Reading {
            label,
            broken: Some(broken),
        };
    }
    let label = match cut {
        None => format!("{label}; tod {next} then printed {:?}", ran.out),
        Some(_) => label,
    };
    let kind = if cut.is_some() { "mains" } else { "synced" };
    let (for_status, for_dump) = (case.image(kind, "status"), case.image(kind, "dump"));
    let held = case.tod("status", &for_status, None);
    let image = case.dump(&for_dump);
    let live = case.tod("status", &case.root(), None);
    let damage = |line: &&String| {
        let check = ["integrity\t", "index\t"].iter();
        let failed =
            check.into_iter().any(|kind| line.starts_with(kind)) && !line.ends_with("\tok");
        failed || line.starts_with("open\tERR") || line.starts_with("scan\t")
    };
    let records = |lines: &[String]| -> Vec<String> {
        let rows = lines.iter().filter(|line| line.starts_with("record\t"));
        rows.cloned().collect()
    };
    // A record's line holds its key and version in the second field.
    let named = |row: &String| {
        fields(row)
            .get(1)
            .map_or_else(String::new, |at| (*at).to_owned())
    };
    let mut broken = Vec::new();
    if held.code != 0 {
        broken.push(format!(
            "on the image, tod status ended with {}: {}",
            held.code, held.err
        ));
    }
    let damaged: Vec<&String> = image.iter().filter(damage).collect();
    if !damaged.is_empty() {
        broken.push(format!("the image is damaged: {damaged:?}"));
    }
    if cut.is_none() {
        if held.code == 0 && state(&held.out) != state(&live.out) {
            broken.push(format!(
                "tod status prints {:?} on the root, and on the image it prints {:?}",
                state(&live.out),
                state(&held.out)
            ));
        }
        let (root, image) = (records(&case.dump(&case.root())), records(&image));
        if root != image {
            let absent: Vec<String> = root
                .iter()
                .filter(|row| !image.contains(row))
                .map(named)
                .collect();
            let added: Vec<String> = image
                .iter()
                .filter(|row| !root.contains(row))
                .map(named)
                .collect();
            broken.push(format!(
                "the root holds {} records and its image {}; on the root alone: {absent:?}; on the image alone: {added:?}",
                root.len(),
                image.len()
            ));
        }
    }
    let broken = (!broken.is_empty()).then(|| broken.join("\n    "));
    Reading { label, broken }
}

/// `cut_record` returns the kind, offset, length, and main-file flag for `event`.
/// With `cut` set, the event must carry the mark `CUT`.
fn cut_record(log: &str, event: usize, cut: bool) -> Option<String> {
    log.lines().find_map(|line| match fields(line).as_slice() {
        [_, number, kind, name, at, count, _, mark]
            if number.parse() == Ok(event) && (!cut || *mark == "CUT") =>
        {
            Some(format!(
                "{kind} main={} at {at} len {count}",
                name.ends_with(".db")
            ))
        }
        _ => None,
    })
}

/// `copy_writes` pairs each event number with its record for main-file writes after the first in the
/// probe's `scenario.next` command.
fn copy_writes(scenario: Scenario, pages: Pages, call: usize) -> Vec<(usize, String)> {
    let (probe, _, _) = faulted(scenario, pages, call);
    let settings = [("SYNCFAULT_EVENTS", "1".to_owned())];
    probe.tod(scenario.next, &probe.root(), Some(&settings));
    let events = probe.text("shadow/events.log");
    let writes = events
        .lines()
        .filter_map(|line| match fields(line).as_slice() {
            [_, number, "pwrite", name, ..]
                if name.ends_with(".db") && !name.starts_with(".new-") =>
            {
                number.parse().ok()
            }
            _ => None,
        });
    let writes = writes.skip(1);
    let traced = writes.filter_map(|event| Some((event, cut_record(&events, event, false)?)));
    traced.collect()
}

/// One reading for each log sync of the scenario's command, and for `Image::Inside` one for each cut.
fn readings(scenario: Scenario, pages: Pages) -> Vec<Reading> {
    if pages == Pages::Synced {
        let (case, ran, label) = faulted(scenario, pages, 0);
        assert_eq!(ran.code, 0, "with every sync passed: {label}");
        return vec![reading(&case, scenario.next, label, None)];
    }
    let probe = prelude(scenario, pages);
    let from = probe.sync_calls();
    probe.tod(scenario.word, &probe.root(), Some(&[]));
    let syncs = probe.log_syncs(from);
    assert!(!syncs.is_empty(), "the command syncs a log");
    let mut found = Vec::new();
    for (call, name) in syncs {
        let at = format!("sync call {call}, of {name}");
        if scenario.image == Image::Behind {
            let (case, _, label) = faulted(scenario, pages, call);
            found.push(reading(
                &case,
                scenario.next,
                format!("{at}: {label}"),
                None,
            ));
            continue;
        }
        for (index, event) in copy_writes(scenario, pages, call).into_iter().enumerate() {
            let (case, _, label) = faulted(scenario, pages, call);
            let cut = format!(
                "{at}: {label}; power lost ahead of write {} of the next tod {} to a main file",
                index + 2,
                scenario.next
            );
            found.push(reading(&case, scenario.next, cut, Some(event)));
        }
    }
    found
}

fn keeps(readings: &[Reading]) {
    for reading in readings {
        let verdict = reading.broken.as_deref().unwrap_or("kept");
        eprintln!("{}\n    {verdict}", reading.label);
    }
    let broken: Vec<String> = readings
        .iter()
        .filter_map(|reading| {
            let text = reading.broken.as_ref()?;
            Some(format!("{}\n    {text}", reading.label))
        })
        .collect();
    assert!(
        broken.is_empty(),
        "{} of {} readings break the promise\n{}",
        broken.len(),
        readings.len(),
        broken.join("\n")
    );
}

macro_rules! scenario {
    ($name:ident, $ahead:expr, $closing:expr, $word:literal, $next:literal, $span:ident, $image:ident $(, $mark:meta)?) => {
        mod $name {
            use super::*;

            const SCENARIO: Scenario = Scenario {
                ahead: &$ahead,
                closing: $closing,
                word: $word,
                next: $next,
                span: Span::$span,
                image: Image::$image,
            };

            #[test]
            fn with_every_sync_passed() {
                keeps(&readings(SCENARIO, Pages::Synced));
            }

            #[test]
            fn where_the_failed_sync_leaves_its_pages_dirty() {
                keeps(&readings(SCENARIO, Pages::Dirty));
            }

            #[test]
            $(#[$mark])?
            fn where_the_failed_sync_leaves_its_pages_clean() {
                keeps(&readings(SCENARIO, Pages::Clean));
            }
        }
    };
}

// A root's first `tod status` records one alert for each of its two sources, in two commits. The other
// commands run behind that status, so the `tod status` behind them commits nothing.
scenario!(
    status_behind_one_failed_call,
    [],
    None,
    "status",
    "status",
    Call,
    Behind
);
scenario!(
    pause_behind_one_failed_call,
    ["status"],
    None,
    "pause",
    "status",
    Call,
    Behind
);
scenario!(
    resume_behind_one_failed_call,
    ["status", "pause"],
    None,
    "resume",
    "status",
    Call,
    Behind
);
scenario!(
    cancel_behind_one_failed_call,
    ["status"],
    None,
    "cancel",
    "status",
    Call,
    Behind
);
scenario!(
    status_behind_a_device_failed_to_its_end,
    [],
    None,
    "status",
    "status",
    Rest,
    Behind
);
scenario!(
    pause_behind_a_device_failed_to_its_end,
    ["status"],
    None,
    "pause",
    "status",
    Rest,
    Behind
);
scenario!(
    resume_behind_a_device_failed_to_its_end,
    ["status", "pause"],
    None,
    "resume",
    "status",
    Rest,
    Behind
);
scenario!(
    cancel_behind_a_device_failed_to_its_end,
    ["status"],
    None,
    "cancel",
    "status",
    Rest,
    Behind
);
scenario!(
    cancel_again_behind_a_device_failed_to_its_end,
    ["status"],
    None,
    "cancel",
    "cancel",
    Rest,
    Behind
);
scenario!(
    status_inside_the_next_status,
    [],
    None,
    "status",
    "status",
    Rest,
    Inside
);
scenario!(
    pause_inside_the_next_status,
    ["status"],
    None,
    "pause",
    "status",
    Rest,
    Inside
);
scenario!(
    cancel_inside_the_next_status,
    ["status"],
    None,
    "cancel",
    "status",
    Rest,
    Inside,
    ignore =
        "fails on main at f82a2ef6: the next command admits a log that the device never received"
);
// A command whose close fails answers 0 and leaves a log that the device holds. The faulted command
// then writes behind those frames, as a later commit of that log.
scenario!(
    pause_behind_a_resume_whose_close_failed,
    ["status", "pause"],
    Some("resume"),
    "pause",
    "status",
    Rest,
    Behind
);
scenario!(
    resume_behind_a_pause_whose_close_failed,
    ["status"],
    Some("pause"),
    "resume",
    "status",
    Rest,
    Behind
);
