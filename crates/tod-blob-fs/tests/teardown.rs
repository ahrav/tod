//! `Scratch::finish` refuses, before its first unlink, a recorded directory that a mount, a link or another
//! directory replaced and a recorded directory that stands at its name with no recorded device and inode, and
//! reports its path and keeps what the directory holds. It refuses an existing parent of a recorded name that
//! the case never recorded in the same way.

#[path = "support/scratch.rs"]
#[allow(dead_code, reason = "each test binary uses a part of the helper")]
mod scratch;

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::Command;

use scratch::Scratch;
use tod_blob_fs::{Durability, FsBlobStore};

const ROLE: &str = "TOD_BLOB_FS_TEARDOWN_ROLE";
const CASE: &str = "a_teardown_leaves_a_mount_inside_the_case_and_what_it_holds";

fn base() -> &'static Path {
    Path::new(env!("CARGO_TARGET_TMPDIR"))
}

fn mounted_child() {
    let outside = Scratch::new(base(), "teardown-outside", None);
    let sentinel = outside.made_file(outside.join("sentinel"));
    fs::write(&sentinel, b"kept").expect("write the sentinel");
    let dir = Scratch::new(base(), "teardown-mounted", None);
    let sub = dir.owner_dir(dir.join("sub"));
    dir.made_file(sub.join("sentinel"));
    let bound = Command::new("mount")
        .arg("--bind")
        .arg(&*outside)
        .arg(&sub)
        .status()
        .expect("run mount");
    assert!(bound.success(), "bind the outside directory into the case");
    let case = dir.to_path_buf();
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| dir.finish()))
        .expect_err("the teardown fails on the mount point");
    let text = failed
        .downcast_ref::<String>()
        .expect("a formatted panic message");
    assert!(text.contains(&format!("{sub:?}")), "{text}");
    assert_eq!(
        fs::read(sub.join("sentinel")).expect("read the sentinel through the mount"),
        b"kept"
    );
    let unbound = Command::new("umount")
        .arg(&sub)
        .status()
        .expect("run umount");
    assert!(unbound.success(), "unmount the outside directory");
    assert_eq!(fs::read(&sentinel).expect("read the sentinel"), b"kept");
    fs::remove_dir(&sub).expect("remove the case's emptied directory");
    fs::remove_dir(&case).expect("remove the case's directory");
    outside.finish();
}

fn refused(dir: Scratch, named: &Path) {
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| dir.finish()))
        .expect_err("the teardown refuses the replaced directory");
    let text = failed
        .downcast_ref::<String>()
        .expect("a formatted panic message");
    assert!(text.contains(&format!("{named:?}")), "{text}");
}

#[test]
fn a_teardown_refuses_a_recorded_directory_that_a_link_or_another_directory_replaced() {
    for linked in [true, false] {
        let outside = Scratch::new(base(), "teardown-replaced-outside", None);
        let sentinel = outside.made_file(outside.join("sentinel"));
        fs::write(&sentinel, b"kept").expect("write the sentinel");
        let dir = Scratch::new(base(), "teardown-replaced", None);
        let sub = dir.owner_dir(dir.join("sub"));
        let recorded = dir.made_file(sub.join("sentinel"));
        fs::write(&recorded, b"inside").expect("write the recorded file");
        let moved = dir.join("moved");
        fs::rename(&sub, &moved).expect("move the recorded directory aside");
        let swapped = dir.join("swapped");
        if linked {
            std::os::unix::fs::symlink(&*outside, &sub).expect("link the name outside");
        } else {
            fs::create_dir(&swapped).expect("make another directory");
            fs::write(swapped.join("sentinel"), b"other").expect("write its file");
            fs::rename(&swapped, &sub).expect("put another directory at the name");
        }
        let case = dir.to_path_buf();
        refused(dir, &sub);
        assert_eq!(fs::read(&sentinel).expect("read the sentinel"), b"kept");
        assert_eq!(
            fs::read(sub.join("sentinel")).expect("read through the replacement"),
            if linked { &b"kept"[..] } else { &b"other"[..] }
        );
        assert_eq!(
            fs::read(moved.join("sentinel")).expect("read the moved file"),
            b"inside"
        );
        if linked {
            fs::remove_file(&sub).expect("remove the link");
        } else {
            fs::remove_file(sub.join("sentinel")).expect("remove the other file");
            fs::remove_dir(&sub).expect("remove the other directory");
        }
        fs::remove_file(moved.join("sentinel")).expect("remove the moved file");
        fs::remove_dir(&moved).expect("remove the moved directory");
        fs::remove_dir(&case).expect("remove the case's directory");
        outside.finish();
    }
}

#[test]
fn a_teardown_refuses_a_directory_recorded_while_absent_that_another_directory_replaced() {
    for recorded_again in [false, true] {
        let dir = Scratch::new(base(), "teardown-recorded-absent", None);
        let sub = dir.made_dir(dir.join("sub"));
        let database = dir.made_database(sub.join("store.db"));
        fs::create_dir(&sub).expect("make the recorded directory");
        if recorded_again {
            dir.made_dir(&sub);
        }
        fs::write(&database, b"inside").expect("write the recorded file");
        let moved = dir.join("moved");
        fs::rename(&sub, &moved).expect("move the made directory aside");
        let swapped = dir.join("swapped");
        fs::create_dir(&swapped).expect("make another directory");
        fs::write(swapped.join("store.db"), b"other").expect("write its store file");
        fs::rename(&swapped, &sub).expect("put another directory at the name");
        let case = dir.to_path_buf();
        refused(dir, &sub);
        assert_eq!(
            fs::read(sub.join("store.db")).expect("read the other directory's store file"),
            b"other"
        );
        assert_eq!(
            fs::read(moved.join("store.db")).expect("read the moved file"),
            b"inside"
        );
        for file in [sub.join("store.db"), moved.join("store.db")] {
            fs::remove_file(file).expect("remove a store file");
        }
        for made in [&sub, &moved, &case] {
            fs::remove_dir(made).expect("remove a directory of the case");
        }
    }
}

#[test]
fn a_teardown_refuses_a_store_root_recorded_before_create_made_it_and_then_replaced() {
    let dir = Scratch::new(base(), "teardown-reserved", None);
    let root = dir.made_dir(dir.join("root"));
    dir.made_file(root.join("LAYOUT"));
    drop(FsBlobStore::create(&root, Durability::Full).expect("create a store"));
    dir.made_dir(&root);
    let sibling = dir.owner_dir(dir.join("sibling"));
    let kept = dir.made_file(sibling.join("kept"));
    fs::write(&kept, b"sibling").expect("write the sibling's file");
    let moved = dir.join("moved");
    let marker = fs::read(root.join("LAYOUT")).expect("read the store's marker");
    let original = fs::symlink_metadata(&root).expect("read the store root");
    fs::rename(&root, &moved).expect("move the store root aside");
    fs::create_dir(&root).expect("put another directory at the root's name");
    fs::write(root.join("LAYOUT"), b"other").expect("write a file of the marker's name");
    let case = dir.to_path_buf();
    refused(dir, &root);
    assert_eq!(
        fs::read(root.join("LAYOUT")).expect("read the replacement's file"),
        b"other"
    );
    assert_eq!(
        fs::read(&kept).expect("read the sibling's file"),
        b"sibling"
    );
    assert_eq!(
        fs::read(moved.join("LAYOUT")).expect("read the moved root's marker"),
        marker,
        "the moved root keeps its marker's bytes"
    );
    fs::remove_file(root.join("LAYOUT")).expect("remove the replacement's file");
    fs::remove_dir(&root).expect("remove the replacement");
    let found = fs::symlink_metadata(&moved).expect("read the moved root");
    assert!(
        found.is_dir() && (found.dev(), found.ino()) == (original.dev(), original.ino()),
        "the moved name holds the store root"
    );
    fs::remove_file(moved.join("LAYOUT")).expect("remove the moved root's marker");
    fs::remove_dir(&moved).expect("remove the moved root, which holds nothing else");
    fs::remove_file(&kept).expect("remove the sibling's file");
    fs::remove_dir(&sibling).expect("remove the sibling");
    fs::remove_dir(&case).expect("remove the case's directory");
}

#[test]
fn a_teardown_leaves_a_mount_inside_the_case_and_what_it_holds() {
    if std::env::var_os(ROLE).is_some() {
        mounted_child();
        return;
    }
    let namespace = Command::new("unshare").args(["-rm", "true"]).status();
    if !namespace.is_ok_and(|status| status.success()) {
        eprintln!(
            "{CASE}: this host gives the process no user and mount namespace, so the case binds nothing"
        );
        return;
    }
    let status = Command::new("unshare")
        .arg("-rm")
        .arg(std::env::current_exe().expect("the test binary"))
        .args(["--exact", CASE, "--nocapture"])
        .env(ROLE, "mounted")
        .status()
        .expect("start the child in its namespace");
    assert!(status.success(), "the child inside the namespace succeeds");
}

#[test]
fn a_teardown_refuses_a_recorded_directory_present_with_no_recorded_identity() {
    for made_by_create in [true, false] {
        let dir = Scratch::new(base(), "teardown-unpinned", None);
        let sibling = dir.owner_dir(dir.join("a-sibling"));
        let kept = dir.made_file(sibling.join("kept"));
        fs::write(&kept, b"sibling").expect("write the sibling's file");
        let root = dir.made_dir(dir.join("root"));
        let marker = dir.made_file(root.join("LAYOUT"));
        if made_by_create {
            drop(FsBlobStore::create(&root, Durability::Full).expect("create a store"));
        } else {
            fs::create_dir(&root).expect("put a stand-in directory at the root's name");
            fs::write(&marker, b"stand-in").expect("write a file of the marker's name");
        }
        let before = fs::read(&marker).expect("read the marker");
        let case = dir.to_path_buf();
        refused(dir, &root);
        assert_eq!(fs::read(&marker).expect("read the marker"), before);
        assert_eq!(
            fs::read(&kept).expect("read the sibling's file"),
            b"sibling"
        );
        fs::remove_file(&marker).expect("remove the marker");
        fs::remove_dir(&root).expect("remove the root");
        fs::remove_file(&kept).expect("remove the sibling's file");
        fs::remove_dir(&sibling).expect("remove the sibling");
        fs::remove_dir(&case).expect("remove the case's directory");
    }
}

#[test]
fn a_teardown_refuses_an_existing_parent_the_case_never_recorded() {
    let dir = Scratch::new(base(), "teardown-unrecorded-parent", None);
    let sibling = dir.owner_dir(dir.join("a-sibling"));
    let kept = dir.made_file(sibling.join("kept"));
    fs::write(&kept, b"sibling").expect("write the sibling's file");
    let parent = dir.join("b-parent");
    fs::create_dir(&parent).expect("make a parent the case does not record");
    let inside = dir.made_file(parent.join("inside"));
    fs::write(&inside, b"inside").expect("write the file under the unrecorded parent");
    let case = dir.to_path_buf();
    refused(dir, &parent);
    assert_eq!(
        fs::read(&kept).expect("read the sibling's file"),
        b"sibling"
    );
    assert_eq!(
        fs::read(&inside).expect("read the file under the parent"),
        b"inside"
    );
    fs::remove_file(&inside).expect("remove the file under the parent");
    fs::remove_dir(&parent).expect("remove the parent");
    fs::remove_file(&kept).expect("remove the sibling's file");
    fs::remove_dir(&sibling).expect("remove the sibling");
    fs::remove_dir(&case).expect("remove the case's directory");
}
