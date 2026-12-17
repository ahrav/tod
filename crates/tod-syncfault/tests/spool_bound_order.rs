use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

const EXE: &str = env!("CARGO_BIN_EXE_tod-syncfault");

#[derive(Clone, Copy, PartialEq)]
enum Pages {
    Synced,
    Dirty,
    Clean,
}

struct Case {
    dir: PathBuf,
}

static NEXT: AtomicUsize = AtomicUsize::new(0);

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

fn output(command: &mut Command) -> String {
    let output = command.output().expect("start the harness");
    assert!(
        output.status.success(),
        "{command:?} ended with {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

impl Case {
    fn new() -> Self {
        let number = NEXT.fetch_add(1, Ordering::SeqCst);
        let name = format!("tod-spool-bound-{}-{number}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        output(Command::new(EXE).arg("scratch").arg(&dir));
        Self { dir }
    }

    fn text(&self, name: &str) -> String {
        fs::read_to_string(self.dir.join(name)).unwrap_or_default()
    }

    fn host(&self, fail: usize, data: &str, plan: [&str; 3], close: bool) -> bool {
        let mut command = Command::new(EXE);
        for (name, _) in std::env::vars_os() {
            if name.to_string_lossy().starts_with("SYNCFAULT_") {
                command.env_remove(name);
            }
        }
        command
            .args(["order", "host"])
            .arg(self.dir.join("world"))
            .arg(self.dir.join("log"))
            .args(plan)
            .args(["64", "run"])
            .env("LD_PRELOAD", library())
            .env("SYNCFAULT_SHADOW", self.dir.join("shadow"))
            .env("SYNCFAULT_STEP", self.dir.join("step"))
            .env("SYNCFAULT_KERNEL", "skip")
            .env("SYNCFAULT_NAMES", "journal")
            .env("SYNCFAULT_QUIET", "fill")
            .env("SYNCFAULT_DATA", data)
            .env("SYNCFAULT_FAIL", fail.to_string());
        if !close {
            command.env("ORDER_NO_CLOSE", "1");
        }
        let status = command.status().expect("start the host");
        status.success()
    }

    fn image(&self) -> PathBuf {
        let image = self.dir.join("image");
        let mut command = Command::new(EXE);
        output(command.args(["image", "synced"]).arg(&self.dir).arg(&image));
        image
    }

    fn check(&self, dir: &Path, log: &str, guard: bool) -> String {
        let mut command = Command::new(EXE);
        command
            .args(["order", "check"])
            .arg(dir)
            .arg(self.dir.join(log));
        if guard {
            command.env("ORDER_GUARD", "1");
        }
        output(&mut command)
    }
}

impl Drop for Case {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }
}

fn failed_log(case: &Case, log_name: &str) -> bool {
    let log = case.text("shadow/sync.log");
    let failed = log.lines().find(|line| line.ends_with("\tFAIL"));
    failed.is_some_and(|line| line.contains(&format!("\t{log_name}\t")))
}

fn unrecorded_link(case: &Case) -> bool {
    let blobs = "stores/blobs";
    let names = |root: &str| -> Vec<String> {
        let entries = fs::read_dir(case.dir.join(root).join(blobs));
        let entries = entries.into_iter().flatten().flatten();
        entries
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect()
    };
    let (live, image) = (names("world"), names("image"));
    let main = |name: &&String| name.ends_with(".db") && !name.starts_with('.');
    let left = live.iter().any(|name| name.starts_with(".new-"));
    left && live.iter().filter(main).any(|name| !image.contains(name))
}

fn behind_a_failed_log_sync(pages: Pages, guard: bool, log_name: &str) {
    let runs = match (pages, log_name) {
        (Pages::Clean, "spool.db-wal") => 6,
        (Pages::Clean, _) => 2,
        _ => 1,
    };
    let mut from = 50;
    for _ in 0..runs {
        from = one_run(pages, guard, log_name, from) + 1;
    }
}

fn one_run(pages: Pages, guard: bool, log_name: &str, from: usize) -> usize {
    let plan = ["60", "20", "0"];
    let data = if pages == Pages::Dirty {
        "keep"
    } else {
        "drop"
    };
    let mut found = None;
    for call in from..from + 300 {
        let case = Case::new();
        let fail = if pages == Pages::Synced { 0 } else { call };
        let ended = !case.host(fail, data, plan, false);
        if pages == Pages::Synced || (ended && failed_log(&case, log_name)) {
            found = Some((case, ended, call));
            break;
        }
    }
    let (case, ended, call) =
        found.expect("a run whose failed sync call is a sync of the named log");
    if ended {
        assert!(
            case.host(0, data, plan, false),
            "the second start runs to its end"
        );
    }
    let image = case.image();
    if unrecorded_link(&case) {
        return call;
    }
    let first = case.check(&image, "log", guard);
    fs::copy(case.dir.join("log"), case.dir.join("after")).expect("copy the log");
    let mut command = Command::new(EXE);
    command
        .args(["order", "host"])
        .arg(&image)
        .arg(case.dir.join("after"))
        .args(["160", "70", "0", "64", "run"]);
    if guard {
        command.env("ORDER_GUARD", "1");
    }
    output(&mut command);
    let after = case.check(&image, "after", guard);
    let whole = |text: &str| text.contains("\tlost=0\ttwice=0\torder=0");
    let brief = |text: &str| {
        let lines: Vec<&str> = text.lines().collect();
        let lost = lines.iter().filter(|line| line.starts_with("LOST")).count();
        format!("{lost} lines LOST; {}", lines.last().copied().unwrap_or(""))
    };
    let steps = case.text("after.check");
    let steps: Vec<&str> = steps.lines().filter(|line| line.starts_with('H')).collect();
    assert!(
        whole(&first),
        "the image a power loss leaves, behind failed call {call}: {}",
        brief(&first)
    );
    assert!(
        whole(&after),
        "appends acknowledged behind the power loss, behind failed call {call}: {}\n{steps:#?}",
        brief(&after)
    );
    call
}

#[test]
fn later_appends_are_taken_in_where_every_sync_passes() {
    behind_a_failed_log_sync(Pages::Synced, false, "spool.db-wal");
}

#[test]
fn later_appends_are_taken_in_where_the_failed_sync_leaves_its_pages_dirty() {
    behind_a_failed_log_sync(Pages::Dirty, false, "spool.db-wal");
}

#[test]
#[ignore = "fails on main at ac1e22d0: the cursor stands past the spool's last position"]
fn later_appends_are_taken_in_where_the_failed_sync_leaves_its_pages_clean() {
    behind_a_failed_log_sync(Pages::Clean, false, "spool.db-wal");
}

#[test]
fn later_appends_are_taken_in_where_the_host_replaces_a_spool_behind_a_cursor() {
    behind_a_failed_log_sync(Pages::Clean, true, "spool.db-wal");
}

#[test]
#[ignore = "fails on main at ac1e22d0: the record store lost events whose deliveries the spool deleted"]
fn deliveries_taken_in_stay_where_the_record_stores_failed_sync_leaves_its_pages_clean() {
    behind_a_failed_log_sync(Pages::Clean, false, "store.db-wal");
}

#[test]
fn deliveries_taken_in_stay_where_the_record_stores_failed_sync_leaves_its_pages_dirty() {
    behind_a_failed_log_sync(Pages::Dirty, false, "store.db-wal");
}

#[test]
#[ignore = "appends 2^20 deliveries of one source: about seven minutes"]
fn a_replacement_at_an_exhausted_source_takes_every_delivery_in() {
    let case = Case::new();
    let plan = ["1048616", "60", "1048536"];
    assert!(case.host(0, "keep", plan, true), "the host runs to its end");
    let log = case.text("log");
    for step in [
        "H\treplacement\t1",
        "H\tmoved\t1",
        "H\tdrained\t0",
        "H\tkernel\t1",
    ] {
        assert!(log.contains(step), "the host's log holds {step:?}");
    }
    let live = case.check(&case.dir.join("world"), "log", false);
    assert!(
        live.contains("SUM\tacked=260\tlost=0\ttwice=0\torder=0"),
        "the live files: {live}"
    );
}
