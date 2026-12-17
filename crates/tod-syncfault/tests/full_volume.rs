//! The library models a full volume shared by the spool and both stores.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

const EXE: &str = env!("CARGO_BIN_EXE_tod-syncfault");
const WHOLE: &str = "\tlost=0\ttwice=0\torder=0\tpayload=0";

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

#[derive(Clone, Copy)]
struct Fill {
    call: usize,
    shape: &'static str,
    file: Option<&'static str>,
}

impl Case {
    fn new() -> Self {
        let number = NEXT.fetch_add(1, Ordering::SeqCst);
        let name = format!("tod-full-volume-{}-{number}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        output(Command::new(EXE).arg("scratch").arg(&dir));
        Self { dir }
    }

    fn text(&self, name: &str) -> String {
        fs::read_to_string(self.dir.join(name)).unwrap_or_default()
    }

    fn host(&self, plan: [&str; 2], fill: Option<Fill>, close: bool) -> bool {
        let mut command = Command::new(EXE);
        for (name, _) in std::env::vars_os() {
            let name = name.to_string_lossy().into_owned();
            if name.starts_with("SYNCFAULT_") || name.starts_with("ORDER_") {
                command.env_remove(name);
            }
        }
        command
            .args(["order", "host"])
            .arg(self.dir.join("world"))
            .arg(self.dir.join("log"))
            .args(plan)
            .args(["0", "64", "run"])
            .env("LD_PRELOAD", library())
            .env("SYNCFAULT_SHADOW", self.dir.join("shadow"))
            .env("SYNCFAULT_STEP", self.dir.join("step"))
            .env("SYNCFAULT_KERNEL", "skip")
            .env("SYNCFAULT_NAMES", "journal")
            .env("SYNCFAULT_DATA", "drop")
            .env("SYNCFAULT_FAIL", "0")
            .env("SYNCFAULT_NOTE", self.dir.join("log"))
            .env("ORDER_TRACE", "1")
            .env("ORDER_OPEN", "1");
        if let Some(fill) = fill {
            command
                .env("SYNCFAULT_FULL", fill.call.to_string())
                .env("SYNCFAULT_FULL_SHAPE", fill.shape);
            if let Some(file) = fill.file {
                command.env("SYNCFAULT_FULL_FILE", file);
            }
        }
        if !close {
            command.env("ORDER_NO_CLOSE", "1");
        }
        command.status().expect("start the host").success()
    }

    fn image(&self) -> PathBuf {
        let image = self.dir.join("image");
        let _ = fs::remove_dir_all(&image);
        let mut command = Command::new(EXE);
        output(command.args(["image", "synced"]).arg(&self.dir).arg(&image));
        image
    }

    fn check(&self, dir: &Path) -> String {
        let mut command = Command::new(EXE);
        command
            .args(["order", "check"])
            .arg(dir)
            .arg(self.dir.join("log"));
        output(&mut command)
    }

    fn refused(&self) -> Vec<String> {
        let log = self.text("log");
        let refused = log.lines().filter(|line| line.starts_with("F\t"));
        refused.map(str::to_owned).collect()
    }
}

impl Drop for Case {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }
}

fn whole(case: &Case, dir: &Path, what: &str) {
    let sum = case.check(dir);
    assert!(sum.contains(WHOLE), "{what}: {sum}");
}

fn a_second_start_meets(fill: Fill) -> Case {
    let case = Case::new();
    assert!(
        case.host(["60", "20"], None, false),
        "the first start runs to its end"
    );
    case.host(["120", "40"], Some(fill), true);
    assert!(
        !case.refused().is_empty(),
        "the volume refused no call at number {}",
        fill.call
    );
    case
}

fn every_delivery_is_read(case: &Case, call: usize) {
    let image = case.image();
    whole(
        case,
        &image,
        &format!("the image a power loss leaves behind refused call {call}"),
    );
    assert!(
        case.host(["120", "40"], None, true),
        "with room back the start behind refused call {call} runs to its end"
    );
    whole(
        case,
        &case.dir.join("world"),
        &format!("the live files behind refused call {call}"),
    );
    let acked = case
        .text("log")
        .lines()
        .filter(|line| line.starts_with("A\t"))
        .count();
    assert_eq!(
        acked, 240,
        "the appends acknowledged behind refused call {call}"
    );
}

fn sweep(shape: &'static str, calls: &[usize]) {
    for &call in calls {
        let fill = Fill {
            call,
            shape,
            file: None,
        };
        let case = a_second_start_meets(fill);
        every_delivery_is_read(&case, call);
    }
}

#[test]
fn every_delivery_is_read_behind_a_start_on_a_volume_that_stays_full() {
    sweep("rest", &[1, 8, 16, 23, 40, 150, 450]);
}

#[test]
fn every_delivery_is_read_behind_one_refused_write() {
    sweep("once", &[3, 12, 30, 70, 200, 600]);
}

#[test]
fn every_delivery_is_read_behind_a_write_that_the_volume_takes_in_part() {
    sweep("fit", &[41, 43, 90, 250, 500]);
}

#[test]
fn a_first_use_step_that_the_volume_refuses_keeps_the_spools_log() {
    for call in [1, 3, 5] {
        let fill = Fill {
            call,
            shape: "once",
            file: Some("spool.db"),
        };
        let case = a_second_start_meets(fill);
        let log = case.text("log");
        assert!(
            log.contains("empty the spool's log") && log.contains("code: 13"),
            "the open names its step and the engine's code at refused call {call}: {log}"
        );
        let kept = fs::metadata(case.dir.join("world/spool-0/spool.db-wal"));
        assert!(
            kept.is_ok_and(|kept| kept.len() > 0),
            "the spool's log keeps its bytes behind refused call {call}"
        );
        every_delivery_is_read(&case, call);
    }
}

#[test]
fn a_create_that_the_volume_refuses_leaves_a_root_that_no_start_admits() {
    let mut refused = 0;
    for call in 1..200 {
        let case = Case::new();
        let fill = Fill {
            call,
            shape: "once",
            file: None,
        };
        assert!(
            !case.host(["4", "2"], Some(fill), true),
            "the start ends at refused call {call}"
        );
        if case.text("log").contains("H\tparts") {
            break;
        }
        refused += 1;
        assert!(
            !case.host(["4", "2"], None, true),
            "with room back a start admits what the create left at refused call {call}"
        );
        let log = case.text("log");
        assert!(
            !log.contains("H\tparts"),
            "a start opened a part behind the create that call {call} ended: {log}"
        );
    }
    assert!(refused > 0, "no create met the full volume");
}
