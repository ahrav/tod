//! Each test case gets a new scratch directory, and `finish` removes what the case recorded, by name.
//!
//! If the scratch path already exists, `Scratch::new` panics and leaves the existing entry untouched.
//! A failed case leaves its scratch directory for inspection.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::fs::{self, DirBuilder, Permissions};
use std::io::ErrorKind;
use std::ops::Deref;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static COUNT: AtomicU64 = AtomicU64::new(0);

/// The engine files that can stand beside a database file: the log, its index and a rollback journal.
const ENGINE_FILES: [&str; 3] = ["-wal", "-shm", "-journal"];

pub struct Scratch {
    dir: PathBuf,
    files: RefCell<BTreeSet<PathBuf>>,
    dirs: RefCell<BTreeSet<PathBuf>>,
    finished: bool,
}

impl Scratch {
    /// `base` must exist.
    pub fn new(base: &Path, case: &str, seed: Option<u64>) -> Self {
        let count = COUNT.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("a time after the epoch")
            .as_nanos();
        let seed = seed.map_or_else(String::new, |seed| format!("-{seed}"));
        let pid = std::process::id();
        let dir = base.join(format!("tod-blob-fs-{case}{seed}-{pid}-{count}-{nanos}"));
        DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .unwrap_or_else(|error| panic!("make the case's new directory {dir:?}: {error}"));
        fs::set_permissions(&dir, Permissions::from_mode(0o700)).expect("set 0700");
        Self {
            dir,
            files: RefCell::default(),
            dirs: RefCell::default(),
            finished: false,
        }
    }

    pub fn made_file(&self, path: impl Into<PathBuf>) -> PathBuf {
        let path = self.inside(path.into());
        self.files.borrow_mut().insert(path.clone());
        path
    }

    pub fn made_dir(&self, path: impl Into<PathBuf>) -> PathBuf {
        let path = self.inside(path.into());
        self.dirs.borrow_mut().insert(path.clone());
        path
    }

    fn inside(&self, path: PathBuf) -> PathBuf {
        let below = path.strip_prefix(&self.dir).is_ok_and(|below| {
            below
                .components()
                .all(|part| matches!(part, std::path::Component::Normal(_)))
        });
        assert!(
            below,
            "{path:?} stands under the case's directory {:?}",
            self.dir
        );
        path
    }

    pub fn owner_dir(&self, path: impl Into<PathBuf>) -> PathBuf {
        let path = self.made_dir(path);
        DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .expect("make an owner-only directory");
        fs::set_permissions(&path, Permissions::from_mode(0o700)).expect("set 0700");
        path
    }

    pub fn made_database(&self, path: impl Into<PathBuf>) -> PathBuf {
        let path = self.made_file(path);
        for suffix in ENGINE_FILES {
            let mut name = path.clone().into_os_string();
            name.push(suffix);
            self.made_file(name);
        }
        path
    }

    /// An unlink removes a name and leaves a link's target.
    /// `rmdir` fails on a mount point and on a directory that holds an entry the case did not record.
    ///
    /// # Panics
    ///
    /// `finish` treats `NotFound` as success. On the first other removal error, it panics with the path and error.
    pub fn finish(mut self) {
        self.finished = true;
        for path in self.files.borrow().iter() {
            match fs::remove_file(path) {
                Err(error) if error.kind() != ErrorKind::NotFound => {
                    panic!("the teardown could not unlink {path:?}, which stays: {error}")
                }
                _ => {}
            }
        }
        let mut dirs: Vec<PathBuf> = self.dirs.borrow().iter().cloned().collect();
        dirs.sort_by_key(|dir| std::cmp::Reverse(dir.components().count()));
        dirs.push(self.dir.clone());
        for dir in dirs {
            match fs::remove_dir(&dir) {
                Err(error) if error.kind() != ErrorKind::NotFound => {
                    panic!(
                        "the teardown could not remove the directory {dir:?}, which stays: {error}"
                    )
                }
                _ => {}
            }
        }
    }
}

impl Deref for Scratch {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.dir
    }
}

impl AsRef<Path> for Scratch {
    fn as_ref(&self) -> &Path {
        &self.dir
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        if std::thread::panicking() {
            eprintln!("the failed case's directory stays at {:?}", self.dir);
        } else {
            panic!("the case at {:?} ended without its teardown", self.dir);
        }
    }
}
