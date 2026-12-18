use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// `scratch_dir` tries up to `ATTEMPTS` names per call, leaving occupied paths untouched.
const ATTEMPTS: u32 = 16;

pub fn scratch_dir(parent: &Path, case: &str) -> PathBuf {
    let pid = std::process::id();
    for count in 0..ATTEMPTS {
        let dir = parent.join(format!("tod-destination-file-{case}-{pid}-{count}"));
        match fs::create_dir(&dir) {
            Ok(()) => return dir,
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => panic!("make the new directory {dir:?}: {error}"),
        }
    }
    panic!("each of the {ATTEMPTS} names of the case {case} stands under {parent:?}")
}
