#![allow(
    dead_code,
    reason = "each test binary takes the part of the fixture it needs"
)]

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions, Permissions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use rusqlite::config::DbConfig;

use crate::support::{self, Case, Ran};

/// The length of an index that the engine made for a log of at most 4,062 frames: one region of 32 KiB.
const INDEX: usize = 32_768;

type Files = BTreeMap<PathBuf, Vec<u8>>;

pub fn files(dir: &Path) -> Files {
    let mut found = Vec::new();
    support::files_under(dir, &mut found);
    let read = |at: PathBuf| {
        let bytes = fs::read(&at).expect("a file of the root");
        (at, bytes)
    };
    found.into_iter().map(read).collect()
}

pub fn lay(files: &Files) {
    for (at, bytes) in files {
        let mut options = OpenOptions::new();
        let file = options.write(true).create(true).truncate(true).mode(0o600);
        let written = file.open(at).and_then(|mut file| file.write_all(bytes));
        written.expect("a file is laid");
    }
}

/// Closes `handle` and lays the files of `dir` as they stood beside it, so the log keeps its frames.
pub fn close_keeping<T>(dir: &Path, handle: T) {
    let stood = files(dir);
    drop(handle);
    lay(&stood);
}

/// Runs `sql` on the file `main` and closes with the close checkpoint off, so the log keeps its frames. Returns the
/// count of rows that `sql` changed.
pub fn run_keeping(main: &Path, sql: &str) -> usize {
    let store = rusqlite::Connection::open(main).expect("a connection of the case");
    let kept = store.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true);
    kept.expect("the close checkpoint is off");
    store.execute(sql, []).expect("the statement runs")
}

fn named(at: &Path, suffix: &str) -> bool {
    at.to_str().is_some_and(|name| name.ends_with(suffix))
}

pub struct Laid {
    data: PathBuf,
    files: Files,
    pub masked: Option<(PathBuf, u32)>,
}

impl Laid {
    pub fn of(case: &Case) -> Self {
        let data = case.layout().data().to_path_buf();
        let files = files(&data);
        let masked = None;
        Self {
            data,
            files,
            masked,
        }
    }

    pub fn logs(&self) -> Vec<(&Path, usize)> {
        let logs = self.files.iter().filter(|(at, _)| named(at, "-wal"));
        logs.map(|(at, bytes)| (at.as_path(), bytes.len()))
            .collect()
    }

    /// Asserts that each file but an index holds the bytes it was laid with, an absent log equal to a log of 0
    /// bytes, and that beside each log with bytes its index stands by name at `INDEX` bytes.
    pub fn stands(&self, what: &str) {
        let found = files(&self.data);
        let read = |files: &Files| -> Files {
            let empty = |at: &Path, bytes: &[u8]| named(at, "-wal") && bytes.is_empty();
            let files = files.iter();
            let files = files.filter(|(at, bytes)| !named(at, "-shm") && !empty(at, bytes));
            files
                .map(|(at, bytes)| (at.clone(), bytes.clone()))
                .collect()
        };
        let (laid, stood) = (read(&self.files), read(&found));
        let names = |files: &Files| files.keys().cloned().collect::<Vec<_>>();
        assert_eq!(names(&stood), names(&laid), "{what}: the names");
        for (at, bytes) in &laid {
            let (at, now) = (at.display(), &stood[at]);
            assert_eq!(now.len(), bytes.len(), "{what}: the length of {at}");
            assert!(now == bytes, "{what}: the bytes of {at}");
        }
        for (log, _) in self.logs().iter().filter(|(_, length)| *length > 0) {
            let name = log.to_str().expect("a UTF-8 name").replace("-wal", "-shm");
            let index = found.get(Path::new(&name)).map(Vec::len);
            assert_eq!(index, Some(INDEX), "{what}: {name}");
        }
    }

    /// Lays the root, runs `run` and asserts that the root stands as laid.
    pub fn around<T>(&self, what: &str, run: impl FnOnce() -> T) -> T {
        lay(&self.files);
        self.again(what, run)
    }

    /// Runs `run` over the root as the last run left it and asserts that it stands as laid.
    pub fn again<T>(&self, what: &str, run: impl FnOnce() -> T) -> T {
        if let Some((at, bits)) = &self.masked {
            mode(at, *bits);
        }
        let ran = run();
        if let Some((at, _)) = &self.masked {
            mode(at, 0o600);
        }
        self.stands(what);
        ran
    }

    /// Asserts that `tod status` and `tod replace-spool` each end at status 1 with `line` and keep the root.
    pub fn refuses_the_words(&self, line: &str) {
        for name in ["status", "replace-spool"] {
            let ran = self.around(name, || word(name, &self.data));
            assert_eq!(ran.status.code(), Some(1), "{name}: {ran:?}");
            assert!(ran.stdout.is_empty(), "{name}: {ran:?}");
            let line = format!("tod {name}: the stores did not open: {line}\n");
            assert_eq!(String::from_utf8_lossy(&ran.stderr), line);
        }
    }

    pub fn refuses_two_starts(&self, case: &Case, line: &str, start: impl Fn() -> Ran) {
        let refused = |ran: Ran| {
            assert_eq!(ran.status.code(), Some(1), "{ran:?}");
            let said = String::from_utf8_lossy(&ran.stderr);
            assert_eq!(said, format!("tod serve: {line}\n"));
            unhealthy(case, line);
        };
        refused(self.around("a start", &start));
        refused(self.again("a second start", &start));
    }

    pub fn refuses_in_process(&self, case: &Case, line: &str, start: impl FnOnce() -> bool) {
        assert!(!self.around("a start in process", start), "{line}");
        unhealthy(case, line);
    }
}

fn unhealthy(case: &Case, line: &str) {
    let (reason, _) = line.split_once(':').expect("a reason");
    let health = support::status(&case.layout());
    assert_eq!(health, support::unhealthy(reason), "{line}");
}

fn mode(at: &Path, bits: u32) {
    fs::set_permissions(at, Permissions::from_mode(bits)).expect("a mode");
}

pub fn word(name: &str, data: &Path) -> Ran {
    let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
    command.arg(name).arg(data).stdin(Stdio::null());
    support::ran(command, name)
}

/// Starts the case `test` in its role "hold", waits for its first wait and ends it by signal 9.
pub fn killed_at_its_first_wait(test: &str, case: &Case) {
    use std::os::unix::process::ExitStatusExt;
    let mut command = support::rerun(test, "hold", case.root(), &support::LINE);
    command.stdin(Stdio::piped());
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let stand_in = support::StandIn::serving(&support::keys());
    support::give(&mut command, &stand_in, &support::references());
    let mut life = support::Child::start(command, "hold").keeping(stand_in);
    life.line(support::OUT, "@waiting");
    let killed = life.kill();
    assert_eq!(killed.status.signal(), Some(9), "{killed:?}");
}
