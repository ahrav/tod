//! A case's scratch directory. `Scratch::new` makes a new directory under the parent the caller names, with a
//! call that fails where the name exists. The case records each file and directory it or a call of it makes
//! inside, by path. `remove` unlinks each recorded file, removes each recorded directory with the
//! non-recursive call, the last recorded first, and then removes the case's directory: it reads no directory's
//! entries and calls no recursive removal, so an entry the case did not record fails the teardown. A failed
//! check panics before `remove`, which leaves the directory in place.
//!
//! The caller supplies a trusted, stable parent. The case is the sole owner of its tree and stops its
//! workers before teardown. Ancestors may change between registration and removal, but must remain
//! stable during each call: the directory checks and the unlink are separate filesystem operations.
#![allow(
    dead_code,
    reason = "each test binary takes the part of the module it needs"
)]

use std::fs::{self, DirBuilder};
use std::io::ErrorKind;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// The suffixes of the engine's files beside a database file: the write-ahead log, its shared-memory index
/// and the rollback journal.
pub const ENGINE_SUFFIXES: [&str; 3] = ["-wal", "-shm", "-journal"];

pub struct Scratch {
    root: PathBuf,
    files: Vec<PathBuf>,
    dirs: Vec<PathBuf>,
}

impl Scratch {
    /// `new` makes `parent/<name>-<process id>-<nanoseconds>-<count>` with mode 0700, and panics where it exists.
    pub fn new(parent: &Path, name: &str) -> Self {
        static MADE: AtomicU64 = AtomicU64::new(0);
        let mut parts = Path::new(name).components();
        assert!(
            matches!(
                (parts.next(), parts.next()),
                (Some(Component::Normal(part)), None) if part == std::ffi::OsStr::new(name)
            ),
            "the case name {name} is one plain component"
        );
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("a time after the epoch")
            .as_nanos();
        let count = MADE.fetch_add(1, Ordering::Relaxed);
        let root = parent.join(format!("{name}-{}-{nanos}-{count}", std::process::id()));
        if let Err(error) = DirBuilder::new().mode(0o700).create(&root) {
            panic!("make the new directory {}: {error}", root.display());
        }
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).expect("set the case's mode");
        Self {
            root,
            files: Vec::new(),
            dirs: Vec::new(),
        }
    }

    pub fn path(&self) -> &Path {
        &self.root
    }

    /// Records `path`, inside the case's directory, as a directory, and returns it.
    pub fn dir(&mut self, path: impl Into<PathBuf>) -> PathBuf {
        let path = self.inside(&path.into());
        self.dirs.push(path.clone());
        path
    }

    /// Records `path`, inside the case's directory, as a file, and returns it.
    pub fn file(&mut self, path: impl Into<PathBuf>) -> PathBuf {
        let path = self.inside(&path.into());
        self.files.push(path.clone());
        path
    }

    /// Records `path` as a database file, with the engine's files beside it, and returns it.
    pub fn database(&mut self, path: impl Into<PathBuf>) -> PathBuf {
        let path = self.file(path);
        for suffix in ENGINE_SUFFIXES {
            let mut name = path.clone().into_os_string();
            name.push(suffix);
            self.file(name);
        }
        path
    }

    /// Records `name` inside the case's directory as a spool's directory, with `spool.db` and the engine's
    /// files in it, and returns the directory's path.
    pub fn spool(&mut self, name: &str) -> PathBuf {
        let dir = self.dir(self.root.join(name));
        self.file(dir.join("spool.lock"));
        self.database(dir.join("spool.db"));
        dir
    }

    pub fn image(&mut self, spool: &Path, log: u64, name: &str) -> PathBuf {
        use std::io::Read;
        let dir = self.spool(name);
        DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .expect("make the image's directory");
        let main = fs::read(spool.join("spool.db")).expect("read the spool file");
        let mut files = vec![("spool.lock", Vec::new()), ("spool.db", main)];
        match fs::File::open(spool.join("spool.db-wal")) {
            Ok(found) => {
                let mut prefix = Vec::new();
                let read = found.take(log).read_to_end(&mut prefix);
                read.expect("read the log's prefix");
                files.push(("spool.db-wal", prefix));
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => panic!("open the log: {error}"),
        }
        for (file, bytes) in files {
            fs::write(dir.join(file), bytes).expect("write the image's file");
            fs::set_permissions(dir.join(file), fs::Permissions::from_mode(0o600))
                .expect("set the file's mode");
        }
        dir
    }

    pub fn remove(self) {
        for file in self.files.iter().rev() {
            passed_over(fs::remove_file(self.inside(file)), file);
        }
        for dir in self.dirs.iter().rev() {
            passed_over(fs::remove_dir(self.inside(dir)), dir);
        }
        if let Err(error) = fs::remove_dir(&self.root) {
            panic!("remove the case directory {}: {error}", self.root.display());
        }
    }

    fn inside(&self, path: &Path) -> PathBuf {
        let rest = path
            .strip_prefix(&self.root)
            .expect("a path under the case");
        assert!(!rest.as_os_str().is_empty(), "a path below the case root");
        let mut checked = self.root.clone();
        for part in rest.components() {
            let Component::Normal(name) = part else {
                panic!("{} must contain only plain components", rest.display());
            };
            match fs::symlink_metadata(&checked) {
                Ok(meta) => assert!(meta.is_dir(), "{} must be a directory", checked.display()),
                // Cases also record expected files before their directories exist.
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Err(error) => panic!("inspect {}: {error}", checked.display()),
            }
            checked.push(name);
        }
        checked
    }
}

/// A recorded entry that never came to stand is passed over.
fn passed_over(removed: std::io::Result<()>, path: &Path) {
    match removed {
        Ok(()) => {}
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => panic!("remove {}: {error}", path.display()),
    }
}
