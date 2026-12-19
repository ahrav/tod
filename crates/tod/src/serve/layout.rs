use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::stores;

pub const HEALTH: &str = "health.json";
pub const HEALTH_NEW: &str = "health.json.new";
pub const DATA: &str = "data";
pub const CLIENT: &str = "client";
pub const SPOOL: &str = "spool";
pub const SINK: &str = "sink.jsonl";
pub const LEFTOVERS: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    tod: PathBuf,
    health: PathBuf,
    health_new: PathBuf,
    data: PathBuf,
    client: PathBuf,
}

impl Layout {
    pub fn new(root: &Path) -> io::Result<Self> {
        let tod = stores::resolve(&root.join("var/tod"))?;
        Ok(Self {
            health: tod.join(HEALTH),
            health_new: tod.join(HEALTH_NEW),
            data: tod.join(DATA),
            client: tod.join(CLIENT),
            tod,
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

    pub fn make(&self) -> io::Result<()> {
        self.made().map_err(|(_, error)| error)
    }

    /// `made` pairs a missing-parent error with `self.tod()`, a `run_user` error with `None`, and a
    /// `make_owned_dir` error with its target path.
    pub fn made(&self) -> Result<(), (Option<&Path>, io::Error)> {
        let var = self
            .tod
            .parent()
            .ok_or((Some(self.tod()), io::ErrorKind::InvalidInput.into()))?;
        let uid = stores::run_user().map_err(|error| (None, error))?;
        stores::make_owned_dir(var, uid).map_err(|error| (Some(var), error))?;
        stores::make_owned_dir(&self.tod, uid).map_err(|error| (Some(self.tod()), error))
    }

    pub fn make_client(&self) -> io::Result<()> {
        self.make()?;
        stores::make_owned_dir(&self.client, stores::run_user()?)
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
