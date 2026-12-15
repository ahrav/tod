//! `Scratch::new` makes the case's directory under `parent`, requesting mode 0700, and panics where the name
//! exists; the name joins the case's name, one component whose bytes need not be UTF-8, the process id, the
//! time in nanoseconds and a count of this process's cases, so no two cases share one. A case records each directory and store it makes beneath that
//! directory by a single name inside a directory it recorded before: a name holds no separator and no parent or
//! current component, and a name that fails that check fails the case with the path.
//!
//! `remove` starts at the case's directory and goes one level in at a time. Before it touches an entry inside a
//! directory, it reads that directory's metadata with `symlink_metadata`, which follows no link, and requires a
//! directory; the case's directory must also keep the device and inode that `new` found, and each recorded
//! directory beneath it must stand on that device and, where the filesystem reports birth times, be born no
//! earlier than the case's directory. A mount of another filesystem, and a directory whose reported birth time is
//! earlier than the case directory's, moved or bind-mounted to a recorded name, fail the case with the path
//! before any unlink inside them. A directory on the same filesystem is entered where its birth time is equal to
//! or later than the case directory's, and where the filesystem reports no birth time for the case directory; and
//! a clock stepped back while the case runs can make teardown refuse a directory the case made. Inside a directory
//! that passes, it unlinks each recorded file by its name, removes each recorded directory inside it the same
//! way, the last recorded first, and then removes the directory itself with `remove_dir`, which removes an empty
//! directory alone. It reads no directory's entries, changes no mode and calls no recursive removal. A recorded
//! entry that never came to stand is passed over; an entry that stands as no directory where the case recorded
//! one, and any other failure, fail the case with the path, so an entry the case did not record fails the
//! teardown at its directory. The check and the removal are separate calls, so the guarantee covers each
//! directory as it stood at its check.
//!
//! `planted` records whether a name in the case directory refers to a symlink or a regular file. Before its
//! first unlink, `remove` fails the case with the path where the name's entry type differs from the recorded
//! type.
#![allow(
    dead_code,
    reason = "each test binary takes the part of the module it needs"
)]

use std::ffi::OsStr;
use std::fs::{self, DirBuilder};
use std::io::ErrorKind;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// The store file, the log, its shared-memory index and the rollback journal.
const STORE_FILES: [&str; 4] = [
    "store.db",
    "store.db-wal",
    "store.db-shm",
    "store.db-journal",
];

/// A directory the case recorded: the case's own directory, `Scratch::CASE`, or one beneath it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dir(usize);

/// One recorded directory: its name inside its parent, and the files recorded inside it.
struct Recorded {
    name: String,
    parent: usize,
    files: Vec<&'static str>,
}

pub struct Scratch {
    root: PathBuf,
    /// `remove` requires the case's directory to keep this device and inode.
    identity: (u64, u64),
    /// The case directory's birth time, where the filesystem reports one.
    born: Option<SystemTime>,
    /// The case's directory first, then each directory in the order the case recorded it.
    dirs: Vec<Recorded>,
    /// Each name that `planted` recorded, with the entry type it held then.
    planted: Vec<(&'static str, fs::FileType)>,
}

impl Scratch {
    /// The case's own directory.
    pub const CASE: Dir = Dir(0);

    pub fn new(parent: &Path, name: &(impl AsRef<OsStr> + ?Sized)) -> Self {
        static MADE: AtomicU64 = AtomicU64::new(0);
        let name = name.as_ref();
        single(parent, name);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("a time after the epoch")
            .as_nanos();
        let count = MADE.fetch_add(1, Ordering::Relaxed);
        let mut unique = name.to_owned();
        unique.push(format!("-{}-{nanos}-{count}", std::process::id()));
        let root = parent.join(unique);
        make(&root);
        let (identity, born) = match fs::symlink_metadata(&root) {
            Ok(found) if found.is_dir() => ((found.dev(), found.ino()), found.created().ok()),
            Ok(_) => panic!("the new case directory {} is no directory", root.display()),
            Err(error) => panic!("read the new case directory {}: {error}", root.display()),
        };
        Self {
            root,
            identity,
            born,
            dirs: vec![Recorded {
                name: String::new(),
                parent: 0,
                files: Vec::new(),
            }],
            planted: Vec::new(),
        }
    }

    pub fn path(&self) -> &Path {
        &self.root
    }

    /// The path of `dir`: the case's directory joined with each recorded name down to `dir`.
    pub fn dir_path(&self, dir: Dir) -> PathBuf {
        let mut names = Vec::new();
        let mut at = dir.0;
        while at != 0 {
            names.push(self.dirs[at].name.as_str());
            at = self.dirs[at].parent;
        }
        names
            .iter()
            .rev()
            .fold(self.root.clone(), |path, name| path.join(name))
    }

    /// Records `name` inside `within` as a directory that another call makes, such as `create`, and returns it.
    pub fn made_dir(&mut self, within: Dir, name: &str) -> Dir {
        single(&self.dir_path(within), OsStr::new(name));
        self.dirs.push(Recorded {
            name: name.to_owned(),
            parent: within.0,
            files: Vec::new(),
        });
        Dir(self.dirs.len() - 1)
    }

    /// Records `name` inside the case's directory as a store directory, with the store file and the engine's
    /// files in it, and returns its path.
    pub fn store(&mut self, name: &str) -> PathBuf {
        self.store_in(Self::CASE, name)
    }

    /// Records `name` inside `within` as a store directory, with the store file and the engine's files in it.
    pub fn store_in(&mut self, within: Dir, name: &str) -> PathBuf {
        let dir = self.made_dir(within, name);
        self.dirs[dir.0].files.extend(STORE_FILES);
        self.dir_path(dir)
    }

    /// Records whether `name`, in the case directory, refers to a symlink or a regular file, and returns its
    /// path. `planted` panics on a `symlink_metadata` error or any other entry type.
    pub fn planted(&mut self, name: &'static str) -> PathBuf {
        single(&self.root, OsStr::new(name));
        let path = self.root.join(name);
        let kind = match fs::symlink_metadata(&path) {
            Ok(found) if found.is_symlink() || found.is_file() => found.file_type(),
            Ok(_) => panic!(
                "the planted entry {} is no link and no regular file",
                path.display()
            ),
            Err(error) => panic!("read the planted entry {}: {error}", path.display()),
        };
        self.planted.push((name, kind));
        self.dirs[0].files.push(name);
        path
    }

    pub fn fifo(&mut self, within: Dir, name: &'static str) -> PathBuf {
        let path = self.dir_path(within).join(name);
        single(&self.dir_path(within), OsStr::new(name));
        self.dirs[within.0].files.push(name);
        let program = ["/usr/bin/mkfifo", "/bin/mkfifo"].map(Path::new);
        let program = program.into_iter().find(|at| at.is_file());
        let program = program.expect("mkfifo stands at a fixed system path");
        let made = std::process::Command::new(program).arg(&path).status();
        assert!(
            made.is_ok_and(|status| status.success()),
            "mkfifo makes the FIFO {}",
            path.display()
        );
        path
    }

    pub fn remove(self) {
        match fs::symlink_metadata(&self.root) {
            Ok(found) if found.is_dir() && (found.dev(), found.ino()) == self.identity => {}
            Ok(_) => panic!(
                "the case directory {} no longer stands as the directory the case made",
                self.root.display()
            ),
            Err(error) => panic!("read the case directory {}: {error}", self.root.display()),
        }
        for (name, kind) in &self.planted {
            let path = self.root.join(name);
            match fs::symlink_metadata(&path) {
                Ok(found) if found.file_type() == *kind => {}
                Ok(_) => panic!(
                    "the planted entry {} no longer stands as the kind of entry the case recorded",
                    path.display()
                ),
                Err(error) => panic!("read the planted entry {}: {error}", path.display()),
            }
        }
        self.clear(0, &self.root);
        if let Err(error) = fs::remove_dir(&self.root) {
            panic!("remove the case directory {}: {error}", self.root.display());
        }
    }

    /// A directory that the case or a call of the case made stands on the case directory's device and, where the
    /// filesystem reports birth times, was born no earlier than the case directory.
    fn made_in_case(&self, found: &fs::Metadata) -> bool {
        let born_in_case = |born| found.created().is_ok_and(|at| at >= born);
        found.dev() == self.identity.0 && self.born.is_none_or(born_in_case)
    }

    /// Empties `path`, the recorded directory `index`, which its caller found standing as a directory.
    fn clear(&self, index: usize, path: &Path) {
        for file in &self.dirs[index].files {
            let file = path.join(file);
            passed_over(fs::remove_file(&file), &file);
        }
        let inside = (1..self.dirs.len())
            .rev()
            .filter(|&at| self.dirs[at].parent == index);
        for child in inside {
            let dir = path.join(&self.dirs[child].name);
            match fs::symlink_metadata(&dir) {
                Ok(found) if found.is_dir() && self.made_in_case(&found) => {}
                Ok(_) => panic!(
                    "the recorded directory {} stands as no directory that the case made",
                    dir.display()
                ),
                Err(error) if error.kind() == ErrorKind::NotFound => continue,
                Err(error) => panic!("read the recorded directory {}: {error}", dir.display()),
            }
            self.clear(child, &dir);
            passed_over(fs::remove_dir(&dir), &dir);
        }
    }
}

/// A name of one entry inside `within`: one normal component, with no separator.
fn single(within: &Path, name: &OsStr) {
    let mut parts = Path::new(name).components();
    let one = matches!(
        (parts.next(), parts.next()),
        (Some(Component::Normal(part)), None) if part == name
    );
    assert!(
        one,
        "{} names no single entry inside {}",
        within.join(name).display(),
        within.display()
    );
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
