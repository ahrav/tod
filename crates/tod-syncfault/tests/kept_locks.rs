//! A workload process running under the preloaded library retains the engine's shared lock on the store's
//! main file after a successful sync of that file.

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;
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

fn puts(dir: &Path, store: &str, base: &str, count: &str) -> Command {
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
        .args(["pass", "puts", store])
        .arg(dir.join("world"))
        .arg(dir.join("log"))
        .arg(count);
    command
}

fn main_file(dir: &Path) -> PathBuf {
    let mut left = vec![dir.to_path_buf()];
    while let Some(at) = left.pop() {
        for entry in fs::read_dir(&at).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                left.push(path);
            } else if path.extension().is_some_and(|ext| ext == "db") {
                return path;
            }
        }
    }
    panic!("the world holds a main file");
}

fn synced(dir: &Path, name: &str) -> usize {
    let text = fs::read_to_string(dir.join("shadow/sync.log")).unwrap_or_default();
    let passed = text.lines().filter(|line| {
        let fields: Vec<&str> = line.split('\t').collect();
        matches!(fields.as_slice(), [_, _, "file", file, _, "ok"] if *file == name)
    });
    passed.count()
}

fn read_locks(holder: u32, inode: u64) -> Vec<String> {
    let table = fs::read_to_string("/proc/locks").expect("read the kernel's lock table");
    let suffix = format!(":{inode}");
    let held = table.lines().filter_map(|line| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        match fields.as_slice() {
            [_, "POSIX", "ADVISORY", "READ", pid, file, range @ ..]
                if pid.parse() == Ok(holder) && file.ends_with(&suffix) =>
            {
                Some(range.join(" "))
            }
            _ => None,
        }
    });
    let mut ranges: Vec<String> = held.collect();
    ranges.sort();
    ranges.dedup();
    ranges
}

fn holder_keeps_its_shared_lock(store: &str) {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("kept-locks-{store}"));
    let _ = fs::remove_dir_all(&dir);
    let made = Command::new(EXE).arg("scratch").arg(&dir).status();
    assert!(
        made.is_ok_and(|status| status.success()),
        "the scratch root"
    );
    let started = puts(&dir, store, "0", "30").status();
    assert!(
        started.is_ok_and(|status| status.success()),
        "the set-up start puts 30 times"
    );
    let main = main_file(&dir.join("world"));
    let name = main.file_name().expect("a file name").to_string_lossy();
    let before = synced(&dir, &name);
    let gate = dir.join("hold");
    let mut holder = puts(&dir, store, "1000", "1")
        .env("PASS_LINGER", &gate)
        .spawn()
        .expect("start the holder");
    let reached = gate.with_extension("reached");
    let began = Instant::now();
    while !reached.exists() {
        assert!(
            began.elapsed() < Duration::from_secs(30),
            "the holder stands behind its put"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let passed = synced(&dir, &name) - before;
    let inode = fs::metadata(&main).expect("the main file").ino();
    // A single `/proc/locks` read can list zero or multiple entries for the holder's main file.
    let mut held = Vec::new();
    for _ in 0..20 {
        held = read_locks(holder.id(), inode);
        if !held.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    fs::write(&gate, b"").expect("release the holder");
    let ended = holder.wait().expect("wait for the holder");
    assert!(ended.success(), "the holder ended with {ended}");
    assert!(
        passed > 0,
        "the holder's first-use step synced the main file"
    );
    assert_eq!(
        held.len(),
        1,
        "the byte ranges of {name} that the holder read-locks in the kernel's lock table, behind {passed} passed syncs: {held:?}"
    );
}

#[test]
fn a_record_store_holder_keeps_its_shared_lock_behind_a_sync_of_the_main_file() {
    holder_keeps_its_shared_lock("records");
}

#[test]
fn a_blob_store_holder_keeps_its_shared_lock_behind_a_sync_of_the_main_file() {
    holder_keeps_its_shared_lock("blobs");
}

#[test]
fn a_spool_holder_keeps_its_shared_lock_behind_a_sync_of_the_main_file() {
    holder_keeps_its_shared_lock("spool");
}
