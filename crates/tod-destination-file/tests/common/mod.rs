use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

pub fn scratch_dir(parent: &Path, case: &str) -> PathBuf {
    let pid = std::process::id();
    let mut count = 0_u64;
    loop {
        let dir = parent.join(format!("tod-destination-file-{case}-{pid}-{count}"));
        match fs::create_dir(&dir) {
            Ok(()) => return dir,
            Err(error) if error.kind() == ErrorKind::AlreadyExists => count += 1,
            Err(error) => panic!("make the new directory {dir:?}: {error}"),
        }
    }
}
