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
        let var = self.tod.parent().ok_or(io::ErrorKind::InvalidInput)?;
        let uid = stores::run_user()?;
        stores::make_owned_dir(var, uid)?;
        stores::make_owned_dir(&self.tod, uid)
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
}
