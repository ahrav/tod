use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

pub const HEALTH: &str = "health.json";
pub const HEALTH_NEW: &str = "health.json.new";
pub const DATA: &str = "data";
pub const SPOOL: &str = "spool";
pub const SINK: &str = "sink.jsonl";
pub const LEFTOVERS: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    pub tod: PathBuf,
    pub health: PathBuf,
    pub health_new: PathBuf,
    pub data: PathBuf,
}

impl Layout {
    pub fn new(root: &Path) -> Self {
        let tod = root.join("var").join("tod");
        Self {
            health: tod.join(HEALTH),
            health_new: tod.join(HEALTH_NEW),
            data: tod.join(DATA),
            tod,
        }
    }

    pub fn make(&self) -> io::Result<()> {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.tod)
    }

    pub fn leftovers(&self) -> io::Result<usize> {
        let kept = [DATA, HEALTH, HEALTH_NEW];
        let mut count = 0;
        for entry in fs::read_dir(&self.tod)? {
            let name = entry?.file_name();
            count += usize::from(!kept.iter().any(|kept| name == *kept));
        }
        Ok(count)
    }
}
