//! The cases check whether acknowledged puts survive a power loss when a store is opened again after a
//! failed sync of its log.
//!
//! A case runs a store's workload in two processes under the sync-fault library. The first process makes
//! the store and commits. In the `Dirty` and `Clean` cases the selected put returns an error when its
//! commit's log sync fails. The process then ends with its handle open unless the scenario is
//! `RestThenClose` or `CallThenClose`. The second process opens the store and puts. The case then builds
//! the image a power loss leaves and reads every acknowledged put through the store's own `open` of that
//! image.
//!
//! Each case asserts the stores' promise: the image opens, and every put that answered `Ok` is present.
//!
//! A scenario has three cases, one for each rule of the kernel in [`Pages`]. `Synced` and `Dirty` are the
//! controls. `Clean` models the rule that `docs/decisions/38-two-durability-modes.md` names: the kernel
//! marks the failed sync's pages clean, and a new sync covers nothing.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

const EXE: &str = env!("CARGO_BIN_EXE_tod-syncfault");

/// `Pages` selects the sync behavior the harness models for the first process's log.
#[derive(Clone, Copy, PartialEq)]
enum Pages {
    /// Every sync passes.
    Synced,
    /// The selected sync fails and leaves its pages dirty; the next successful sync of the file writes them.
    Dirty,
    /// The selected sync fails and leaves its pages clean and unwritten, readable from the page cache.
    Clean,
}

/// `Span` selects how long the device fails: for one sync call, or from that call to the first process's
/// end. With `RestThenClose` the first process also closes its handle and exits cleanly.
#[derive(Clone, Copy, PartialEq)]
enum Span {
    Call,
    Rest,
    RestThenClose,
    CallThenClose,
    /// When fault injection triggers, one sync call fails. The first process drops the faulted handle,
    /// reopens the store, and issues puts.
    CallThenReopen,
    /// When fault injection triggers, one sync call fails. The first process keeps the faulted handle open,
    /// reopens the store, and issues puts.
    CallThenKeep,
    /// When fault injection triggers, successive sync calls fail. The first process drops the faulted
    /// handle, reopens the store, and issues puts.
    RestThenReopen,
}

impl Span {
    fn rest(self) -> bool {
        matches!(
            self,
            Self::Rest | Self::RestThenClose | Self::RestThenReopen
        )
    }

    fn exit(self) -> &'static str {
        match self {
            Self::RestThenClose | Self::CallThenClose => "clean",
            Self::CallThenReopen | Self::RestThenReopen => "reopen",
            Self::CallThenKeep => "keep",
            Self::Call | Self::Rest => "kill",
        }
    }
}

/// `put` identifies the commit whose log sync the harness targets in the `store` workload.
#[derive(Clone, Copy)]
struct Scenario {
    store: &'static str,
    put: &'static str,
    span: Span,
}

struct Reading {
    label: String,
    opened: Result<(), String>,
    acknowledged: usize,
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

impl Case {
    fn new(store: &'static str) -> Self {
        let number = NEXT.fetch_add(1, Ordering::SeqCst);
        let name = format!("tod-failed-log-sync-{}-{number}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        run(Command::new(EXE).arg("scratch").arg(&dir));
        Self { dir, store }
    }

    fn text(&self, name: &str) -> String {
        fs::read_to_string(self.dir.join(name)).unwrap_or_default()
    }

    fn process(&self, phase: &str, settings: &[(&str, String)]) {
        let mut command = Command::new(EXE);
        command
            .args(["work", self.store, phase])
            .arg(self.dir.join("world"))
            .arg(self.dir.join("acks"));
        // `SYNCFAULT_DIRECT` alone passes from the test's own environment to the workload.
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
            .env("SYNCFAULT_STEP", self.dir.join("step"))
            .env("SYNCFAULT_KERNEL", "skip")
            .env("SYNCFAULT_NAMES", "journal")
            .env("SYNCFAULT_EXIT", "kill");
        for (name, value) in settings {
            command.env(name, value);
        }
        run(&mut command);
    }

    fn first(&self, scenario: Scenario, pages: Pages, call: usize) {
        self.first_with(scenario, pages, call, &[]);
    }

    fn first_with(&self, scenario: Scenario, pages: Pages, call: usize, more: &[(&str, String)]) {
        let fail = if pages == Pages::Synced { 0 } else { call };
        let data = if pages == Pages::Dirty {
            "keep"
        } else {
            "drop"
        };
        let shape = if scenario.span.rest() && fail > 0 {
            "rest"
        } else {
            "once"
        };
        let mut settings = vec![
            ("SYNCFAULT_FAIL", fail.to_string()),
            ("SYNCFAULT_DATA", data.to_owned()),
            ("SYNCFAULT_SHAPE", shape.to_owned()),
            ("SYNCFAULT_EXIT", scenario.span.exit().to_owned()),
        ];
        settings.extend(more.iter().cloned());
        self.process("first", &settings);
        let acks = self.text("acks");
        let refused: Vec<&str> = acks
            .lines()
            .filter(|line| line.contains("\tERR\t"))
            .collect();
        if pages == Pages::Synced {
            assert!(refused.is_empty(), "a call answered an error: {refused:?}");
        } else {
            let failed = self.text("shadow/sync.log");
            let failed = failed.lines().find(|line| line.ends_with("\tFAIL"));
            let log = failed.is_some_and(|line| fields(line)[3].ends_with("-wal"));
            assert!(log, "the failed sync call is a sync of a log: {failed:?}");
            let own = format!("first\tput\t{}\tERR\t", scenario.put);
            let answered = refused.len() == 1 && refused[0].starts_with(&own);
            assert!(
                answered,
                "the failed commit alone answers an error: {refused:?}"
            );
        }
    }

    fn second(&self, cut: Option<usize>) {
        let mut settings = vec![("SYNCFAULT_EVENTS", "1".to_owned())];
        if let Some(event) = cut {
            settings.push(("SYNCFAULT_CUT_EVENT", event.to_string()));
        }
        self.process("second", &settings);
        let acks = self.text("acks");
        let lines = || acks.lines().filter(|line| line.starts_with("second\t"));
        let refused: Vec<&str> = lines().filter(|line| line.contains("\tERR\t")).collect();
        assert!(
            refused.is_empty(),
            "the second process's handle answered an error: {refused:?}"
        );
        let opened = lines().any(|line| line.starts_with("second\topen\t\tOK"));
        assert!(
            opened || cut.is_some(),
            "the second process opens the store"
        );
    }

    fn acknowledged(&self) -> usize {
        let acks = self.text("acks");
        let put = |line: &&str| matches!(fields(line).as_slice(), [_, "put", _, "OK", _]);
        acks.lines().filter(put).count()
    }

    /// `cut_at` requires a `CUT` record for `event` in the case's events log.
    /// The record's kind, file name, offset, length and step equal those of `event` in `traced`.
    fn cut_at(&self, traced: &str, event: usize) {
        let numbered = |log: &str, cut: bool| {
            log.lines().find_map(|line| match fields(line).as_slice() {
                [_, number, kind, name, at, count, step, mark]
                    if number.parse() == Ok(event) && (!cut || *mark == "CUT") =>
                {
                    // Names that differ only in the leading digits after `.new-` produce the same name field.
                    let name = match name.strip_prefix(".new-") {
                        Some(rest) => rest.trim_start_matches(|digit: char| digit.is_ascii_digit()),
                        None => name,
                    };
                    Some([*kind, name, *at, *count, *step].join(" "))
                }
                _ => None,
            })
        };
        let events = self.text("shadow/events.log");
        let (cut, named) = (numbered(&events, true), numbered(traced, false));
        assert!(
            cut.is_some() && cut == named,
            "no cut record matches event {event}: the run was cut at {cut:?}, the traced event is {named:?}"
        );
    }

    fn read(&self, kind: &str, label: String) -> Reading {
        let image = self.dir.join(format!("image-{kind}"));
        run(Command::new(EXE)
            .args(["image", kind])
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
            acknowledged: self.acknowledged(),
            absent: absent.collect(),
        }
    }
}

impl Drop for Case {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// The harness targets the last log sync in the step of `scenario.put`, numbered in a run of the first
/// process in which every sync passes.
fn log_sync(scenario: Scenario) -> usize {
    let probe = Case::new(scenario.store);
    probe.first(scenario, Pages::Synced, 0);
    let step = format!("first: put {}", scenario.put);
    let log = probe.text("shadow/sync.log");
    let mut numbers = log
        .lines()
        .filter_map(|line| match fields(line).as_slice() {
            [number, _, "file", name, at, _] if name.ends_with("-wal") && *at == step => {
                number.parse().ok()
            }
            _ => None,
        });
    numbers
        .next_back()
        .expect("a log sync inside the put's step")
}

/// Both processes run to their ends. The image holds what the passed syncs made durable.
fn behind_the_second_process(scenario: Scenario, pages: Pages) -> Vec<Reading> {
    let case = Case::new(scenario.store);
    case.first(scenario, pages, log_sync(scenario));
    let before = case.acknowledged();
    case.second(None);
    let puts = case.acknowledged() - before;
    assert!(puts > 0, "the second process's handle acknowledges a put");
    let label = format!("behind the second process, which acknowledged {puts} puts");
    vec![case.read("synced", label)]
}

/// The harness stops the second process before selected main-file writes of a checkpoint, starting with the
/// second write. The image holds the main files as written beside the logs as synced.
fn inside_the_copy(scenario: Scenario, pages: Pages) -> Vec<Reading> {
    let call = log_sync(scenario);
    let probe = Case::new(scenario.store);
    probe.first(scenario, pages, call);
    probe.second(None);
    let events = probe.text("shadow/events.log");
    let copy: Vec<usize> = events
        .lines()
        .filter_map(|line| match fields(line).as_slice() {
            [_, number, "pwrite", name, _, _, step, _]
                if step.starts_with("second: ")
                    && !name.ends_with("-wal")
                    && !name.ends_with("-shm") =>
            {
                number.parse().ok()
            }
            _ => None,
        })
        .collect();
    if pages == Pages::Synced && copy.len() < 2 {
        let label = "behind the second process, whose handle copied less than two pages".to_owned();
        return vec![probe.read("synced", label)];
    }
    assert!(
        copy.len() >= 2,
        "the second process copies two pages or more: {copy:?}"
    );
    let stride = (copy.len() / 12).max(1);
    let cuts = (1..copy.len()).step_by(stride);
    cuts.map(|at| {
        let case = Case::new(scenario.store);
        case.first(scenario, pages, call);
        case.second(Some(copy[at]));
        case.cut_at(&events, copy[at]);
        let label = format!(
            "ahead of write {} of {} of the second process's copy",
            at + 1,
            copy.len()
        );
        case.read("mains", label)
    })
    .collect()
}

/// One process runs the whole workload. The image holds what the passed syncs made durable.
fn behind_the_reopen(scenario: Scenario, pages: Pages) -> Vec<Reading> {
    let case = Case::new(scenario.store);
    case.first(scenario, pages, log_sync(scenario));
    let acks = case.text("acks");
    let later = |line: &&str| matches!(fields(line).as_slice(), ["second", "put", _, "OK", _]);
    let puts = acks.lines().filter(later).count();
    assert!(
        puts > 0 || pages == Pages::Synced,
        "the handle of the second open acknowledges a put"
    );
    let label = format!("behind the second open of one process, which acknowledged {puts} puts");
    vec![case.read("synced", label)]
}

/// One process runs the whole workload, and the harness ends it before selected main-file writes that
/// follow the failed put. The image holds the main files as written beside the logs as synced.
fn inside_the_copy_behind_the_reopen(scenario: Scenario, pages: Pages) -> Vec<Reading> {
    let call = log_sync(scenario);
    let logged = [("SYNCFAULT_EVENTS", "1".to_owned())];
    let probe = Case::new(scenario.store);
    probe.first_with(scenario, pages, call, &logged);
    if pages == Pages::Synced {
        let label = "behind the process, in which every sync passed".to_owned();
        return vec![probe.read("synced", label)];
    }
    let events = probe.text("shadow/events.log");
    let copy: Vec<usize> = events
        .lines()
        .filter_map(|line| match fields(line).as_slice() {
            [_, number, "pwrite", name, _, _, step, _]
                if (step.starts_with("second: ") || step.ends_with("the faulted handle"))
                    && !name.ends_with("-wal")
                    && !name.ends_with("-shm") =>
            {
                number.parse().ok()
            }
            _ => None,
        })
        .collect();
    assert!(
        copy.len() >= 2,
        "the process copies two pages or more behind the failed put: {copy:?}"
    );
    let stride = (copy.len() / 12).max(1);
    let cuts = (1..copy.len()).step_by(stride);
    cuts.map(|at| {
        let case = Case::new(scenario.store);
        let cut = [
            logged[0].clone(),
            ("SYNCFAULT_CUT_EVENT", copy[at].to_string()),
        ];
        case.first_with(scenario, pages, call, &cut);
        case.cut_at(&events, copy[at]);
        let label = format!(
            "ahead of write {} of {} of the copy behind the failed put",
            at + 1,
            copy.len()
        );
        case.read("mains", label)
    })
    .collect()
}

/// The stores' promise at a power loss: the image opens, and every put that answered `Ok` is present.
fn keeps(readings: &[Reading]) {
    let broken = |reading: &Reading| match &reading.opened {
        Err(reason) => Some(format!(
            "{}: the store does not open ({reason}); {} puts answered Ok",
            reading.label, reading.acknowledged
        )),
        Ok(()) if reading.absent.is_empty() => None,
        Ok(()) => Some(format!(
            "{}: answered Ok and absent: {}",
            reading.label,
            reading.absent.join(", ")
        )),
    };
    let broken: Vec<String> = readings.iter().filter_map(broken).collect();
    assert!(
        broken.is_empty(),
        "{} of {} images break the promise\n{}",
        broken.len(),
        readings.len(),
        broken.join("\n")
    );
}

macro_rules! scenario {
    ($name:ident, $images:ident, $store:literal, $put:literal, $span:ident) => {
        scenario!(
            $name,
            $images,
            $store,
            $put,
            $span,
        );
    };
    ($name:ident, $images:ident, $store:literal, $put:literal, $span:ident, $(#[$clean:meta])*) => {
        mod $name {
            use super::*;

            const SCENARIO: Scenario = Scenario {
                store: $store,
                put: $put,
                span: Span::$span,
            };

            #[test]
            fn with_every_sync_passed() {
                keeps(&$images(SCENARIO, Pages::Synced));
            }

            #[test]
            fn where_the_failed_sync_leaves_its_pages_dirty() {
                keeps(&$images(SCENARIO, Pages::Dirty));
            }

            #[test]
            $(#[$clean])*
            fn where_the_failed_sync_leaves_its_pages_clean() {
                keeps(&$images(SCENARIO, Pages::Clean));
            }
        }
    };
}

scenario!(
    record_store_keeps_the_next_handles_puts,
    behind_the_second_process,
    "records",
    "r1",
    Call
);
scenario!(
    record_store_keeps_the_puts_of_an_adopted_connection,
    behind_the_second_process,
    "records-adopted",
    "r1",
    Call
);
scenario!(
    blob_store_keeps_the_next_handles_puts,
    behind_the_second_process,
    "blobs",
    "c1:p4",
    Call,
);
scenario!(
    spool_keeps_the_next_handles_puts,
    behind_the_second_process,
    "spool",
    "a1",
    Rest
);
scenario!(
    record_store_opens_behind_the_next_handles_automatic_checkpoint,
    behind_the_second_process,
    "records-idle",
    "m7",
    Call
);
scenario!(
    record_store_opens_where_the_failed_process_closed_its_handle,
    behind_the_second_process,
    "records-idle",
    "m7",
    RestThenClose
);
scenario!(
    record_store_opens_behind_the_next_handles_close,
    behind_the_second_process,
    "records-prefix",
    "m7",
    Call
);
scenario!(
    spool_opens_behind_the_next_handles_close,
    behind_the_second_process,
    "spool-closer",
    "b7",
    Rest
);
scenario!(
    blob_store_keeps_its_puts_behind_the_next_handles_close,
    behind_the_second_process,
    "blobs-prefix",
    "c1:p7",
    Call,
);
scenario!(
    record_store_opens_inside_the_next_handles_copy,
    inside_the_copy,
    "records-closer",
    "m7",
    Call,
);
scenario!(
    spool_opens_inside_the_next_handles_copy,
    inside_the_copy,
    "spool-closer",
    "b7",
    Rest
);
scenario!(
    blob_store_keeps_its_puts_inside_the_next_handles_copy,
    inside_the_copy,
    "blobs-closer",
    "c1:p6",
    Call,
);
scenario!(
    record_store_keeps_the_puts_behind_a_reopen_in_one_process,
    behind_the_reopen,
    "records-serve",
    "m7",
    RestThenReopen,
);
scenario!(
    record_store_opens_behind_a_reopen_and_an_automatic_checkpoint,
    behind_the_reopen,
    "records-servelong",
    "m7",
    RestThenReopen,
);
scenario!(
    record_store_keeps_the_puts_behind_a_reopen_whose_close_passed,
    behind_the_reopen,
    "records-serve",
    "m7",
    CallThenReopen,
);
scenario!(
    record_store_keeps_the_puts_beside_a_kept_faulted_handle,
    behind_the_reopen,
    "records-serve",
    "m7",
    CallThenKeep,
);
scenario!(
    spool_keeps_the_puts_behind_a_reopen_in_one_process,
    behind_the_reopen,
    "spool-serve",
    "b7",
    RestThenReopen,
);
scenario!(
    spool_keeps_the_puts_beside_a_kept_faulted_handle,
    behind_the_reopen,
    "spool-serve",
    "b7",
    CallThenKeep,
);
scenario!(
    blob_store_keeps_the_puts_behind_a_reopen_in_one_process,
    behind_the_reopen,
    "blobs-serve",
    "c1:p6",
    RestThenReopen,
);
scenario!(
    blob_store_keeps_the_puts_beside_a_kept_faulted_handle,
    behind_the_reopen,
    "blobs-serve",
    "c1:p6",
    CallThenKeep,
);
scenario!(
    blob_store_keeps_its_puts_inside_the_copy_behind_a_reopen,
    inside_the_copy_behind_the_reopen,
    "blobs-serve",
    "c1:p6",
    RestThenReopen,
);
scenario!(
    blob_store_keeps_the_puts_behind_a_reopen_on_a_log_started_anew,
    behind_the_reopen,
    "blobs-serveturn",
    "c1:p6",
    RestThenReopen,
);
scenario!(
    blob_store_keeps_its_puts_inside_the_copy_behind_a_reopen_of_a_filled_compartment,
    inside_the_copy_behind_the_reopen,
    "blobs-servepick",
    "c1:p201",
    RestThenReopen,
);
scenario!(
    record_store_keeps_the_next_starts_puts_behind_a_close_on_a_failing_device,
    behind_the_second_process,
    "records-prefix",
    "m7",
    RestThenClose,
);
scenario!(
    record_store_keeps_the_next_starts_puts_behind_a_close_that_passed,
    behind_the_second_process,
    "records-prefix",
    "m7",
    CallThenClose,
);
scenario!(
    spool_keeps_the_next_starts_puts_behind_a_close_on_a_failing_device,
    behind_the_second_process,
    "spool-closer",
    "b7",
    RestThenClose,
);
scenario!(
    spool_keeps_the_next_starts_puts_behind_a_close_that_passed,
    behind_the_second_process,
    "spool-closer",
    "b7",
    CallThenClose,
);
scenario!(
    blob_store_keeps_the_next_starts_puts_behind_a_close_on_a_failing_device,
    behind_the_second_process,
    "blobs-closer",
    "c1:p6",
    RestThenClose,
);
scenario!(
    blob_store_keeps_the_next_starts_puts_behind_a_close_that_passed,
    behind_the_second_process,
    "blobs-closer",
    "c1:p6",
    CallThenClose,
);
scenario!(
    blob_store_keeps_its_puts_inside_the_next_starts_copy_behind_a_close_on_a_failing_device,
    inside_the_copy,
    "blobs-closer",
    "c1:p6",
    RestThenClose,
);
scenario!(
    blob_store_keeps_a_filled_compartment_inside_the_next_starts_copy,
    inside_the_copy,
    "blobs-servepick",
    "c1:p201",
    Call,
);
scenario!(
    blob_store_keeps_a_filled_compartment_inside_the_next_starts_copy_behind_a_close_on_a_failing_device,
    inside_the_copy,
    "blobs-servepick",
    "c1:p201",
    RestThenClose,
);
scenario!(
    record_store_keeps_a_commit_that_the_next_start_finds_present,
    behind_the_second_process,
    "records-retry",
    "m7",
    Call,
);
scenario!(
    spool_keeps_an_append_that_the_next_start_repeats,
    behind_the_second_process,
    "spool-retry",
    "b7",
    Rest,
);
scenario!(
    blob_store_keeps_a_payload_that_the_next_start_finds_present,
    behind_the_second_process,
    "blobs-retry",
    "c1:p7",
    Call,
);
scenario!(
    blob_store_keeps_a_payload_of_a_filled_compartment_that_the_next_start_finds_present,
    behind_the_second_process,
    "blobs-retrypick",
    "c1:p201",
    Call,
);

fn traced_copy(scenario: Scenario) -> (usize, String, Vec<usize>) {
    let call = log_sync(scenario);
    let probe = Case::new(scenario.store);
    probe.first(scenario, Pages::Synced, call);
    probe.second(None);
    let events = probe.text("shadow/events.log");
    let writes = events
        .lines()
        .filter_map(|line| match fields(line).as_slice() {
            [_, number, "pwrite", _, _, _, step, _] if step.starts_with("second: ") => {
                number.parse().ok()
            }
            _ => None,
        });
    let writes = writes.collect();
    (call, events, writes)
}

const CUT_SCENARIO: Scenario = Scenario {
    store: "records",
    put: "r1",
    span: Span::Call,
};

#[test]
fn a_reading_of_a_cut_names_the_event_its_run_ended_at() {
    let (call, events, writes) = traced_copy(CUT_SCENARIO);
    let event = *writes.first().expect("the second process writes a file");
    let case = Case::new(CUT_SCENARIO.store);
    case.first(CUT_SCENARIO, Pages::Synced, call);
    case.second(Some(event));
    case.cut_at(&events, event);
}

#[test]
#[should_panic(expected = "no cut record matches event 1000000")]
fn a_cut_at_an_event_the_run_never_reaches_is_no_reading() {
    let (call, events, _) = traced_copy(CUT_SCENARIO);
    let case = Case::new(CUT_SCENARIO.store);
    case.first(CUT_SCENARIO, Pages::Synced, call);
    case.second(Some(1_000_000));
    case.cut_at(&events, 1_000_000);
}

#[test]
#[should_panic(expected = "no cut record matches event")]
fn a_cut_record_at_another_event_is_no_reading() {
    let (call, events, writes) = traced_copy(CUT_SCENARIO);
    let event = *writes.first().expect("the second process writes a file");
    let case = Case::new(CUT_SCENARIO.store);
    case.first(CUT_SCENARIO, Pages::Synced, call);
    case.second(Some(event));
    let moved = events.replace("\tpwrite\t", "\tpwrite64\t");
    case.cut_at(&moved, event);
}

#[test]
fn a_process_ends_by_sigkill_inside_its_selected_sync_with_the_kernels_answer_logged() {
    use std::os::unix::process::ExitStatusExt;
    let case = Case::new(CUT_SCENARIO.store);
    let mut command = Command::new(EXE);
    command
        .args(["work", case.store, "first"])
        .arg(case.dir.join("world"))
        .arg(case.dir.join("acks"));
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("SYNCFAULT_") {
            command.env_remove(name);
        }
    }
    command
        .env("LD_PRELOAD", library())
        .env("SYNCFAULT_SHADOW", case.dir.join("shadow"))
        .env("SYNCFAULT_STEP", case.dir.join("step"))
        .env("SYNCFAULT_FAIL", "1")
        .env("SYNCFAULT_SELFKILL", "1");
    let output = command.output().expect("start the harness");
    let status = output.status;
    assert_eq!(status.signal(), Some(9), "the workload ended with {status}");
    let log = case.text("shadow/sync.log");
    let last = log.lines().last().expect("a line of the sync log");
    assert_eq!(fields(last).first().copied(), Some("1"), "{last}");
    assert!(last.ends_with("\tok, then SIGKILL on itself"), "{last}");
}

#[test]
fn a_process_ends_by_sigkill_ahead_of_its_selected_sync() {
    use std::os::unix::process::ExitStatusExt;
    let case = Case::new(CUT_SCENARIO.store);
    let mut command = Command::new(EXE);
    command
        .args(["work", case.store, "first"])
        .arg(case.dir.join("world"))
        .arg(case.dir.join("acks"));
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("SYNCFAULT_") {
            command.env_remove(name);
        }
    }
    command
        .env("LD_PRELOAD", library())
        .env("SYNCFAULT_SHADOW", case.dir.join("shadow"))
        .env("SYNCFAULT_STEP", case.dir.join("step"))
        .env("SYNCFAULT_FAIL", "1")
        .env("SYNCFAULT_SELFKILL", "ahead");
    let output = command.output().expect("start the harness");
    let status = output.status;
    assert_eq!(status.signal(), Some(9), "the workload ended with {status}");
    let log = case.text("shadow/sync.log");
    let last = log.lines().last().expect("a line of the sync log");
    assert_eq!(fields(last).first().copied(), Some("1"), "{last}");
    assert!(
        last.ends_with("\tSIGKILL on itself ahead of the sync"),
        "{last}"
    );
}
