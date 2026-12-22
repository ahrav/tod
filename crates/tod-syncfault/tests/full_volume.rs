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
    sweep("once", &[3, 12, 30, 70, 200, 500]);
}

#[test]
fn every_delivery_is_read_behind_a_write_that_the_volume_takes_in_part() {
    sweep("fit", &[41, 43, 90, 250, 500]);
}

fn a_refused_first_use_step_keeps_the_log(file: &'static str, step: &str, log_file: &str) {
    for call in [1, 3, 5] {
        let fill = Fill {
            call,
            shape: "once",
            file: Some(file),
        };
        let case = a_second_start_meets(fill);
        let log = case.text("log");
        assert!(
            log.contains(step) && log.contains("code: 13"),
            "the open names its step and the engine's code at refused call {call}: {log}"
        );
        let kept = fs::metadata(case.dir.join("world").join(log_file));
        assert!(
            kept.is_ok_and(|kept| kept.len() > 0),
            "the log keeps its bytes behind refused call {call}"
        );
        every_delivery_is_read(&case, call);
    }
}

#[test]
fn a_first_use_step_that_the_volume_refuses_keeps_the_spools_log() {
    a_refused_first_use_step_keeps_the_log(
        "spool.db",
        "empty the spool's log",
        "spool-0/spool.db-wal",
    );
}

#[test]
fn a_first_use_step_that_the_volume_refuses_keeps_the_record_stores_log() {
    a_refused_first_use_step_keeps_the_log(
        "store.db",
        "empty the store's log",
        "stores/records/store.db-wal",
    );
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

impl Case {
    fn puts(&self, store: &str, count: &str, fill: Option<Fill>) -> bool {
        let mut command = Command::new(EXE);
        for (name, _) in std::env::vars_os() {
            let name = name.to_string_lossy().into_owned();
            if name.starts_with("SYNCFAULT_") || name.starts_with("ORDER_") {
                command.env_remove(name);
            }
        }
        command
            .args(["pass", "puts", store])
            .arg(self.dir.join("world"))
            .arg(self.dir.join("puts"))
            .arg(count)
            .env("LD_PRELOAD", library())
            .env("SYNCFAULT_SHADOW", self.dir.join("shadow"))
            .env("SYNCFAULT_STEP", self.dir.join("step"))
            .env("SYNCFAULT_KERNEL", "skip")
            .env("SYNCFAULT_NAMES", "journal")
            .env("SYNCFAULT_DATA", "drop")
            .env("SYNCFAULT_FAIL", "0")
            .env("SYNCFAULT_NOTE", self.dir.join("puts"));
        if let Some(fill) = fill {
            command
                .env("SYNCFAULT_FULL", fill.call.to_string())
                .env("SYNCFAULT_FULL_SHAPE", fill.shape);
            if let Some(file) = fill.file {
                command.env("SYNCFAULT_FULL_FILE", file);
            }
        }
        command.status().expect("start the puts").success()
    }

    fn present(&self, store: &str, dir: &Path) -> String {
        let mut command = Command::new(EXE);
        command
            .args(["pass", "check", store])
            .arg(dir)
            .arg(self.dir.join("puts"));
        output(&mut command)
    }

    fn behind_the_refused_write(&self) -> String {
        let log = self.text("puts");
        let mut lines = log.lines().skip_while(|line| !line.starts_with("F\t"));
        let refused = lines.next().unwrap_or("no refused write").to_owned();
        let answer = lines.find(|line| !line.starts_with("F\t")).unwrap_or("");
        format!("{refused} => {answer}")
    }
}

fn a_main_file_write_may_be_refused(store: &str, call: usize) -> (Case, bool) {
    let case = Case::new();
    assert!(case.puts(store, "40", None), "the first process puts");
    let fill = Fill {
        call,
        shape: "once",
        file: Some(".db"),
    };
    case.puts(store, "900", Some(fill));
    let refused = case.behind_the_refused_write().starts_with("F\t");
    (case, refused)
}

fn the_call_answers_an_error(store: &str, calls: &[usize]) {
    let mut refused = 0;
    for &call in calls {
        let (case, met) = a_main_file_write_may_be_refused(store, call);
        if !met {
            continue;
        }
        refused += 1;
        let seen = case.behind_the_refused_write();
        assert!(
            !seen.ends_with("\tOK"),
            "a put answered Ok behind refused write {call} of the store's file: {seen}"
        );
    }
    assert!(
        refused > 0,
        "the volume refused no write of the store's file"
    );
}

fn store_file(dir: &Path) -> Option<PathBuf> {
    for entry in fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = store_file(&path) {
                return Some(found);
            }
        } else if entry.file_name() == "store.db" {
            return Some(path);
        }
    }
    None
}

/// The library numbers writes and allocations that end past a tracked file's last 4,096-byte block. For a
/// record store whose page size differs from 4,096 bytes, `every_put_is_read` passes over a `call` that the
/// volume did not reach, and requires that the volume reached one.
fn every_put_is_read(store: &str, calls: &[usize]) {
    let mut refused = 0;
    for &call in calls {
        let (case, met) = a_main_file_write_may_be_refused(store, call);
        if !met {
            let header = store_file(&case.dir.join("world")).and_then(|file| fs::read(file).ok());
            let page = header
                .and_then(|bytes| Some(u16::from_be_bytes([*bytes.get(16)?, *bytes.get(17)?])));
            assert!(
                store == "records" && page.is_some_and(|page| page != 4_096),
                "the volume refused no write at number {call}"
            );
            continue;
        }
        refused += 1;
        let image = case.image();
        let held = case.present(store, &image);
        assert!(
            held.contains("\tabsent=0"),
            "the image a power loss leaves behind refused write {call}: {held}"
        );
        assert!(
            case.puts(store, "20", None),
            "with room back the process behind refused write {call} puts"
        );
        let held = case.present(store, &case.dir.join("world"));
        assert!(
            held.contains("\tabsent=0"),
            "the live files behind refused write {call}: {held}"
        );
    }
    assert!(
        refused > 0,
        "the volume refused no write of the store's file"
    );
}

#[test]
fn the_record_store_answers_a_refused_write_of_its_file_with_an_error() {
    the_call_answers_an_error("records", &[17, 25, 33, 41, 49]);
}

#[test]
fn every_commit_is_read_behind_a_refused_write_of_the_record_stores_file() {
    every_put_is_read("records", &[1, 17, 33]);
}

#[test]
fn the_blob_store_answers_a_refused_write_of_a_compartments_file_with_an_error() {
    the_call_answers_an_error("blobs", &[40, 80, 120, 149]);
}

#[test]
fn the_blob_stores_first_use_step_answers_a_refused_write_with_an_error() {
    the_call_answers_an_error("blobs", &[1, 10, 20]);
}

#[test]
fn every_payload_is_read_behind_a_refused_write_of_a_compartments_file() {
    every_put_is_read("blobs", &[5, 40, 120]);
}

#[test]
fn the_record_stores_first_use_step_answers_a_refused_write_with_an_error() {
    the_call_answers_an_error("records", &[1, 8, 16]);
}

impl Case {
    fn set_up(&self, fill: Option<Fill>) -> String {
        let mut command = Command::new(EXE);
        for (name, _) in std::env::vars_os() {
            let name = name.to_string_lossy().into_owned();
            if name.starts_with("SYNCFAULT_") || name.starts_with("ORDER_") {
                command.env_remove(name);
            }
        }
        command
            .arg("setup")
            .arg(self.dir.join("world"))
            .env("LD_PRELOAD", library())
            .env("SYNCFAULT_SHADOW", self.dir.join("shadow"))
            .env("SYNCFAULT_STEP", self.dir.join("step"))
            .env("SYNCFAULT_KERNEL", "skip")
            .env("SYNCFAULT_NAMES", "journal")
            .env("SYNCFAULT_DATA", "drop")
            .env("SYNCFAULT_FAIL", "0")
            .env("SYNCFAULT_NOTE", self.dir.join("refused"));
        if let Some(fill) = fill {
            command
                .env("SYNCFAULT_FULL", fill.call.to_string())
                .env("SYNCFAULT_FULL_SHAPE", fill.shape);
        }
        let output = command.output().expect("start the set-up");
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    fn leftovers(&self) -> usize {
        let entries = fs::read_dir(self.dir.join("world/var/tod"));
        let names = entries.into_iter().flatten().flatten();
        names
            .filter(|entry| entry.file_name().to_string_lossy().starts_with("setup-"))
            .count()
    }
}

#[test]
fn the_services_set_up_completes_with_room_behind_a_set_up_that_the_volume_refused() {
    let mut refused = 0;
    for call in 1..400 {
        let case = Case::new();
        let fill = Fill {
            call,
            shape: "rest",
            file: None,
        };
        let first = case.set_up(Some(fill));
        if case.text("refused").is_empty() {
            assert_eq!(first, "SETUP\tOK", "a set-up that met no refusal");
            break;
        }
        refused += 1;
        assert!(
            first.starts_with("SETUP\tERR"),
            "the set-up behind refused call {call}: {first}"
        );
        assert!(
            case.leftovers() <= 1,
            "the leftovers behind refused call {call}"
        );
        let second = case.set_up(None);
        assert_eq!(
            second, "SETUP\tOK",
            "the set-up with room behind refused call {call}"
        );
    }
    assert!(refused > 0, "no set-up met the full volume");
}

#[test]
fn eight_set_ups_that_the_volume_refused_strand_the_root() {
    let case = Case::new();
    let fill = Fill {
        call: 20,
        shape: "rest",
        file: None,
    };
    for round in 1..=7 {
        let answer = case.set_up(Some(fill));
        assert!(answer.starts_with("SETUP\tERR"), "set-up {round}: {answer}");
        assert_eq!(
            case.leftovers(),
            round,
            "the leftovers behind set-up {round}"
        );
    }
    let spare = Case::new();
    for _ in 1..=7 {
        spare.set_up(Some(fill));
    }
    assert_eq!(
        spare.set_up(None),
        "SETUP\tOK",
        "room behind seven refusals"
    );
    let eighth = case.set_up(Some(fill));
    assert!(eighth.starts_with("SETUP\tERR"), "set-up 8: {eighth}");
    assert_eq!(case.leftovers(), 8, "the leftovers behind set-up 8");
    let stranded = case.set_up(None);
    assert_eq!(stranded, "SETUP\tERR\tstores", "room behind eight refusals");
}
