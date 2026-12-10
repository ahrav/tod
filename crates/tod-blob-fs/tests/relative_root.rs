//! A single-test binary isolates the process-wide effect of `set_current_dir`.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use tod_blob_fs::{Durability, FsBlobStore};
use tod_core::ports::blob_store::BlobStore;
use tod_core::records::{CompartmentId, ContentHash, ScopeId, Timestamp};

fn files(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut found: Vec<(String, Vec<u8>)> = fs::read_dir(dir)
        .expect("read a root")
        .map(|entry| {
            let entry = entry.expect("read an entry");
            let bytes = fs::read(entry.path()).expect("read a root file");
            (entry.file_name().to_string_lossy().into_owned(), bytes)
        })
        .collect();
    found.sort();
    found
}

#[test]
fn a_relative_root_named_like_a_uri_holds_its_own_store() {
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("a time after the epoch")
        .as_nanos();
    let run = format!("blob-relative-root-{}-{since}", std::process::id());
    let scratch = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(run);
    fs::create_dir(&scratch).expect("make the test's own directory");
    fs::set_permissions(&scratch, fs::Permissions::from_mode(0o700)).expect("set 0700");
    let elsewhere = scratch.join("elsewhere");
    fs::create_dir(&elsewhere).expect("make a second directory");
    std::env::set_current_dir(&scratch).expect("enter the test's directory");
    let at = CompartmentId::of(
        ScopeId::mint(Timestamp::from_millis(11), 1).expect("time 11 lies inside the id range"),
    );
    let decoy = FsBlobStore::create(Path::new("xy"), Durability::Full).expect("create the decoy");
    assert_eq!(decoy.put(at, b"decoy"), Ok(ContentHash::of(b"decoy")));
    drop(decoy);
    let before = files(Path::new("xy"));
    let name = "file:x%79";
    let created = FsBlobStore::create(Path::new(name), Durability::Full).expect(name);
    std::env::set_current_dir(&elsewhere).expect("move away before the first put");
    assert_eq!(created.put(at, b"own"), Ok(ContentHash::of(b"own")));
    drop(created);
    std::env::set_current_dir(&scratch).expect("enter the test's directory again");
    let opened = FsBlobStore::open(Path::new(name)).expect(name);
    std::env::set_current_dir(&elsewhere).expect("move away before the first get");
    assert_eq!(
        opened.get(at, &ContentHash::of(b"own")),
        Ok(Some(b"own".to_vec()))
    );
    drop(opened);
    let literal = scratch.join(name);
    assert!(
        files(&literal)
            .iter()
            .any(|(file, _)| file.ends_with(".db")),
        "the literal root holds the compartment's file"
    );
    assert_eq!(files(&scratch.join("xy")), before, "the decoy is unchanged");
    std::env::set_current_dir(env!("CARGO_TARGET_TMPDIR")).expect("leave the test's directory");
    fs::remove_dir_all(&scratch).expect("remove the test's directory");
}
