//! A bind mount makes its mount point busy, so `Scratch::finish` reports its path and keeps the mounted contents.

#[path = "support/scratch.rs"]
#[allow(dead_code, reason = "each test binary uses a part of the helper")]
mod scratch;

use std::fs;
use std::path::Path;
use std::process::Command;

use scratch::Scratch;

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
