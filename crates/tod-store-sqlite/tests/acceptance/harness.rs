//! The parent reruns the test binary with `TOD_ACCEPTANCE_ROLE` set to the child's role. A child reports on its
//! standard output, a pipe the parent owns, and blocks by reading its standard input to the end, so it dies with
//! its parent. Every wait of the parent has a fixed deadline.

use std::cell::RefCell;
use std::fs::{self, DirBuilder, OpenOptions, Permissions};
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child as Process, Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rusqlite::Connection;
use tod_core::records::Timestamp;
use tod_store_sqlite::{FILE_NAME, HostClock};

use crate::scratch::Scratch;

const ROLE: &str = "TOD_ACCEPTANCE_ROLE";
const DIR: &str = "TOD_ACCEPTANCE_DIR";
/// Every protocol line holds this token; the test harness may print the child's test name before it on the
/// same line.
const TOKEN: &str = "@tod ";
pub const REFUSED: &str = "refused the case directory";
/// `plain_store_files` reports this frame when its pre-open check refuses a store file.
pub const REFUSED_BY_CHECK: &str = "refused the case directory at the pre-open check";
/// The step child reports this frame when the engine's no-follow open of `store.db` meets a link.
pub const REFUSED_BY_ENGINE: &str = "refused the case directory at the engine's no-follow open";
/// The same 60 seconds for every seed: on a shared busy disk a child once reached no line within 20.
pub const DEADLINE: Duration = Duration::from_secs(60);
/// 120 seconds for a whole site wait: 60 was sized for one line, and the wait covers every line up to the site.
pub const SITE_DEADLINE: Duration = Duration::from_secs(120);

pub fn seed() -> u64 {
    match std::env::var("TOD_SEED") {
        Err(std::env::VarError::NotPresent) => 0,
        Ok(text) => text.parse().expect("TOD_SEED must be a decimal u64"),
        Err(error) => panic!("TOD_SEED is unreadable: {error}"),
    }
}

pub fn role() -> Option<String> {
    std::env::var(ROLE).ok()
}

/// SplitMix64.
pub struct Draws(pub u64);

impl Draws {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub fn within(&mut self, low: u64, high: u64) -> u64 {
        low + self.next() % (high - low + 1)
    }

    pub fn size(&mut self, low: usize, high: usize) -> usize {
        let value = self.within(low as u64, high as u64);
        usize::try_from(value).expect("a fixture length fits usize")
    }

    pub fn below(&mut self, high: usize) -> usize {
        usize::try_from(self.next() % high as u64).expect("a draw below a usize fits usize")
    }
}

/// A host clock that starts at `start` and advances one millisecond per reading.
pub fn stepped(start: u64) -> HostClock {
    let next = Arc::new(AtomicU64::new(start));
    Arc::new(move || Timestamp::from_millis(next.fetch_add(1, Ordering::Relaxed)))
}

pub fn fixed(millis: u64) -> HostClock {
    Arc::new(move || Timestamp::from_millis(millis))
}

/// Installs a progress handler of period 1 on `connection`; the counter counts its callbacks, about one for each
/// virtual-machine step the connection runs, and none of the pager's page reads or log recovery.
pub fn count_operations(connection: &mut Connection) -> Arc<AtomicU64> {
    let operations = Arc::new(AtomicU64::new(0));
    let counter = Arc::clone(&operations);
    let count = move || {
        counter.fetch_add(1, Ordering::Relaxed);
        false
    };
    connection
        .progress_handler(1, Some(count))
        .expect("install the progress handler");
    operations
}

pub fn owner_dir(dir: &Path) {
    DirBuilder::new()
        .mode(0o700)
        .create(dir)
        .expect("make an owner-only directory");
    fs::set_permissions(dir, Permissions::from_mode(0o700)).expect("set 0700");
}

pub fn owner_file(path: &Path, bytes: &[u8]) {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .expect("create an owner-only file");
    file.write_all(bytes).expect("write the fixture's bytes");
    file.set_permissions(Permissions::from_mode(0o600))
        .expect("set 0600");
    file.sync_all().expect("sync the fixture's file");
}

/// A new directory for the case and seed under `CARGO_TARGET_TMPDIR`. commentlint: allow(JUDGE)
pub fn case_dir(case: &str, seed: u64) -> Scratch {
    Scratch::new(
        Path::new(env!("CARGO_TARGET_TMPDIR")),
        &format!("{case}-{seed}"),
    )
}

/// The child resolves the case directory named on its command line before it opens any store. If the resolved
/// path equals or falls outside the resolved `CARGO_TARGET_TMPDIR`, the child reports `REFUSED` and panics.
/// Inside the case directory, the step child refuses a pass entry other than a real directory with `REFUSED`.
/// Both children check the store's files through `plain_store_files`, which reports `REFUSED_BY_CHECK`, and the
/// step child reports `REFUSED_BY_ENGINE` when its no-follow open of `store.db` meets a link. The checks read a
/// tree that no other writer changes while a child runs.
pub fn child_dir() -> PathBuf {
    let named = PathBuf::from(std::env::var_os(DIR).expect("the parent names the case directory"));
    let root = fs::canonicalize(env!("CARGO_TARGET_TMPDIR")).expect("resolve the scratch root");
    match fs::canonicalize(&named) {
        Ok(dir) if dir != root && dir.starts_with(&root) => dir,
        resolved => {
            report(REFUSED);
            panic!(
                "the case directory {named:?} resolves to {resolved:?}, not strictly beneath {root:?}"
            );
        }
    }
}

/// `plain_store_files` reads the metadata of `store.db`, the log `store.db-wal` and the index `store.db-shm` in
/// `dir` without following links. It accepts a missing name or a regular file with one link. For any other
/// entry it reports `REFUSED_BY_CHECK` and panics. The check holds for a tree that no other writer changes
/// before the engine's open.
pub fn plain_store_files(dir: &Path) {
    for name in [FILE_NAME, "store.db-wal", "store.db-shm"] {
        let path = dir.join(name);
        match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Ok(found) if found.is_file() && found.nlink() == 1 => {}
            found => {
                report(REFUSED_BY_CHECK);
                panic!("{path:?} stands as {found:?}, not as a store file with one name");
            }
        }
    }
}

pub fn report(line: &str) {
    let mut out = std::io::stdout().lock();
    writeln!(out, "\n{TOKEN}{line}").expect("write to the parent's pipe");
    out.flush().expect("flush the parent's pipe");
}

/// Blocks until the parent closes the child's standard input, then ends the process.
pub fn block() -> ! {
    let mut rest = Vec::new();
    let _ = std::io::stdin().lock().read_to_end(&mut rest);
    std::process::exit(0)
}

pub struct Child {
    process: Process,
    lines: Receiver<String>,
    reader: Option<JoinHandle<()>>,
    /// The last line `line_by` returned; a timeout's message names it.
    last: RefCell<Option<String>>,
}

impl Child {
    /// The child's role, its seed and the case directory stand on its own command. commentlint: allow(JUDGE)
    pub fn spawn(test: &str, role: &str, seed: u64, dir: &Path) -> Self {
        let exe = std::env::current_exe().expect("the test binary's path");
        let mut process = Command::new(exe)
            .args([test, "--exact", "--nocapture", "--test-threads=1"])
            .env(ROLE, role)
            .env(DIR, dir)
            .env("TOD_SEED", seed.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("start a child");
        let out = process.stdout.take().expect("the child's pipe");
        let (send, lines) = mpsc::channel();
        let reader = std::thread::spawn(move || {
            for line in BufReader::new(out).lines() {
                let Ok(line) = line else { break };
                if let Some(at) = line.find(TOKEN) {
                    let _ = send.send(line[at + TOKEN.len()..].to_owned());
                }
            }
        });
        Self {
            process,
            lines,
            reader: Some(reader),
            last: RefCell::new(None),
        }
    }

    /// A timeout, or a child that ends first, fails the case and names `site`.
    pub fn line(&self, site: &str) -> String {
        self.line_by(site, Instant::now() + DEADLINE, DEADLINE)
    }

    /// `line_by` waits for the next line for the time left until `end`, the end of the caller's `budget`. An expired
    /// `end`, a timeout, or a disconnected `lines` channel with no buffered line panics with `site` and the last line
    /// `line_by` returned, and a timeout's message names `budget`.
    pub fn line_by(&self, site: &str, end: Instant, budget: Duration) -> String {
        let left = end
            .checked_duration_since(Instant::now())
            .filter(|left| !left.is_zero());
        let last = || self.last.borrow().clone();
        match left.map(|left| self.lines.recv_timeout(left)) {
            Some(Ok(line)) => {
                self.last.replace(Some(line.clone()));
                line
            }
            None | Some(Err(RecvTimeoutError::Timeout)) => panic!(
                "the child reached no line by {site} within {budget:?}; the last line heard was {:?}",
                last()
            ),
            Some(Err(RecvTimeoutError::Disconnected)) => panic!(
                "the child ended before {site}; the last line heard was {:?}",
                last()
            ),
        }
    }

    fn wait(&mut self, site: &str) -> ExitStatus {
        let end = Instant::now() + DEADLINE;
        loop {
            if let Some(status) = self.process.try_wait().expect("poll the child") {
                return status;
            }
            assert!(
                Instant::now() < end,
                "the child ended within {DEADLINE:?} at {site}; the last line heard was {:?}",
                self.last.borrow()
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// `kill` requires that signal 9 ended the child, reads its pipe to the end, and returns 1 for the kill.
    pub fn kill(mut self, site: &str) -> usize {
        self.process.kill().expect("signal the child");
        let status = self.wait(site);
        assert_eq!(
            status.signal(),
            Some(9),
            "signal 9 ended the child at {site}"
        );
        self.drain(site);
        1
    }

    pub fn finish(mut self, site: &str) {
        drop(self.process.stdin.take());
        let status = self.wait(site);
        assert!(
            status.success(),
            "the child ended cleanly after {site}: {status}"
        );
        self.drain(site);
    }

    /// `refused` requires the child to send `frame` as its first line and exit with the test harness's failure
    /// status, 101.
    pub fn refused(mut self, site: &str, frame: &str) {
        assert_eq!(self.line(site), frame, "the child refuses at {site}");
        drop(self.process.stdin.take());
        let status = self.wait(site);
        assert_eq!(
            status.code(),
            Some(101),
            "the child ends with the refusal at {site}: {status}"
        );
        self.drain(site);
    }

    /// `drain` waits up to `DEADLINE` for the pipe to close, then joins the reader. Each caller has read the
    /// child's last frame: a site frame at a kill cut, a refusal frame, or the frame before a clean end. Any
    /// further frame fails the case.
    fn drain(&mut self, site: &str) {
        let end = Instant::now() + DEADLINE;
        loop {
            match self
                .lines
                .recv_timeout(end.saturating_duration_since(Instant::now()))
            {
                Ok(line) => panic!(
                    "the child sent {line:?} behind its last frame {:?} at {site}",
                    self.last.borrow()
                ),
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => panic!(
                    "the child's pipe reached its end within {DEADLINE:?} at {site}; the last line heard was {:?}",
                    self.last.borrow()
                ),
            }
        }
        if let Some(reader) = self.reader.take() {
            reader.join().expect("the pipe's reader ends");
        }
    }
}

/// A parent that fails between a child's start and its kill still ends the child, waiting at most `DEADLINE` commentlint: allow(JUDGE)
/// for it to end. commentlint: allow(JUDGE)
impl Drop for Child {
    fn drop(&mut self) {
        if let Ok(None) = self.process.try_wait() {
            let _ = self.process.kill();
            let end = Instant::now() + DEADLINE;
            while matches!(self.process.try_wait(), Ok(None)) && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    }
}
