use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;

use crate::files::Files;

pub struct Disk {
    pub dir: PathBuf,
}

impl Disk {
    pub fn made(tag: &str) -> std::io::Result<Disk> {
        let base = std::env::temp_dir();
        let dir = base.join(format!("retrieval-wire-{tag}-{}", std::process::id()));
        fs::create_dir(&dir)?;
        Ok(Disk { dir })
    }

    pub fn removed(self) {
        fs::remove_dir_all(&self.dir).ok();
    }
}

impl Files for Disk {
    fn read(&mut self, name: &str) -> Option<Vec<u8>> {
        fs::read(self.dir.join(name)).ok()
    }

    fn list(&mut self) -> Vec<String> {
        let entries = fs::read_dir(&self.dir).into_iter().flatten().flatten();
        let mut names: Vec<String> = entries
            .filter_map(|entry| entry.file_name().into_string().ok())
            .collect();
        names.sort_unstable();
        names
    }

    fn cut(&mut self, name: &str) {
        File::create(self.dir.join(name)).ok();
    }

    fn append(&mut self, name: &str, bytes: &[u8]) {
        let mut file = OpenOptions::new();
        file.append(true).create(true);
        if let Ok(mut file) = file.open(self.dir.join(name)) {
            file.write_all(bytes).ok();
        }
    }

    fn sync(&mut self, name: &str) {
        if let Ok(file) = File::open(self.dir.join(name)) {
            file.sync_all().ok();
        }
    }

    fn rename(&mut self, from: &str, to: &str) {
        fs::rename(self.dir.join(from), self.dir.join(to)).ok();
    }

    fn sync_dir(&mut self) {
        if let Ok(dir) = File::open(&self.dir) {
            dir.sync_all().ok();
        }
    }

    fn create_new(&mut self, name: &str) -> bool {
        let mut file = OpenOptions::new();
        file.write(true).create_new(true);
        file.open(self.dir.join(name)).is_ok()
    }

    fn remove(&mut self, name: &str) {
        fs::remove_file(self.dir.join(name)).ok();
    }
}
