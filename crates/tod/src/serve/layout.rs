use std::error::Error;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::stores;

pub const HEALTH: &str = "health.json";
pub const TOD: &str = "var/tod";
pub const HEALTH_NEW: &str = "health.json.new";
pub const DATA: &str = "data";
pub const CLIENT: &str = "client";
pub const SPOOL: &str = "spool";
pub const SINK: &str = "sink.jsonl";
pub const LEFTOVERS: usize = 8;

/// `serves` strips trailing separators and interior `.` components from `dir`, then answers whether the result
/// is a directory that holds an entry `SPOOL` or `SINK`, by `fs::symlink_metadata` alone.
#[must_use]
pub fn serves(dir: &Path) -> bool {
    let dir: PathBuf = dir.components().collect();
    let entry = |name| fs::symlink_metadata(dir.join(name)).is_ok();
    fs::symlink_metadata(&dir).is_ok_and(|found| found.is_dir()) && (entry(SPOOL) || entry(SINK))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    tod: PathBuf,
    health: PathBuf,
    health_new: PathBuf,
    data: PathBuf,
    client: PathBuf,
    user: u32,
}

impl Layout {
    /// `make` and `make_client` use the UID that `new` obtains from `stores::run_user`.
    pub fn new(root: &Path) -> io::Result<Self> {
        let tod = stores::resolve(&root.join(TOD))?;
        Ok(Self {
            health: tod.join(HEALTH),
            health_new: tod.join(HEALTH_NEW),
            data: tod.join(DATA),
            client: tod.join(CLIENT),
            tod,
            user: stores::run_user()
                .map_err(|error| io::Error::new(error.kind(), Unread(error)))?,
        })
    }

    #[must_use]
    pub fn tod(&self) -> &Path {
        &self.tod
    }

    #[must_use]
    pub fn health(&self) -> &Path {
        &self.health
    }

    #[must_use]
    pub fn health_new(&self) -> &Path {
        &self.health_new
    }

    #[must_use]
    pub fn data(&self) -> &Path {
        &self.data
    }

    /// The home of the platform's client.
    #[must_use]
    pub fn client(&self) -> &Path {
        &self.client
    }

    #[must_use]
    pub const fn user(&self) -> u32 {
        self.user
    }

    pub fn make(&self) -> io::Result<()> {
        self.made().map_err(|(_, error)| error)
    }

    /// `made` pairs a missing-parent error with `self.tod()` and a `make_owned_dir` error with its target
    /// path.
    pub fn made(&self) -> Result<(), (&Path, io::Error)> {
        let var = self
            .tod
            .parent()
            .ok_or((self.tod(), io::ErrorKind::InvalidInput.into()))?;
        stores::make_owned_dir(var, self.user).map_err(|error| (var, error))?;
        stores::make_owned_dir(&self.tod, self.user).map_err(|error| (self.tod(), error))
    }

    pub fn make_client(&self) -> io::Result<()> {
        self.make()?;
        stores::make_owned_dir(&self.client, self.user)
    }

    pub fn leftovers(&self) -> io::Result<usize> {
        let kept = [DATA, HEALTH, HEALTH_NEW, CLIENT];
        let mut count = 0;
        for entry in fs::read_dir(&self.tod)? {
            let name = entry?.file_name();
            count += usize::from(!kept.iter().any(|kept| name == *kept));
        }
        Ok(count)
    }

    /// `crowded` counts entries in `self.tod` other than `DATA`, `HEALTH`, `HEALTH_NEW`, and `CLIENT` toward
    /// `LEFTOVERS`. It returns `Some("<count> entries beside data, at the bound of <LEFTOVERS>")` for a count at or
    /// above `LEFTOVERS` and `None` below `LEFTOVERS`. `crowded` propagates errors from `self.leftovers()`.
    pub fn crowded(&self) -> io::Result<Option<String>> {
        let count = self.leftovers()?;
        let text = || format!("{count} entries beside data, at the bound of {LEFTOVERS}");
        Ok((count >= LEFTOVERS).then(text))
    }

    #[must_use]
    pub fn beside(data: &Path) -> Option<String> {
        let layout = Self::new(data.ancestors().nth(3)?).ok()?;
        let absolute = std::path::absolute(data).ok()?;
        let same = absolute.components().eq(layout.data().components());
        let gone = |error: io::Error| error.kind() == io::ErrorKind::NotFound;
        (same && fs::symlink_metadata(layout.data()).is_err_and(gone)).then_some(())?;
        let text = layout.crowded().ok()??;
        Some(format!("{}: {text}", layout.tod().display()))
    }
}

#[derive(Debug)]
struct Unread(io::Error);

impl fmt::Display for Unread {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl Error for Unread {}

/// `unread` returns true when `Layout::new` propagates a `stores::run_user` error.
pub(super) fn unread(error: &io::Error) -> bool {
    error.get_ref().is_some_and(|inner| inner.is::<Unread>())
}
