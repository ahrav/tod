//! `Scratch::new` makes the case's directory under `parent`, requesting mode 0700, and panics where the name commentlint: allow(JUDGE)
//! exists; the name joins the case's name, the process id, the time in nanoseconds and a count of this commentlint: allow(JUDGE)
//! process's cases, so no two cases share one. A case records by name each directory and store it makes commentlint: allow(JUDGE)
//! beneath that directory. `remove` unlinks each recorded file, then removes each recorded directory, the last commentlint: allow(JUDGE)
//! recorded first, and the case's directory last, each with `remove_dir`, which removes an empty directory commentlint: allow(JUDGE)
//! alone. It reads no directory, follows no link and changes no mode. A recorded entry that never came to commentlint: allow(JUDGE)
//! stand is passed over; any other failure panics with the path, so an entry the case did not record fails commentlint: allow(JUDGE)
//! the teardown at its directory. commentlint: allow(JUDGE)
#![allow(
    dead_code,
    reason = "each test binary takes the part of the module it needs"
)]

use std::fs::{self, DirBuilder};
use std::io::ErrorKind;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// The store file, the log, its shared-memory index and the rollback journal.
const STORE_FILES: [&str; 4] = [
    "store.db",
    "store.db-wal",
    "store.db-shm",
    "store.db-journal",
];

pub struct Scratch {
    root: PathBuf,
    files: Vec<PathBuf>,
    dirs: Vec<PathBuf>,
}

impl Scratch {
    pub fn new(parent: &Path, name: &str) -> Self {
        static MADE: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("a time after the epoch")
            .as_nanos();
        let count = MADE.fetch_add(1, Ordering::Relaxed);
        let root = parent.join(format!("{name}-{}-{nanos}-{count}", std::process::id()));
        make(&root);
        Self {
            root,
            files: Vec::new(),
            dirs: Vec::new(),
        }
    }

    /// Takes up `root`, a case directory that `new` made, with nothing recorded beneath it. commentlint: allow(JUDGE)
    pub fn at(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            files: Vec::new(),
            dirs: Vec::new(),
        }
    }

    pub fn path(&self) -> &Path {
        &self.root
    }

    /// Records `path`, a directory that another call makes, such as `create`. commentlint: allow(JUDGE)
    pub fn made_dir(&mut self, path: &Path) -> PathBuf {
        self.dirs.push(path.to_path_buf());
        path.to_path_buf()
    }

    /// Records `name` beneath the case's directory as a store directory, with the store file and the commentlint: allow(JUDGE)
    /// engine's files in it. commentlint: allow(JUDGE)
    pub fn store(&mut self, name: impl AsRef<Path>) -> PathBuf {
        let dir = self.root.join(name);
        self.dirs.push(dir.clone());
        for file in STORE_FILES {
            self.files.push(dir.join(file));
        }
        dir
    }

    pub fn remove(self) {
        for file in &self.files {
            passed_over(fs::remove_file(file), file);
        }
        for dir in self.dirs.iter().rev() {
            passed_over(fs::remove_dir(dir), dir);
        }
        if let Err(error) = fs::remove_dir(&self.root) {
            panic!("remove the case directory {}: {error}", self.root.display());
        }
    }
}

fn make(dir: &Path) {
    if let Err(error) = DirBuilder::new().mode(0o700).create(dir) {
        panic!("make the new directory {}: {error}", dir.display());
    }
}

fn passed_over(removed: std::io::Result<()>, path: &Path) {
    match removed {
        Ok(()) => {}
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => panic!("remove {}: {error}", path.display()),
    }
}
