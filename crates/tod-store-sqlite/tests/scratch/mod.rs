//! `Scratch::new` makes the case's directory under `parent`, requesting mode 0700, and panics where the name commentlint: allow(JUDGE)
//! exists; the name joins the case's name, one component whose bytes need not be UTF-8, the process id, the commentlint: allow(JUDGE)
//! time in nanoseconds and a count of this process's cases, so no two cases share one. A case records each directory and store it makes beneath that commentlint: allow(JUDGE)
//! directory by a single name inside a directory it recorded before: a name holds no separator and no parent or commentlint: allow(JUDGE)
//! current component, and a name that fails that check fails the case with the path. commentlint: allow(JUDGE)
//!
//! `remove` starts at the case's directory and goes one level in at a time. Before it touches an entry inside a commentlint: allow(JUDGE)
//! directory, it reads that directory's metadata with `symlink_metadata`, which follows no link, and requires a commentlint: allow(JUDGE)
//! directory; the case's directory must also keep the device and inode that `new` found, and each recorded commentlint: allow(JUDGE)
//! directory beneath it must stand on that device and, where the filesystem reports birth times, be born no commentlint: allow(JUDGE)
//! earlier than the case's directory. A mount of another filesystem, and a directory whose reported birth time is commentlint: allow(JUDGE)
//! earlier than the case directory's, moved or bind-mounted to a recorded name, fail the case with the path commentlint: allow(JUDGE)
//! before any unlink inside them. A directory on the same filesystem is entered where its birth time is equal to commentlint: allow(JUDGE)
//! or later than the case directory's, and where the filesystem reports no birth time for the case directory; and commentlint: allow(JUDGE)
//! a clock stepped back while the case runs can make teardown refuse a directory the case made. Inside a directory commentlint: allow(JUDGE)
//! that passes, it unlinks each recorded file by its name, removes each recorded directory inside it the same commentlint: allow(JUDGE)
//! way, the last recorded first, and then removes the directory itself with `remove_dir`, which removes an empty commentlint: allow(JUDGE)
//! directory alone. It reads no directory's entries, changes no mode and calls no recursive removal. A recorded commentlint: allow(JUDGE)
//! entry that never came to stand is passed over; an entry that stands as no directory where the case recorded commentlint: allow(JUDGE)
//! one, and any other failure, fail the case with the path, so an entry the case did not record fails the commentlint: allow(JUDGE)
//! teardown at its directory. The check and the removal are separate calls, so the guarantee covers each commentlint: allow(JUDGE)
//! directory as it stood at its check. commentlint: allow(JUDGE)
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

/// A directory the case recorded: the case's own directory, `Scratch::CASE`, or one beneath it. commentlint: allow(JUDGE)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dir(usize);

/// One recorded directory: its name inside its parent, and the files recorded inside it. commentlint: allow(JUDGE)
struct Recorded {
    name: String,
    parent: usize,
    files: Vec<&'static str>,
}

pub struct Scratch {
    root: PathBuf,
    /// `remove` requires the case's directory to keep this device and inode.
    identity: (u64, u64),
    /// The case directory's birth time, where the filesystem reports one. commentlint: allow(JUDGE)
    born: Option<SystemTime>,
    /// The case's directory first, then each directory in the order the case recorded it.
    dirs: Vec<Recorded>,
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
        }
    }

    pub fn path(&self) -> &Path {
        &self.root
    }

    /// The path of `dir`: the case's directory joined with each recorded name down to `dir`. commentlint: allow(JUDGE)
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

    /// Records `name` inside `within` as a directory that another call makes, such as `create`, and returns it. commentlint: allow(JUDGE)
    pub fn made_dir(&mut self, within: Dir, name: &str) -> Dir {
        single(&self.dir_path(within), OsStr::new(name));
        self.dirs.push(Recorded {
            name: name.to_owned(),
            parent: within.0,
            files: Vec::new(),
        });
        Dir(self.dirs.len() - 1)
    }

    /// Records `name` inside the case's directory as a store directory, with the store file and the engine's commentlint: allow(JUDGE)
    /// files in it, and returns its path. commentlint: allow(JUDGE)
    pub fn store(&mut self, name: &str) -> PathBuf {
        self.store_in(Self::CASE, name)
    }

    /// Records `name` inside `within` as a store directory, with the store file and the engine's files in it. commentlint: allow(JUDGE)
    pub fn store_in(&mut self, within: Dir, name: &str) -> PathBuf {
        let dir = self.made_dir(within, name);
        self.dirs[dir.0].files.extend(STORE_FILES);
        self.dir_path(dir)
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
        self.clear(0, &self.root);
        if let Err(error) = fs::remove_dir(&self.root) {
            panic!("remove the case directory {}: {error}", self.root.display());
        }
    }

    /// A directory that the case or a call of the case made stands on the case directory's device and, where the commentlint: allow(JUDGE)
    /// filesystem reports birth times, was born no earlier than the case directory. commentlint: allow(JUDGE)
    fn made_in_case(&self, found: &fs::Metadata) -> bool {
        let born_in_case = |born| found.created().is_ok_and(|at| at >= born);
        found.dev() == self.identity.0 && self.born.is_none_or(born_in_case)
    }

    /// Empties `path`, the recorded directory `index`, which its caller found standing as a directory. commentlint: allow(JUDGE)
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

/// A name of one entry inside `within`: one normal component, with no separator. commentlint: allow(JUDGE)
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
