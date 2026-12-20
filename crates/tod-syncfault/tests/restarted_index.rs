//! The case holds a record store whose index header a start restarted and whose log that start did not
//! truncate, beside a live holder: the index header's count is 0 under new salts, and the log file keeps
//! its old header and one frame. A start beside the holder opens and every acknowledged put is read.

use std::fs;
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

/// `puts` builds one start of `count` puts under the library, numbered from `base`.
fn puts(dir: &Path, base: &str, count: &str) -> Command {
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
        .env("SYNCFAULT_FAIL", "0")
        .env("PASS_BASE", base)
        .args(["pass", "puts", "records"])
        .arg(dir.join("world"))
        .arg(dir.join("log"))
        .arg(count);
    command
}

struct World {
    dir: PathBuf,
    holder: Child,
}

impl World {
    /// `new` runs a set-up start of 30 puts and leaves a holder open behind one more put.
    fn new(name: &str) -> Self {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        let _ = fs::remove_dir_all(&dir);
        output(Command::new(EXE).arg("scratch").arg(&dir));
        output(&mut puts(&dir, "0", "30"));
        let gate = dir.join("hold");
        let holder = puts(&dir, "1000", "1")
            .env("PASS_LINGER", &gate)
            .spawn()
            .expect("start the holder");
        let world = Self { dir, holder };
        let reached = gate.with_extension("reached");
        let started = Instant::now();
        while !reached.exists() {
            assert!(
                started.elapsed() < Duration::from_secs(30),
                "the holder stands behind its put"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        world
    }

    fn events(&self) -> String {
        fs::read_to_string(self.dir.join("shadow/events.log")).unwrap_or_default()
    }

    fn frames(&self) -> String {
        let store = self.dir.join("world/records");
        let mut command = Command::new(EXE);
        command
            .arg("frames")
            .arg(store.join("store.db-wal"))
            .arg(store.join("store.db-shm"));
        output(&mut command).replace("\t", " ")
    }

    fn release(&mut self) {
        fs::write(self.dir.join("hold"), b"").expect("release the holder");
        let ended = self.holder.wait().expect("wait for the holder");
        assert!(ended.success(), "the holder ended with {ended}");
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = self.holder.kill();
        let _ = self.holder.wait();
    }
}

/// The number of the start's event that truncates the log to 0 bytes.
fn truncation(events: &str) -> usize {
    let numbers =
        events.lines().filter_map(
            |line| match line.split('\t').collect::<Vec<_>>().as_slice() {
                [_, number, "ftruncate", "store.db-wal", "0", ..] => number.parse().ok(),
                _ => None,
            },
        );
    let mut numbers = numbers;
    numbers
        .next()
        .expect("the start truncates the log inside its first-use step")
}

/// A match means the log holds a frame, the chain covers every frame and the last frame is a commit.
fn ends_at_a_commit(judged: &str) -> bool {
    let Some(end) = judged.lines().find(|line| line.starts_with("END ")) else {
        return false;
    };
    let counts: Vec<u64> = end
        .split(' ')
        .filter_map(|field| field.split_once('=')?.1.parse().ok())
        .collect();
    matches!(counts.as_slice(), [frames, chain, commit] if *frames >= 1 && chain == frames && commit == frames)
}

#[test]
fn a_start_opens_beside_a_holder_where_the_index_header_was_restarted_over_the_old_log() {
    let mut probe = World::new("restarted-index-probe");
    output(puts(&probe.dir, "2000", "5").env("SYNCFAULT_EVENTS", "1"));
    let event = truncation(&probe.events());
    probe.release();

    let mut world = World::new("restarted-index");
    output(
        puts(&world.dir, "2000", "5")
            .env("SYNCFAULT_EVENTS", "1")
            .env("SYNCFAULT_CUT_EVENT", event.to_string()),
    );
    let events = world.events();
    let cut: Vec<&str> = events
        .lines()
        .find(|line| line.ends_with("\tCUT"))
        .expect("the start's cut record")
        .split('\t')
        .collect();
    assert!(
        matches!(cut.as_slice(), [_, number, "ftruncate", "store.db-wal", "0", ..] if number.parse() == Ok(event)),
        "the start ended ahead of the truncation of the log: {cut:?}"
    );
    let judged = world.frames();
    assert!(
        ends_at_a_commit(&judged) && judged.contains("INDEX frames=0 "),
        "the log keeps its frames to a commit and the index header admits none: {judged}"
    );
    assert!(
        judged.contains("JUDGE chain=holds sum=differs salts=differ"),
        "the index header holds other salts than the log's header: {judged}"
    );

    output(&mut puts(&world.dir, "3000", "5"));
    world.release();
    output(&mut puts(&world.dir, "4000", "5"));
    let mut check = Command::new(EXE);
    check
        .args(["pass", "check", "records"])
        .arg(world.dir.join("world"))
        .arg(world.dir.join("log"));
    let read = output(&mut check);
    assert!(read.contains("SUM\tacked=41\tabsent=0"), "{read}");
}
