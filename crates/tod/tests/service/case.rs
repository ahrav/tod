#![allow(
    dead_code,
    reason = "each test binary takes the part of the fixture it needs"
)]

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use tod::stores::Scratch;

#[path = "root.rs"]
mod root;
pub use root::*;

pub const LINE: [&str; 10] = [
    "--mode",
    "shadow",
    "--bind",
    "127.0.0.1",
    "--port",
    "0",
    "--destination",
    "private",
    "--region",
    "test-1",
];

pub const DEADLINE: Duration = Duration::from_secs(60);

pub struct Case {
    dir: PathBuf,
    made: (u64, u64),
}

impl Case {
    pub fn new(name: &str) -> Self {
        let root =
            fs::canonicalize(env!("CARGO_TARGET_TMPDIR")).expect("the scratch root resolves");
        let scratch = Scratch::new(&root, name).expect("a new case directory");
        let dir = scratch.path().to_path_buf();
        let made = fs::symlink_metadata(&dir).expect("the case directory reads");
        Self {
            dir,
            made: (made.dev(), made.ino()),
        }
    }

    pub fn root(&self) -> &Path {
        &self.dir
    }

    pub fn layout(&self) -> tod::serve::layout::Layout {
        tod::serve::layout::Layout::new(self.root()).expect("the case root resolves")
    }

    pub fn finish(self) {
        self.unreplaced();
        fs::remove_dir_all(&self.dir).expect("the case's directory is removed");
    }

    pub fn finish_empty(self, child: &str) {
        self.unreplaced();
        let inner = self.dir.join(child);
        fs::remove_dir(&inner).expect("the case's one directory is empty and removed");
        self.finish_vacant();
    }

    pub fn finish_vacant(self) {
        self.unreplaced();
        fs::remove_dir(&self.dir).expect("the case's directory is empty and removed");
    }

    fn unreplaced(&self) {
        let found = fs::symlink_metadata(&self.dir).expect("the case directory reads");
        assert!(
            found.is_dir() && (found.dev(), found.ino()) == self.made,
            "{} is another directory than the one the case made",
            self.dir.display()
        );
    }
}

pub fn inode(path: &Path) -> u64 {
    fs::symlink_metadata(path).expect("the name reads").ino()
}

pub fn listing(dir: &Path) -> Vec<(String, u64)> {
    let mut names: Vec<(String, u64)> = fs::read_dir(dir)
        .expect("a listing")
        .map(|entry| {
            let entry = entry.expect("an entry");
            let name = entry.file_name().into_string().expect("a UTF-8 name");
            (name, inode(&entry.path()))
        })
        .collect();
    names.sort();
    names
}
