//! Scratch directories of the tests and the comparison, under the system's temporary directory.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use std::{env, fs, process};

static NEXT: AtomicU64 = AtomicU64::new(0);

/// A new, empty directory. Dropping the value removes the directory with its content.
#[derive(Debug)]
pub struct Scratch {
    path: PathBuf,
}

impl Scratch {
    /// Makes a directory under `env::temp_dir()` whose name holds `label`, the process id, the time in
    /// nanoseconds and a count.
    ///
    /// # Panics
    ///
    /// Where the directory cannot be made.
    #[must_use]
    pub fn new(label: &str) -> Self {
        let count = NEXT.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let name = format!("blob-dir-{label}-{}-{nanos}-{count}", process::id());
        let path = env::temp_dir().join(name);
        fs::create_dir(&path).expect("a new scratch directory");
        Self { path }
    }

    /// The directory's path.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}
