//! A holder stops inside a commit while it holds the write lock, and a second process starts.
//! The second process opens the store after the holder's commit ends. The test verifies that every
//! acknowledged put remains readable.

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

fn wait_for(path: &Path, what: &str) {
    let began = Instant::now();
    while !path.exists() {
        assert!(began.elapsed() < Duration::from_secs(60), "{what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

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

fn puts(dir: &Path, store: &str, base: &str, count: &str) -> Command {
    let mut command = under_the_library(dir);
    command
        .env("PASS_BASE", base)
        .args(["pass", "puts", store])
        .arg(dir.join("world"))
        .arg(dir.join("log"))
        .arg(count);
    command
}

#[derive(Clone, Copy, PartialEq)]
enum Commit {
    Passes,
    FailsItsSync,
    EndsByAKill,
}

fn lines(dir: &Path) -> Vec<String> {
    let text = fs::read_to_string(dir.join("log")).unwrap_or_default();
    text.lines().map(str::to_owned).collect()
}

/// `Reaped` kills its process when a failed assertion unwinds the case, so a process stopped at the gate
/// cannot take the release of a later run in the same directory.
struct Reaped(Child);

impl Reaped {
    fn wait(&mut self) -> std::io::Result<std::process::ExitStatus> {
        self.0.wait()
    }
}

impl Drop for Reaped {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn started(mut command: Command, what: &str) -> Reaped {
    let child = command
        .spawn()
        .unwrap_or_else(|error| panic!("{what}: {error}"));
    Reaped(child)
}

fn every_put_is_read(name: &str, store: &str, commit: Commit) {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&dir);
    let made = Command::new(EXE).arg("scratch").arg(&dir).status();
    assert!(
        made.is_ok_and(|status| status.success()),
        "the scratch root"
    );
    let set_up = puts(&dir, store, "0", "30").status();
    assert!(
        set_up.is_ok_and(|status| status.success()),
        "the set-up start puts 30 times"
    );
    let shadow = dir.join("shadow");
    fs::write(dir.join("step"), "ahead").expect("write the holder's step");
    let mut holder = if commit == Commit::EndsByAKill {
        fs::write(shadow.join("hold.arm"), "any rewrite").expect("arm the gate");
        let mut large = under_the_library(&dir);
        large
            .args(["pass", "spill"])
            .arg(dir.join("world"))
            .arg(dir.join("log"))
            .args(["0", "0"])
            .env("PASS_BASE", "1000")
            .env("PASS_COMMIT", "1")
            .env("SYNCFAULT_EVENTS", "1")
            .env("SYNCFAULT_CUT_EVENT", "700");
        started(large, "start the holder")
    } else {
        let mut holder = puts(&dir, store, "1000", "2");
        holder
            .env("SYNCFAULT_QUIET", "ahead")
            .env("SYNCFAULT_FAIL_FILE", "-wal")
            .env("PASS_WAIT", dir.join("gate"))
            .env("PASS_LINGER", dir.join("hold"));
        if commit == Commit::FailsItsSync {
            holder.env("SYNCFAULT_FAIL", "1");
        }
        let holder = started(holder, "start the holder");
        wait_for(&dir.join("gate.reached"), "the holder puts once");
        fs::write(shadow.join("hold.arm"), "any rewrite").expect("arm the gate");
        fs::write(dir.join("step"), "behind").expect("write the holder's step");
        fs::write(dir.join("gate"), b"").expect("release the holder's second put");
        holder
    };
    wait_for(
        &shadow.join("hold.reached"),
        "the holder stops inside its commit",
    );
    let ahead = lines(&dir).len();
    let mut second = started(puts(&dir, store, "3000", "5"), "start the second process");
    std::thread::sleep(Duration::from_secs(1));
    let put = lines(&dir)
        .iter()
        .skip(ahead)
        .any(|line| line.starts_with("C\t"));
    assert!(
        !put,
        "the second process waits while the holder holds the write lock"
    );
    fs::write(shadow.join("hold.release"), b"").expect("release the holder's commit");
    let ended = second.wait().expect("wait for the second process");
    assert!(ended.success(), "the second process ended with {ended}");

    if commit == Commit::EndsByAKill {
        let ended = holder.wait().expect("wait for the holder");
        assert!(ended.success(), "the holder ends at its cut: {ended}");
        let events = fs::read_to_string(shadow.join("events.log")).unwrap_or_default();
        assert!(
            events.lines().any(|line| line.ends_with("\tCUT")),
            "the holder's cut record"
        );
    } else {
        wait_for(&dir.join("hold.reached"), "the holder's second put ends");
        let answer = if commit == Commit::Passes {
            "OK"
        } else {
            "ERR"
        };
        let second_put = format!("C\t1001\t{answer}");
        assert!(
            lines(&dir).iter().any(|line| line.starts_with(&second_put)),
            "the holder's second put answers {answer}"
        );
        fs::write(dir.join("hold"), b"").expect("release the holder");
        let ended = holder.wait().expect("wait for the holder");
        assert_eq!(
            ended.success(),
            commit == Commit::Passes,
            "the holder ended with {ended}"
        );
    }
    let alone = puts(&dir, store, "4000", "5").status();
    assert!(
        alone.is_ok_and(|status| status.success()),
        "a start with the holder gone puts 5 times"
    );
    let mut check = Command::new(EXE);
    check
        .args(["pass", "check", store])
        .arg(dir.join("world"))
        .arg(dir.join("log"));
    let output = check.output().expect("start the check");
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    let read = text.lines().next().unwrap_or_default();
    assert!(
        read.starts_with("SUM\t") && read.ends_with("\tabsent=0"),
        "{read}"
    );
}

#[test]
fn record_store_opens_behind_a_holder_that_commits_while_the_start_waits() {
    every_put_is_read("waiting-records-passes", "records", Commit::Passes);
}

#[test]
fn blob_store_opens_behind_a_holder_that_commits_while_the_start_waits() {
    every_put_is_read("waiting-blobs-passes", "blobs", Commit::Passes);
}

#[test]
fn spool_opens_behind_a_holder_that_commits_while_the_start_waits() {
    every_put_is_read("waiting-spool-passes", "spool", Commit::Passes);
}

#[test]
fn record_store_opens_behind_a_holder_whose_commit_fails_its_sync_while_the_start_waits() {
    every_put_is_read("waiting-records-fails", "records", Commit::FailsItsSync);
}

#[test]
fn blob_store_opens_behind_a_holder_whose_commit_fails_its_sync_while_the_start_waits() {
    every_put_is_read("waiting-blobs-fails", "blobs", Commit::FailsItsSync);
}

#[test]
fn record_store_opens_behind_a_holder_that_a_kill_ends_inside_a_commit_while_the_start_waits() {
    every_put_is_read("waiting-records-kill", "records", Commit::EndsByAKill);
}
