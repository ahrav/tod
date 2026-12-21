//! `payloads` reads each event's payload by its hash and counts the blob store's answer as whole, absent or a
//! mismatch. For each event, `parts` counts a stored payload as `read` and a payload that was never stored as
//! `Trace(MissingPart(0))`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use tod_core::ports::blob_store::BlobStore;
use tod_core::records::{CompartmentId, ScopeId, Timestamp};

const EXE: &str = env!("CARGO_BIN_EXE_tod-syncfault");

fn harness(args: &[&str]) -> String {
    let output = Command::new(EXE)
        .args(args)
        .output()
        .expect("start the harness");
    assert!(
        output.status.success(),
        "{args:?} ended with {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn text(path: &Path) -> &str {
    path.to_str().expect("a UTF-8 path")
}

/// The fixture's two events name the hashes of `ci` and `mail`; its blob store holds neither payload.
fn root(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&dir);
    harness(&["scratch", text(&dir)]);
    let root = dir.join("world/root");
    harness(&["root", text(&root)]);
    root
}

/// `stored` puts `ci` into the compartment of the fixture's scope and returns the compartment's file.
fn stored(root: &Path) -> PathBuf {
    let scope = ScopeId::mint(Timestamp::from_millis(1), 7).expect("an id time inside the range");
    let stores = tod::stores::open(root).expect("open the root's stores");
    stores
        .blobs
        .put(CompartmentId::of(scope), b"ci")
        .expect("put the payload");
    drop(stores);
    let entries = fs::read_dir(root.join("blobs")).expect("read the blob store's directory");
    let mut files = entries.flatten().map(|entry| entry.path());
    files
        .find(|path| path.extension().is_some_and(|kind| kind == "db"))
        .expect("the compartment's file")
}

#[test]
fn payloads_answers_absent_for_each_event_whose_payload_was_never_put() {
    let printed = harness(&["payloads", text(&root("payload-reads-absent"))]);
    assert!(printed.starts_with("open\tOK\n"), "{printed}");
    assert!(
        printed.contains("payloads\twhole=0\tabsent=2\tother=0\n"),
        "{printed}"
    );
    assert!(printed.contains("count\tEvent\tabsent\t2\n"), "{printed}");
    assert!(printed.contains("fault\tblobs\tNone\n"), "{printed}");
}

#[test]
fn payloads_answers_whole_for_a_stored_payload() {
    let root = root("payload-reads-whole");
    stored(&root);
    let printed = harness(&["payloads", text(&root)]);
    assert!(
        printed.contains("payloads\twhole=1\tabsent=1\tother=0\n"),
        "{printed}"
    );
    assert!(printed.contains("count\tEvent\twhole\t1\n"), "{printed}");
}

#[test]
fn payloads_answers_a_mismatch_for_a_payload_whose_stored_bytes_changed() {
    let root = root("payload-reads-mismatch");
    let file = stored(&root);
    let connection = rusqlite::Connection::open(&file).expect("open the compartment's file");
    let changed = connection
        .execute("UPDATE blob SET data = x'00'", [])
        .expect("change the stored bytes");
    assert_eq!(changed, 1, "the compartment holds the one payload");
    drop(connection);
    let printed = harness(&["payloads", text(&root)]);
    assert!(
        printed.contains("payloads\twhole=0\tabsent=1\tother=1\n"),
        "{printed}"
    );
    assert!(printed.contains("count\tEvent\tmismatch\t1\n"), "{printed}");
    assert!(
        printed.contains("the stored bytes do not match their hash"),
        "{printed}"
    );
    assert!(printed.contains("fault\tblobs\tNone\n"), "{printed}");
}

#[test]
fn parts_answers_a_missing_part_for_each_event_whose_payload_was_never_put() {
    let printed = harness(&["parts", text(&root("payload-parts-absent"))]);
    assert!(printed.starts_with("open\tOK\n"), "{printed}");
    assert!(
        printed.contains("count\tTrace(MissingPart(0))\t2\n"),
        "{printed}"
    );
    assert!(printed.ends_with("fault\tblobs\tNone\n"), "{printed}");
}

#[test]
fn parts_counts_a_stored_payload_as_read() {
    let root = root("payload-parts-read");
    stored(&root);
    let printed = harness(&["parts", text(&root)]);
    assert!(printed.contains("count\tread\t1\n"), "{printed}");
    assert!(
        printed.contains("count\tTrace(MissingPart(0))\t1\n"),
        "{printed}"
    );
    let entries = tod::stores::open(&root).expect("open the root's stores");
    let kept = entries.blobs.get(
        CompartmentId::of(ScopeId::mint(Timestamp::from_millis(1), 7).expect("an id")),
        &tod_core::records::ContentHash::of(b"mail"),
    );
    assert_eq!(kept, Ok(None), "the verb puts no payload");
}
