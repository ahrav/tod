//! Each test case gets a new scratch directory, and `finish` removes what the case recorded, by name.
//!
//! If the scratch path already exists, `Scratch::new` panics and leaves the existing entry untouched.
//! A failed case leaves its scratch directory for inspection.
//!
//! The case keeps each directory it recorded in place until `finish`: an unlink through a replaced or
//! mounted parent removes the name that the parent then holds. Before its first unlink, `finish` checks
//! that the case's directory, each recorded directory and each parent of a recorded name below the case's
//! directory is a directory and no link, and that the case's directory and each recorded directory present at
//! its name keeps the device and inode it had when the case recorded it after it existed: a store root is
//! recorded before `create` makes it and once more after. A recorded directory that stands at its name with no
//! device and inode recorded after it existed is refused, and one absent at its name passes. A bind mount over
//! a recorded directory, on the same device or another, changes its inode. A parent of a recorded name below
//! the case's directory that stands at its name and that the case never recorded is refused, one absent at its
//! name passes, and a replacement made between the check and an unlink stays outside the check.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, DirBuilder};
use std::io::ErrorKind;
use std::ops::Deref;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static COUNT: AtomicU64 = AtomicU64::new(0);

/// The engine files that can stand beside a database file: the log, its index and a rollback journal.
const ENGINE_FILES: [&str; 3] = ["-wal", "-shm", "-journal"];

pub struct Scratch {
    dir: PathBuf,
    identity: (u64, u64),
    files: RefCell<BTreeSet<PathBuf>>,
    dirs: RefCell<BTreeMap<PathBuf, Option<(u64, u64)>>>,
    finished: bool,
}

/// `made` makes a directory with mode 0700, fails where the name exists and changes no mode afterwards: it
/// reads the new entry without following a link and panics where the process's umask took an owner bit.
fn made(path: &Path) -> (u64, u64) {
    DirBuilder::new()
        .mode(0o700)
        .create(path)
        .unwrap_or_else(|error| panic!("make the new directory {path:?}: {error}"));
    let found = fs::symlink_metadata(path).expect("read the new directory");
    assert!(found.is_dir(), "{path:?} is a directory");
    assert_eq!(
        found.mode() & 0o777,
        0o700,
        "the process's umask keeps the owner's bits of {path:?}"
    );
    (found.dev(), found.ino())
}

fn identity(path: &Path) -> Option<(u64, u64)> {
    fs::symlink_metadata(path)
        .ok()
        .filter(fs::Metadata::is_dir)
        .map(|found| (found.dev(), found.ino()))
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
        let identity = made(&dir);
        Self {
            dir,
            identity,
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

    /// `made_dir` records a directory of the case, which may be made later. Its first call after the
    /// directory exists records the directory's device and inode, and later calls keep them. It panics where
    /// the name exists and holds no directory or its metadata is unreadable.
    pub fn made_dir(&self, path: impl Into<PathBuf>) -> PathBuf {
        let path = self.inside(path.into());
        let mut dirs = self.dirs.borrow_mut();
        let known = dirs.entry(path.clone()).or_default();
        if known.is_none() {
            *known = match fs::symlink_metadata(&path) {
                Err(error) if error.kind() == ErrorKind::NotFound => None,
                Err(error) => panic!("read the recorded directory {path:?}: {error}"),
                Ok(found) => {
                    assert!(found.is_dir(), "{path:?} holds a directory");
                    Some((found.dev(), found.ino()))
                }
            };
        }
        path
    }

    /// `remade_dir` records the directory the case itself put at a recorded name, with the device and inode
    /// the name holds now.
    pub fn remade_dir(&self, path: impl Into<PathBuf>) -> PathBuf {
        let path = self.inside(path.into());
        let found = identity(&path);
        assert!(found.is_some(), "{path:?} holds a directory");
        self.dirs.borrow_mut().insert(path.clone(), found);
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
        let path = self.inside(path.into());
        let made = made(&path);
        self.dirs.borrow_mut().insert(path.clone(), Some(made));
        path
    }

    /// `checked` panics, before any removal, on a recorded directory that a link, a mount or another
    /// directory replaced, on a recorded directory that stands at its name with no device and inode recorded
    /// after it existed, on an existing parent of a recorded name that the case never recorded, and on a
    /// lookup error other than `NotFound`. A recorded directory or a parent absent at its name passes.
    fn checked(&self) {
        let dirs = self.dirs.borrow();
        let known = std::iter::once((&self.dir, Some(self.identity)))
            .chain(dirs.iter().map(|(dir, known)| (dir, *known)));
        for (dir, known) in known {
            match fs::symlink_metadata(dir) {
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Err(error) => panic!("the teardown could not read {dir:?}, which stays: {error}"),
                Ok(found) => assert!(
                    found.is_dir()
                        && known.is_some_and(|known| known == (found.dev(), found.ino())),
                    "the teardown found {dir:?} replaced or never recorded after it existed, so the case stays"
                ),
            }
        }
        let files = self.files.borrow();
        for path in files.iter().chain(dirs.keys()) {
            for parent in path
                .ancestors()
                .skip(1)
                .take_while(|parent| *parent != self.dir)
            {
                match fs::symlink_metadata(parent) {
                    Err(error) if error.kind() == ErrorKind::NotFound => {}
                    Err(error) => {
                        panic!("the teardown could not read {parent:?}, which stays: {error}")
                    }
                    Ok(_) => assert!(
                        dirs.contains_key(parent),
                        "the teardown found {parent:?}, a parent of a recorded name that the case never recorded, so the case stays"
                    ),
                }
            }
        }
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

    /// An unlink removes a name and leaves a link's target at the name's last component.
    /// `rmdir` fails on a mount point and on a directory that holds an entry the case did not record.
    ///
    /// # Panics
    ///
    /// `finish` panics with the path, before any removal, where `checked` refuses a recorded directory or a
    /// parent of a recorded name. It treats `NotFound` as success. On the first other removal error, it
    /// panics with the path and error.
    pub fn finish(mut self) {
        self.finished = true;
        self.checked();
        for path in self.files.borrow().iter() {
            match fs::remove_file(path) {
                Err(error) if error.kind() != ErrorKind::NotFound => {
                    panic!("the teardown could not unlink {path:?}, which stays: {error}")
                }
                _ => {}
            }
        }
        let mut dirs: Vec<PathBuf> = self.dirs.borrow().keys().cloned().collect();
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
