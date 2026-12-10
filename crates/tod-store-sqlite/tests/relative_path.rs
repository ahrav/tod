//! A single-test binary isolates the process-wide effect of `set_current_dir`.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tod_store_sqlite::{FILE_NAME, SqliteStore, system_clock};

fn bytes(dir: &Path) -> Vec<u8> {
    let path = dir.join(FILE_NAME);
    assert!(
        fs::symlink_metadata(&path)
            .expect("stat a store file")
            .is_file(),
        "{path:?} is a regular file"
    );
    fs::read(path).expect("read a store file")
}

#[test]
fn a_relative_directory_named_like_a_uri_holds_its_own_store() {
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("a time after the epoch")
        .as_nanos();
    let run = format!("relative-path-{}-{since}", std::process::id());
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(run);
    fs::create_dir(&root).expect("make the test's own directory");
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
