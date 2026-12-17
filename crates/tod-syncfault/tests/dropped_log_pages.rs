//! The harness models clean WAL page eviction during store startup by restoring WAL bytes from the synced
//! image.

use std::fs;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const EXE: &str = env!("CARGO_BIN_EXE_tod-syncfault");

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

fn logs(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            logs(&path, found);
        } else if path.to_string_lossy().ends_with("-wal") {
            found.push(path);
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Window {
    Step,
    Reads,
}

impl Case {
    fn new() -> Self {
        let number = NEXT.fetch_add(1, Ordering::SeqCst);
        let name = format!("tod-dropped-log-{}-{number}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        output(Command::new(EXE).arg("scratch").arg(&dir));
        Self { dir }
    }

    fn puts(&self, store: &str, count: &str) -> Command {
        let mut command = Command::new(EXE);
        for (name, _) in std::env::vars_os() {
            let name = name.to_string_lossy().into_owned();
            if name.starts_with("SYNCFAULT_") || name.starts_with("PASS_") {
                command.env_remove(name);
            }
        }
        command
            .args(["pass", "puts", store])
            .arg(self.dir.join("world"))
            .arg(self.dir.join("log"))
            .arg(count)
            .env("LD_PRELOAD", library())
            .env("SYNCFAULT_SHADOW", self.dir.join("shadow"))
            .env("SYNCFAULT_STEP", self.dir.join("step"))
            .env("SYNCFAULT_KERNEL", "skip")
            .env("SYNCFAULT_NAMES", "journal")
            .env("SYNCFAULT_DATA", "drop")
            .env("SYNCFAULT_FAIL", "0");
        command
    }

    fn restore_the_logs_from_the_synced_image(&self) {
        let image = self.dir.join("image");
        let mut command = Command::new(EXE);
        output(command.args(["image", "synced"]).arg(&self.dir).arg(&image));
        let world = self.dir.join("world");
        let mut found = Vec::new();
        logs(&world, &mut found);
        assert!(!found.is_empty(), "the world holds a log");
        for live in found {
            let held = live.strip_prefix(&world).expect("a path under the world");
            let mut device = fs::read(image.join(held)).unwrap_or_default();
            let length = fs::metadata(&live).expect("read the log's length").len();
            device.resize(usize::try_from(length).expect("a log's length"), 0);
            let file = fs::OpenOptions::new().write(true).open(&live);
            let file = file.expect("open the live log");
            file.write_all_at(&device, 0).expect("write the log");
        }
    }

    fn check(&self, store: &str) -> String {
        let mut command = Command::new(EXE);
        command
            .args(["pass", "check", store])
            .arg(self.dir.join("world"))
            .arg(self.dir.join("log"));
        let output = command.output().expect("start the check");
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        text.lines().next().unwrap_or_default().to_owned()
    }
}

impl Drop for Case {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }
}

fn wait_for(path: &Path, what: &str) {
    let began = Instant::now();
    while !path.exists() {
        assert!(began.elapsed() < Duration::from_secs(60), "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn behind_a_later_start(store: &str, fail: &str, window: Window, evict: bool) -> String {
    let case = Case::new();
    let suffix = if store == "records" {
        "store.db-wal"
    } else {
        ".db-wal"
    };
    let started = case.puts(store, "30").status().expect("start the set-up");
    assert!(started.success(), "the set-up start puts 30 times");
    let faulted = case
        .puts(store, "40")
        .env("SYNCFAULT_FAIL", fail)
        .env("SYNCFAULT_FAIL_FILE", suffix)
        .status()
        .expect("start the faulted process");
    assert!(!faulted.success(), "a put of the faulted process fails");
    let shadow = case.dir.join("shadow");
    let peek = case.dir.join("peek");
    let mut later = case.puts(store, "20");
    later.env("PASS_ON", "3");
    let reached = match window {
        Window::Step => {
            fs::write(shadow.join("hold.arm"), "any copy").expect("arm the gate");
            shadow.join("hold.reached")
        }
        Window::Reads => {
            later.env("PASS_PEEK", &peek);
            case.dir.join("peek.reached")
        }
    };
    let mut child = later.spawn().expect("start the later process");
    wait_for(&reached, "the later start reaches its stop");
    if evict {
        case.restore_the_logs_from_the_synced_image();
    }
    let release = match window {
        Window::Step => shadow.join("hold.release"),
        Window::Reads => peek,
    };
    fs::write(release, "").expect("release the later start");
    child.wait().expect("wait for the later process");
    case.check(store)
}

fn reads_every_put(sum: &str) {
    assert!(
        sum.starts_with("SUM\t") && sum.ends_with("\tabsent=0"),
        "the live files, with no power loss: {sum}"
    );
}

#[test]
fn record_store_reads_every_commit_behind_a_stop_inside_its_first_use_step() {
    reads_every_put(&behind_a_later_start("records", "16", Window::Step, false));
}

#[test]
#[ignore = "fails on main at fd20ce3c: the first-use step copies frames that the device never held"]
fn record_store_reads_every_commit_where_the_logs_pages_leave_inside_its_first_use_step() {
    reads_every_put(&behind_a_later_start("records", "16", Window::Step, true));
}

#[test]
fn blob_store_reads_every_payload_behind_a_stop_inside_its_first_use_step() {
    reads_every_put(&behind_a_later_start("blobs", "7", Window::Step, false));
}

#[test]
#[ignore = "fails on main at fd20ce3c: the first-use step copies frames that the device never held"]
fn blob_store_reads_every_payload_where_the_logs_pages_leave_inside_its_first_use_step() {
    reads_every_put(&behind_a_later_start("blobs", "7", Window::Step, true));
}

#[test]
fn blob_store_reads_every_payload_behind_a_handle_that_reads_ahead_of_its_first_put() {
    reads_every_put(&behind_a_later_start("blobs", "7", Window::Reads, false));
}

#[test]
#[ignore = "fails on main at fd20ce3c: the first-use step copies frames that the device never held"]
fn blob_store_reads_every_payload_where_the_logs_pages_leave_between_a_read_and_the_first_put() {
    reads_every_put(&behind_a_later_start("blobs", "7", Window::Reads, true));
}
