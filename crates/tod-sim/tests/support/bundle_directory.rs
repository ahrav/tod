use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub(crate) fn create(parent: &Path, name: &str) -> PathBuf {
    let prefix = format!("bundles-{name}-{}", std::process::id());
    (0..16)
        .map(|nth| parent.join(format!("{prefix}-{nth}")))
        .find(|dir| match fs::create_dir(dir) {
            Ok(()) => true,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => false,
            Err(error) => panic!("{}: {error}", dir.display()),
        })
        .expect("one of 16 scratch names is free")
}
