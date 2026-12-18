//! A scratch directory of a test or a run: made new under the temporary directory and removed when dropped.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use std::{env, fs, process};

static NEXT: AtomicU64 = AtomicU64::new(0);

/// One new directory. `Drop` removes it with everything under it.
#[derive(Debug)]
pub struct Scratch {
    path: PathBuf,
}

impl Scratch {
    /// A new directory under the temporary directory whose name holds `label`, the process id, the time in
    /// nanoseconds and a counter of this process.
    ///
    /// # Panics
    ///
    /// When the directory cannot be made.
    #[must_use]
    pub fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let count = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("intake-log-{label}-{}-{nanos}-{count}", process::id());
        let path = env::temp_dir().join(name);
        fs::create_dir(&path).expect("a new scratch directory");
        Self { path }
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The path of the log file an adapter of this directory uses.
    #[must_use]
    pub fn log(&self) -> PathBuf {
        self.path.join("intake.log")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}
