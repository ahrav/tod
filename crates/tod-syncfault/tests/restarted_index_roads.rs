//! Each case pairs a restarted index header with a log that retains its old header and frames.
//! The holder process stays alive while a second process opens the store.

use std::fs;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

const EXE: &str = env!("CARGO_BIN_EXE_tod-syncfault");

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

fn wait_for(path: &Path, what: &str) {
    let began = Instant::now();
    while !path.exists() {
        assert!(began.elapsed() < Duration::from_secs(60), "{what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Road {
    Truncation,
    Cut,
    Write,
    SyncAndDrop,
}

struct World {
    dir: PathBuf,
    store: &'static str,
    holder: Child,
}

impl World {
    fn under_the_library(dir: &Path) -> Command {
        let mut command = Command::new(EXE);
        for (name, _) in std::env::vars_os() {
            let name = name.to_string_lossy().into_owned();
            if name.starts_with("SYNCFAULT_") || name.starts_with("PASS_") {
                command.env_remove(name);
            }
        }
        command
            .env("LD_PRELOAD", library())
            .env("SYNCFAULT_SHADOW", dir.join("shadow"))
            .env("SYNCFAULT_STEP", dir.join("step"))
            .env("SYNCFAULT_KERNEL", "skip")
            .env("SYNCFAULT_NAMES", "journal")
            .env("SYNCFAULT_DATA", "drop")
            .env("SYNCFAULT_FAIL", "0")
            .env("PASS_ON", "3");
        command
    }

    fn puts(&self, base: &str, count: &str) -> Command {
        let mut command = Self::under_the_library(&self.dir);
        command
            .env("PASS_BASE", base)
            .args(["pass", "puts", self.store])
            .arg(self.dir.join("world"))
            .arg(self.dir.join("log"))
            .arg(count);
        command
    }

    fn new(name: &str, store: &'static str) -> Self {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        let _ = fs::remove_dir_all(&dir);
        output(Command::new(EXE).arg("scratch").arg(&dir));
        let gate = dir.join("gate");
        let mut world = Self {
            holder: Command::new("true").spawn().expect("start a placeholder"),
            dir,
            store,
        };
        output(&mut world.puts("0", "30"));
        let _ = world.holder.wait();
        world.holder = world
            .puts("1000", "2")
            .env("PASS_WAIT", &gate)
            .env("PASS_LINGER", world.dir.join("hold"))
            .spawn()
            .expect("start the holder");
        wait_for(
            &world.dir.join("gate.reached"),
            "the holder waits after its first put",
        );
        world
    }

    fn log(&self) -> PathBuf {
        let mut left = vec![self.dir.join("world")];
        while let Some(at) = left.pop() {
            for entry in fs::read_dir(&at).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    left.push(path);
                } else if path.to_string_lossy().ends_with("-wal") {
                    return path;
                }
            }
        }
        panic!("the world holds a log");
    }

    fn judged(&self) -> String {
        let log = self.log();
        let text = log.to_string_lossy();
        let index = format!("{}-shm", text.strip_suffix("-wal").expect("a log's name"));
        let mut command = Command::new(EXE);
        output(command.arg("frames").arg(&log).arg(index)).replace('\t', " ")
    }

    fn second(&self) -> Command {
        let mut command = Self::under_the_library(&self.dir);
        command
            .env("SYNCFAULT_EVENTS", "1")
            .env("PASS_BASE", "2000")
            .arg("pass");
        let (world, log) = (self.dir.join("world"), self.dir.join("log"));
        match self.store {
            "records" => command
                .env("PASS_COMMIT", "1")
                .env("PASS_LARGE", "6")
                .arg("spill")
                .arg(world)
                .arg(log)
                .args(["0", "3"]),
            "blobs" => command
                .env("PASS_COMMIT", "1")
                .arg("batch")
                .arg(world)
                .arg(log)
                .args(["0", "3"]),
            _ => command
                .env("PASS_BODY", "1000000")
                .args(["puts", "spool"])
                .arg(world)
                .arg(self.dir.join("large"))
                .arg("8"),
        };
        command
    }

    fn events(&self) -> Vec<Vec<String>> {
        let text = fs::read_to_string(self.dir.join("shadow/events.log")).unwrap_or_default();
        let fields = |line: &str| line.split('\t').map(str::to_owned).collect();
        text.lines().map(fields).collect()
    }

    fn last_main_sync(&self) -> String {
        let text = fs::read_to_string(self.dir.join("shadow/sync.log")).unwrap_or_default();
        let lines: Vec<Vec<&str>> = text
            .lines()
            .map(|line| line.split('\t').collect())
            .collect();
        let start = lines.iter().rposition(|line| line[0] == "1");
        let own = &lines[start.expect("the second process's first sync")..];
        let main = own
            .iter()
            .rfind(|line| line[2] == "file" && !line[3].ends_with("-wal"));
        main.expect("a sync of the main file")[0].to_owned()
    }

    fn drop_the_logs_pages(&self) {
        let image = self.dir.join("image");
        let mut command = Command::new(EXE);
        output(command.args(["image", "synced"]).arg(&self.dir).arg(&image));
        let live = self.log();
        let held = live.strip_prefix(self.dir.join("world"));
        let held = held.expect("a path under the world");
        let mut device = fs::read(image.join(held)).unwrap_or_default();
        let length = fs::metadata(&live).expect("read the log's length").len();
        device.resize(usize::try_from(length).expect("a log's length"), 0);
        let file = fs::OpenOptions::new().write(true).open(&live);
        let file = file.expect("open the live log");
        file.write_all_at(&device, 0).expect("write the log");
    }

    fn acknowledged(&self, put: &str) -> bool {
        let text = fs::read_to_string(self.dir.join("log")).unwrap_or_default();
        text.lines().any(|line| line == format!("C\t{put}\tOK"))
    }

    fn check(&self, log: &str, body: Option<&str>) -> String {
        let mut command = Command::new(EXE);
        command
            .args(["pass", "check", self.store])
            .arg(self.dir.join("world"))
            .arg(self.dir.join(log));
        if let Some(body) = body {
            command.env("PASS_BODY", body);
        }
        let output = command.output().expect("start the check");
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        text.lines().next().unwrap_or_default().to_owned()
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = self.holder.kill();
        let _ = self.holder.wait();
    }
}

fn faulted(world: &World, road: Road) -> Command {
    if road == Road::Truncation {
        let mut start = world.puts("2000", "5");
        start.env("SYNCFAULT_EVENTS", "1");
        start
    } else {
        world.second()
    }
}

fn fault(probe: &World, road: Road) -> (&'static str, String) {
    let events = probe.events();
    let on_the_log = |kind: &str, count: &str| -> Vec<String> {
        let found = events.iter().filter(|event| {
            event[2] == kind && event[3].ends_with("-wal") && event[4] == "0" && event[5] == count
        });
        found.map(|event| event[1].clone()).collect()
    };
    let header = || {
        let writes = on_the_log("pwrite", "32");
        writes.last().expect("a write of the log's header").clone()
    };
    match road {
        Road::Truncation => {
            let truncations = on_the_log("ftruncate", "0");
            let first = truncations.first().expect("a truncation of the log");
            ("SYNCFAULT_FAIL_EVENT", first.clone())
        }
        Road::Cut => ("SYNCFAULT_CUT_EVENT", header()),
        Road::Write => ("SYNCFAULT_FAIL_EVENT", header()),
        Road::SyncAndDrop => ("SYNCFAULT_FAIL", probe.last_main_sync()),
    }
}

fn every_put_is_read(name: &str, store: &'static str, road: Road) {
    let mut probe = World::new(&format!("{name}-probe"), store);
    output(&mut faulted(&probe, road));
    let (key, value) = fault(&probe, road);
    fs::write(probe.dir.join("gate"), b"").expect("release the probe's holder");
    fs::write(probe.dir.join("hold"), b"").expect("release the probe's holder");
    let ended = probe.holder.wait().expect("wait for the probe's holder");
    assert!(ended.success(), "the probe's holder ended with {ended}");

    let mut world = World::new(name, store);
    let mut second = faulted(&world, road);
    second.env(key, &value);
    if road == Road::SyncAndDrop {
        second.env("SYNCFAULT_FAIL_FILE", "-wal");
    }
    let ended = second.status().expect("start the second process");
    assert_eq!(
        ended.success(),
        road == Road::Cut,
        "the second process meets {key}={value}: {ended}"
    );
    if road == Road::SyncAndDrop {
        world.drop_the_logs_pages();
    }
    let judged = world.judged();
    assert!(
        judged.contains("INDEX frames=0 ")
            && judged.contains("JUDGE chain=holds sum=differs salts=differ"),
        "the index header admits 0 frames under other salts than the log's header: {judged}"
    );

    output(&mut world.puts("3000", "5"));
    fs::write(world.dir.join("gate"), b"").expect("release the holder's second put");
    wait_for(
        &world.dir.join("hold.reached"),
        "the holder puts a second time",
    );
    assert!(
        world.acknowledged("1001"),
        "the holder's second put is acknowledged"
    );
    fs::write(world.dir.join("hold"), b"").expect("release the holder");
    let ended = world.holder.wait().expect("wait for the holder");
    assert!(ended.success(), "the holder ended with {ended}");
    output(&mut world.puts("4000", "5"));

    let read = world.check("log", None);
    assert!(
        read.starts_with("SUM\t") && read.ends_with("\tabsent=0"),
        "{read}"
    );
    if world.dir.join("large").exists() {
        let read = world.check("large", Some("1000000"));
        assert!(
            read.starts_with("SUM\t") && read.ends_with("\tabsent=0"),
            "the second process's appends: {read}"
        );
    }
}

#[test]
fn record_store_opens_beside_a_holder_where_a_first_use_truncation_failed() {
    every_put_is_read("roads-records-truncation", "records", Road::Truncation);
}

#[test]
fn blob_store_opens_beside_a_holder_where_a_first_use_truncation_failed() {
    every_put_is_read("roads-blobs-truncation", "blobs", Road::Truncation);
}

#[test]
fn record_store_opens_beside_a_holder_where_a_writer_ended_ahead_of_the_restarted_logs_header() {
    every_put_is_read("roads-records-cut", "records", Road::Cut);
}

#[test]
fn blob_store_opens_beside_a_holder_where_a_writer_ended_ahead_of_the_restarted_logs_header() {
    every_put_is_read("roads-blobs-cut", "blobs", Road::Cut);
}

#[test]
fn spool_opens_beside_a_holder_where_a_writer_ended_ahead_of_the_restarted_logs_header() {
    every_put_is_read("roads-spool-cut", "spool", Road::Cut);
}

#[test]
fn record_store_opens_beside_a_holder_where_the_write_of_the_restarted_logs_header_failed() {
    every_put_is_read("roads-records-write", "records", Road::Write);
}

#[test]
fn blob_store_opens_beside_a_holder_where_the_write_of_the_restarted_logs_header_failed() {
    every_put_is_read("roads-blobs-write", "blobs", Road::Write);
}

#[test]
fn spool_opens_beside_a_holder_where_the_write_of_the_restarted_logs_header_failed() {
    every_put_is_read("roads-spool-write", "spool", Road::Write);
}

#[test]
fn record_store_opens_beside_a_holder_where_the_restarted_logs_header_never_reached_the_device() {
    every_put_is_read("roads-records-sync", "records", Road::SyncAndDrop);
}

#[test]
fn blob_store_opens_beside_a_holder_where_the_restarted_logs_header_never_reached_the_device() {
    every_put_is_read("roads-blobs-sync", "blobs", Road::SyncAndDrop);
}

#[test]
fn spool_opens_beside_a_holder_where_the_restarted_logs_header_never_reached_the_device() {
    every_put_is_read("roads-spool-sync", "spool", Road::SyncAndDrop);
}
