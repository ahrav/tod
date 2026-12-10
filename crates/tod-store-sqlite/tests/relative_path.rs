//! A single-test binary isolates the process-wide effect of `set_current_dir`.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tod_store_sqlite::{FILE_NAME, SqliteStore, system_clock};

fn bytes(dir: &Path) -> Vec<u8> {
    fs::read(dir.join(FILE_NAME)).expect("read a store file")
}

#[test]
fn a_relative_directory_named_like_a_uri_holds_its_own_store() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("relative-path");
    if root.exists() {
        fs::remove_dir_all(&root).expect("remove an earlier run's directory");
    }
    fs::create_dir_all(&root).expect("make the test's directory");
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).expect("set 0700");
    std::env::set_current_dir(&root).expect("enter the test's directory");
    let clock = || -> tod_store_sqlite::HostClock { Arc::new(system_clock) };
    drop(SqliteStore::create(Path::new("xy"), clock()).expect("create the decoy store"));
    let decoy = bytes(Path::new("xy"));
    for name in ["file:x%79", "file:z?mode=ro"] {
        let dir = Path::new(name);
        drop(SqliteStore::create(dir, clock()).expect(name));
        drop(SqliteStore::open(dir, clock()).expect(name));
        assert!(bytes(dir).len() > 1, "{name} holds its own store");
        assert_eq!(
            bytes(Path::new("xy")),
            decoy,
            "{name} left the decoy unchanged"
        );
    }
    std::env::set_current_dir(env!("CARGO_TARGET_TMPDIR")).expect("leave the test's directory");
    fs::remove_dir_all(&root).expect("remove the test's directory");
}
