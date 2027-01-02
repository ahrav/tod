#![allow(
    dead_code,
    reason = "each test binary takes the part of the fixture it needs"
)]

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, OpenOptions, Permissions};
use std::io::Write;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

use rusqlite::config::DbConfig;

use crate::support::{self, Case, Ran};

/// SQLite's `WALINDEX_PGSZ`, the size of one index region. The first region names `HASHTABLE_NPAGE_ONE`, 4,062, frames
/// and each later one `HASHTABLE_NPAGE`, 4,096.
const INDEX: usize = 32_768;

/// `log` starts at the 32-byte WAL header.
fn index_length(log: &[u8]) -> usize {
    let page = log.get(8..12).map_or(0, |size| {
        u32::from_be_bytes([size[0], size[1], size[2], size[3]])
    });
    let frames = log.len().saturating_sub(32) / (page as usize + 24);
    (((frames + 33) / 4_096 + 1) * INDEX).next_multiple_of(page_size())
}

fn past() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000)
}

pub fn age(at: &Path) {
    let file = OpenOptions::new().write(true).open(at);
    let set = file.and_then(|file| file.set_modified(past()));
    set.expect("a past last write");
}

pub fn is_aged(at: &Path) -> bool {
    let written = fs::metadata(at).and_then(|found| found.modified());
    written.expect("a file's time") == past()
}

fn page_size() -> usize {
    const AT_PAGESZ: usize = 6;
    let vector = fs::read("/proc/self/auxv").expect("the auxiliary vector");
    let (words, _) = vector.as_chunks::<{ size_of::<usize>() }>();
    let words: Vec<_> = words
        .iter()
        .map(|word| usize::from_ne_bytes(*word))
        .collect();
    let mut entries = words.as_chunks::<2>().0.iter();
    let size = entries.find(|entry| entry[0] == AT_PAGESZ);
    size.expect("the page size's entry")[1]
}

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

pub struct Laid {
    data: PathBuf,
    files: Files,
    pub masked: Option<(PathBuf, u32)>,
    pub changing: Option<PathBuf>,
}

impl Laid {
    pub fn of(case: &Case) -> Self {
        Self::at(case.layout().data())
    }

    pub fn at(data: &Path) -> Self {
        let (data, files) = (data.to_path_buf(), files(data));
        Self {
            data,
            files,
            masked: None,
            changing: None,
        }
    }

    pub fn logs(&self) -> Vec<(&Path, usize)> {
        let logs = self.files.iter().filter(|(at, _)| self.sidecar(at, "-wal"));
        logs.map(|(at, bytes)| (at.as_path(), bytes.len()))
            .collect()
    }

    fn sidecar(&self, at: &Path, suffix: &str) -> bool {
        let Some(main) = at
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_suffix(suffix))
        else {
            return false;
        };
        let dir = at
            .strip_prefix(&self.data)
            .ok()
            .and_then(Path::parent)
            .and_then(Path::to_str);
        let known = match dir {
            Some(tod::stores::RECORDS) => main == tod_store_sqlite::FILE_NAME,
            Some(tod::serve::layout::SPOOL) => main == tod_intake_spool::FILE_NAME,
            Some(tod::stores::BLOBS) => tod_blob_fs::is_compartment_file(main.as_ref()),
            _ => false,
        };
        known && self.files.contains_key(&at.with_file_name(main))
    }

    fn changing(&self, at: &Path) -> bool {
        self.changing.as_deref() == at.parent()
            && (at
                .file_name()
                .is_some_and(|n| n == tod_store_sqlite::FILE_NAME)
                || self.sidecar(at, "-wal")
                || self.sidecar(at, "-shm"))
    }

    pub fn stands(&self, what: &str) {
        let found = files(&self.data);
        if let Some(dir) = &self.changing {
            assert!(
                found.contains_key(&dir.join(tod_store_sqlite::FILE_NAME)),
                "{what}: the record store's main file"
            );
        }
        let read = |files: &Files| -> Files {
            let empty = |at: &Path, bytes: &[u8]| self.sidecar(at, "-wal") && bytes.is_empty();
            let files = files.iter().filter(|(at, _)| !self.changing(at));
            let files = files.filter(|(at, bytes)| !self.sidecar(at, "-shm") && !empty(at, bytes));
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
        for (at, bytes) in &found {
            if !self.changing(at) && self.sidecar(at, "-shm") {
                let main = at.to_str().and_then(|name| name.strip_suffix("-shm"));
                let log = format!("{}-wal", main.expect("a UTF-8 name"));
                let log = found.get(Path::new(&log)).map_or(&[][..], Vec::as_slice);
                assert!(
                    bytes.is_empty() || bytes.len() == index_length(log),
                    "{what}: {}: {} bytes",
                    at.display(),
                    bytes.len()
                );
            }
        }
        for (log, bytes) in laid.iter().filter(|(at, _)| self.sidecar(at, "-wal")) {
            let main = log.to_str().and_then(|name| name.strip_suffix("-wal"));
            let name = format!("{}-shm", main.expect("a UTF-8 name"));
            let index = found.get(Path::new(&name)).map(Vec::len);
            assert_eq!(index, Some(index_length(bytes)), "{what}: {name}");
        }
    }

    fn kept(&self) -> impl Iterator<Item = &Path> {
        let kept = |(at, bytes): &(&PathBuf, &Vec<u8>)| {
            !self.changing(at) && !self.sidecar(at, "-shm") && !bytes.is_empty()
        };
        self.files.iter().filter(kept).map(|(at, _)| at.as_path())
    }

    pub fn aged(self) -> Self {
        self.kept().for_each(age);
        self
    }

    pub fn stands_unwritten(&self, what: &str) {
        self.stands(what);
        for at in self.kept() {
            assert!(is_aged(at), "{what}: the last write of {}", at.display());
        }
    }

    pub fn lay(&self) {
        lay(&self.files);
    }

    /// Lays the root, runs `run` and asserts that the root stands as laid.
    pub fn around<T>(&self, what: &str, run: impl FnOnce() -> T) -> T {
        lay(&self.files);
        self.kept().for_each(age);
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
        self.stands_unwritten(what);
        ran
    }

    /// Asserts that `tod status` and `tod replace-spool` each end at status 1 with `line` and keep the root.
    pub fn refuses_the_words(&self, line: &str) {
        for name in ["status", "replace-spool"] {
            self.refuses_the_word(name, &format!("the stores did not open: {line}"));
        }
    }

    pub fn refuses_the_word(&self, name: &str, line: &str) {
        let ran = self.around(name, || word(name, &self.data));
        assert_eq!(ran.status.code(), Some(1), "{name}: {ran:?}");
        assert!(ran.stdout.is_empty(), "{name}: {ran:?}");
        let line = format!("tod {name}: {line}\n");
        assert_eq!(String::from_utf8_lossy(&ran.stderr), line);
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

    pub fn refuses_in_process(&self, case: &Case, line: &str, start: impl FnOnce() -> u8) {
        let log = case.root().join("start.stderr");
        let status = self.around("a start in process", || {
            let file = fs::File::create(&log).expect("the diagnostic file");
            let stderr = std::io::stderr();
            let saved = stderr.as_fd().try_clone_to_owned().expect("a saved stderr");
            let redirect = |from: BorrowedFd<'_>| {
                // SAFETY: Both descriptors are open. Each nextest case has its own process.
                let target = unsafe { libc::dup2(from.as_raw_fd(), libc::STDERR_FILENO) };
                assert_eq!(target, libc::STDERR_FILENO);
            };
            redirect(file.as_fd());
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(start));
            redirect(saved.as_fd());
            match result {
                Ok(status) => status,
                Err(panic) => std::panic::resume_unwind(panic),
            }
        });
        assert_eq!(status, 1, "{line}");
        assert_eq!(
            fs::read_to_string(log).expect("the diagnostic"),
            format!("tod serve: {line}\n")
        );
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

/// Starts the built binary over `case` with no reference, and with the pairs `beside` and `TOD_ROOT` in its environment.
pub fn named_start(case: &Case, name: Option<&OsStr>, beside: &[(&str, OsString)]) -> Ran {
    let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
    command.arg("serve").args(support::LINE);
    command.current_dir(case.root()).env_remove("TOD_ROOT");
    command.envs(beside.iter().map(|(key, value)| (key, value)));
    command.envs(name.map(|name| ("TOD_ROOT", name)));
    support::ran_with(command, "serve", "")
}

/// The start that `named_start` makes ends at status 1 with `line`, and changes no name, no mode and no byte of the case.
pub fn unmoved(case: &Case, name: impl AsRef<OsStr>, beside: &[(&str, OsString)], line: &str) {
    use support::watch::{ATTRIB, CLOSE_WRITE, MODIFY, NAMES, during};
    fn below(dir: PathBuf, dirs: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(&dir).expect("a listing") {
            let entry = entry.expect("an entry");
            if entry.file_type().expect("its kind").is_dir() {
                below(entry.path(), dirs);
            }
        }
        dirs.push(dir);
    }
    let mut dirs = Vec::new();
    below(case.root().to_path_buf(), &mut dirs);
    let changes = MODIFY | ATTRIB | CLOSE_WRITE | NAMES;
    let start = || named_start(case, Some(name.as_ref()), beside);
    let (ran, seen) = during(case.root(), &dirs, changes, start);
    assert_eq!(seen, [], "{line}");
    let said = String::from_utf8_lossy(&ran.stderr);
    assert_eq!(said, format!("tod serve: {line}\n"));
    assert_eq!((ran.status.code(), &ran.stdout[..]), (Some(1), &b""[..]));
}
