//! A single-test binary isolates the process-wide effect of `set_current_dir`.

#[path = "support/scratch.rs"]
#[allow(dead_code, reason = "each test binary uses a part of the helper")]
mod scratch;

use std::fs;
use std::path::Path;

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
    let scratch = scratch::Scratch::new(
        Path::new(env!("CARGO_TARGET_TMPDIR")),
        "relative-root",
        None,
    );
    let elsewhere = scratch.owner_dir(scratch.join("elsewhere"));
    std::env::set_current_dir(&scratch).expect("enter the test's directory");
    let at = CompartmentId::of(
        ScopeId::mint(Timestamp::from_millis(11), 1).expect("time 11 lies inside the id range"),
    );
    let hex: String = at
        .scope()
        .to_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let name = "file:x%79";
    for root in ["xy", name] {
        let root = scratch.made_dir(scratch.join(root));
        scratch.made_file(root.join("LAYOUT"));
        scratch.made_database(root.join(format!("{hex}.db")));
    }
    let decoy = FsBlobStore::create(Path::new("xy"), Durability::Full).expect("create the decoy");
    scratch.made_dir(scratch.join("xy"));
    assert_eq!(decoy.put(at, b"decoy"), Ok(ContentHash::of(b"decoy")));
    drop(decoy);
    let before = files(Path::new("xy"));
    let created = FsBlobStore::create(Path::new(name), Durability::Full).expect(name);
    scratch.made_dir(scratch.join(name));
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
    scratch.finish();
}
