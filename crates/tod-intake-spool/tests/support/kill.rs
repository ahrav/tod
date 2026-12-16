//! The kill harness. The parent reruns the test binary with the child's role, the seed and one directory in its
//! environment. A child reports a line on its standard output, a pipe the parent owns, and blocks by reading its
//! standard input to the end, so it also ends with its parent. The parent kills the child with SIGKILL and
//! checks that the signal ended it. Every wait of the parent has a fixed deadline, and a child that ends before
//! its site fails the case.
#![allow(
    dead_code,
    reason = "each test binary takes the part of the harness it needs"
)]

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::process::ExitStatusExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Child as Process, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const ROLE: &str = "TOD_KILL_ROLE";
const DIR: &str = "TOD_KILL_DIR";
/// `Child::start` sets this to its own process id, and a child acts on its role only under that parent.
const PARENT: &str = "TOD_KILL_PARENT";
/// Every protocol line opens with this token, since the test harness prints other text on the same pipe.
const TOKEN: &str = "@tod-kill ";
const SH: [&str; 2] = ["/bin/sh", "/usr/bin/sh"];
/// Each wait of the parent ends by this deadline, for every seed.
pub const DEADLINE: Duration = Duration::from_secs(20);

/// The case's seed: `TOD_SEED` as a decimal `u64`, 0 where it is unset. A value that does not parse fails the
/// case.
pub fn seed() -> u64 {
    match std::env::var("TOD_SEED") {
        Err(std::env::VarError::NotPresent) => 0,
        Ok(text) => text.parse().expect("TOD_SEED must be a decimal u64"),
        Err(error) => panic!("TOD_SEED is unreadable: {error}"),
    }
}

/// The draws of a seed: SplitMix64.
#[derive(Debug, Clone)]
pub struct Draws(u64);

impl Draws {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A draw from `low` to `high`, both included.
    pub fn within(&mut self, low: u64, high: u64) -> u64 {
        assert!(low <= high, "a draw's range runs from {low} up to {high}");
        match (high - low).checked_add(1) {
            Some(span) => low + self.next() % span,
            None => self.next(),
        }
    }

    /// A count from `low` to `high`, both included.
    pub fn count(&mut self, low: usize, high: usize) -> usize {
        let value = self.within(low as u64, high as u64);
        usize::try_from(value).expect("a count fits usize")
    }
}

/// `role()` returns `None` when `TOD_KILL_ROLE` is unset or contains invalid Unicode. For a role, it requires
/// `TOD_KILL_PARENT` to match the parent's process id, and panics before returning the role otherwise.
pub fn role() -> Option<String> {
    let role = std::env::var(ROLE).ok()?;
    let parent = std::os::unix::process::parent_id().to_string();
    assert!(
        std::env::var(PARENT).is_ok_and(|marker| marker == parent),
        "the role {role} is inherited: TOD_KILL_PARENT names another process than the parent {parent}"
    );
    Some(role)
}

/// `dir` returns the parent-supplied path. If `case_dir` rejects the path, `dir` panics with the path in its
/// message.
pub fn dir() -> PathBuf {
    let dir = PathBuf::from(std::env::var_os(DIR).expect("the parent names the child's directory"));
    assert!(
        case_dir(&dir),
        "the child refuses the directory {}: it resolves to no case directory of its parent under {}",
        dir.display(),
        env!("CARGO_TARGET_TMPDIR")
    );
    dir
}

/// `case_dir` tries to canonicalize `dir`. On `NotFound`, if `dir` has a parent and a final name, `case_dir`
/// tries to canonicalize the parent and append the final name. It requires the resulting path to lie strictly
/// beneath the canonical `CARGO_TARGET_TMPDIR`, with a first relative component of the form
/// `<name>-<process id>-<nanoseconds>-<count>`, whose process id is this process's parent, and at most one plain
/// component after it.
fn case_dir(dir: &Path) -> bool {
    let resolved = std::fs::canonicalize(dir).or_else(|error| {
        match (error.kind(), dir.parent(), dir.file_name()) {
            (std::io::ErrorKind::NotFound, Some(parent), Some(name)) => {
                std::fs::canonicalize(parent).map(|found| found.join(name))
            }
            _ => Err(error),
        }
    });
    let (Ok(resolved), Ok(root)) = (resolved, std::fs::canonicalize(env!("CARGO_TARGET_TMPDIR")))
    else {
        return false;
    };
    let Ok(rest) = resolved.strip_prefix(&root) else {
        return false;
    };
    let mut parts = rest.components();
    let Some(Component::Normal(case)) = parts.next() else {
        return false;
    };
    let parent = std::os::unix::process::parent_id().to_string();
    let digits = |field: Option<&str>| {
        field.is_some_and(|field| !field.is_empty() && field.bytes().all(|b| b.is_ascii_digit()))
    };
    let mut fields = case.to_str().unwrap_or("").rsplitn(4, '-');
    let (count, nanos, process, name) =
        (fields.next(), fields.next(), fields.next(), fields.next());
    digits(count)
        && digits(nanos)
        && process == Some(parent.as_str())
        && name.is_some_and(|name| !name.is_empty())
        && parts.all(|part| matches!(part, Component::Normal(_)))
        && rest.components().count() <= 2
}

/// `report` writes one protocol line to the parent's pipe.
pub fn report(line: &str) {
    let mut out = std::io::stdout().lock();
    writeln!(out, "\n{TOKEN}{line}").expect("write to the parent's pipe");
    out.flush().expect("flush the parent's pipe");
}

pub fn block() -> ! {
    let mut rest = Vec::new();
    std::io::stdin()
        .lock()
        .read_to_end(&mut rest)
        .expect("read standard input to its end");
    std::process::exit(0)
}

/// A child process of the case, with the reader of its pipe.
pub struct Child {
    process: Process,
    lines: Receiver<String>,
    reader: Option<JoinHandle<()>>,
}

impl Child {
    /// `spawn` reruns this test binary on the one test `test`, with `role`, `seed` and `dir` for the child.
    pub fn spawn(test: &str, role: &str, seed: u64, dir: &Path) -> Self {
        let exe = std::env::current_exe().expect("the test binary's path");
        let mut command = Command::new(exe);
        command.args([test, "--exact", "--nocapture", "--test-threads=1"]);
        Self::start(command, role, seed, dir)
    }

    /// `spawn_under_umask` runs the child as `spawn` does, through the first path in `SH` that resolves to a
    /// regular file, which sets the umask `mask` first.
    pub fn spawn_under_umask(test: &str, role: &str, seed: u64, dir: &Path, mask: u32) -> Self {
        let exe = std::env::current_exe().expect("the test binary's path");
        let shell = SH
            .into_iter()
            .map(Path::new)
            .find(|shell| shell.is_file())
            .expect("a shell stands at a fixed system path");
        let mut command = Command::new(shell);
        command
            .arg("-c")
            // `exec` keeps the shell's process id, so the child's parent stays this process.
            .arg(format!("umask {mask:03o} && exec \"$0\" \"$@\""))
            .arg(exe)
            .args([test, "--exact", "--nocapture", "--test-threads=1"]);
        Self::start(command, role, seed, dir)
    }

    fn start(mut command: Command, role: &str, seed: u64, dir: &Path) -> Self {
        let mut process = command
            .env(ROLE, role)
            .env(DIR, dir)
            .env(PARENT, std::process::id().to_string())
            .env("TOD_SEED", seed.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("start a child");
        let out = process.stdout.take().expect("the child's pipe");
        let (send, lines) = mpsc::channel();
        // A failed or non-UTF-8 line panics the reader, and `join` reports it.
        let reader = std::thread::spawn(move || {
            for line in BufReader::new(out).lines() {
                let line = line.expect("read a line of the child's pipe");
                if let Some(rest) = line.strip_prefix(TOKEN) {
                    let _ = send.send(rest.to_owned());
                }
            }
        });
        Self {
            process,
            lines,
            reader: Some(reader),
        }
    }

    /// The child's next protocol line. A timeout, or a child that ends first, fails the case and names `site`.
    pub fn line(&self, site: &str) -> String {
        match self.lines.recv_timeout(DEADLINE) {
            Ok(line) => line,
            Err(RecvTimeoutError::Timeout) => panic!("the child reached no line by {site} in time"),
            Err(RecvTimeoutError::Disconnected) => panic!("the child ended before {site}"),
        }
    }

    /// `kill` sends SIGKILL and requires that the signal ended the child.
    pub fn kill(mut self, site: &str) {
        self.process.kill().expect("signal the child");
        let status = self.wait(site);
        assert_eq!(
            status.signal(),
            Some(9),
            "SIGKILL ended the child at {site}"
        );
        self.join(site);
    }

    /// `feed` writes `input` to the child's standard input and keeps the pipe open.
    pub fn feed(&mut self, input: &[u8]) {
        let stdin = self.process.stdin.as_mut().expect("the child's input");
        stdin.write_all(input).expect("write the child's input");
        stdin.flush().expect("flush the child's input");
    }

    /// `finish` closes the child's standard input and requires that the child then exits with status 0.
    pub fn finish(mut self, site: &str) {
        drop(self.process.stdin.take());
        let status = self.wait(site);
        assert!(
            status.success(),
            "the child ended cleanly after {site}: {status}"
        );
        self.join(site);
    }

    fn wait(&mut self, site: &str) -> ExitStatus {
        let end = Instant::now() + DEADLINE;
        loop {
            if let Some(status) = self.process.try_wait().expect("poll the child") {
                return status;
            }
            assert!(Instant::now() < end, "the child ended in time at {site}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// The parent waits up to `DEADLINE` for the channel to close before joining the reader. Any protocol line
    /// `join` receives fails the case.
    fn join(&mut self, site: &str) {
        match self.lines.recv_timeout(DEADLINE) {
            Ok(line) => panic!("the child reported {line} past {site}, unread"),
            Err(RecvTimeoutError::Disconnected) => {}
            Err(RecvTimeoutError::Timeout) => panic!("the child's pipe ended in time at {site}"),
        }
        if let Some(reader) = self.reader.take() {
            reader.join().expect("the pipe's reader ends");
        }
    }
}

/// A parent that fails while a child runs still ends the child.
impl Drop for Child {
    fn drop(&mut self) {
        if let Ok(None) = self.process.try_wait() {
            let _ = self.process.kill();
            let end = Instant::now() + DEADLINE;
            while matches!(self.process.try_wait(), Ok(None)) && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }
}

/// The counts of a kill case: sites planned, reached, killed and checked, which the case's end requires equal.
#[derive(Debug, Default)]
pub struct Tally {
    pub planned: usize,
    pub reached: usize,
    pub killed: usize,
    pub checked: usize,
}

impl Tally {
    pub fn close(&self) {
        assert!(self.planned > 0, "the case plans a kill site");
        assert_eq!(
            (self.reached, self.killed, self.checked),
            (self.planned, self.planned, self.planned),
            "every planned site is reached, killed and checked"
        );
    }
}
