//! `compare` counts records by kind and by the answer of the read. A record that the second root lacks counts
//! as `absent`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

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

/// `root` makes the fixture of the verb `root` under the case's directory `name`, at `at`.
fn root(name: &str, at: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name).join(at);
    let _ = fs::remove_dir_all(&dir);
    harness(&["scratch", text(&dir)]);
    let root = dir.join("world/root");
    harness(&["root", text(&root)]);
    root
}

fn copied(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("make the copy's directory");
    let mode = fs::metadata(from).expect("read a directory's mode");
    fs::set_permissions(to, mode.permissions()).expect("set the copy's mode");
    for entry in fs::read_dir(from).expect("read a directory").flatten() {
        let (path, target) = (entry.path(), to.join(entry.file_name()));
        if path.is_dir() {
            copied(&path, &target);
        } else {
            fs::copy(&path, &target).expect("copy a file");
        }
    }
}

#[test]
fn compare_counts_each_record_of_a_copied_root_as_the_same() {
    let whole = root("record-reads-same", "whole");
    let copy = whole.with_file_name("copy");
    copied(&whole, &copy);
    let printed = harness(&["compare", text(&whole), text(&copy)]);
    assert!(printed.starts_with("open\tOK\n"), "{printed}");
    assert!(printed.contains("count\tEvent\tsame\t2\n"), "{printed}");
    assert!(printed.contains("count\tTask\tsame\t2\n"), "{printed}");
    let other = printed.lines().filter(|line| line.starts_with("count\t"));
    let other: Vec<_> = other.filter(|line| !line.contains("\tsame\t")).collect();
    assert!(other.is_empty(), "{printed}");
    assert!(printed.ends_with("fault\trecords\tNone\n"), "{printed}");
}

#[test]
fn compare_counts_a_record_that_the_other_root_lacks_as_absent() {
    let whole = root("record-reads-absent", "whole");
    let apart = root("record-reads-absent", "apart");
    let printed = harness(&["compare", text(&whole), text(&apart)]);
    let named = printed.lines().filter(|line| line.starts_with("record\t"));
    let named: Vec<_> = named.collect();
    assert!(!named.is_empty(), "{printed}");
    assert!(
        named.iter().all(|line| line.ends_with("\tabsent")),
        "{printed}"
    );
    assert!(printed.contains("\tabsent\t"), "{printed}");
    assert!(printed.ends_with("fault\trecords\tNone\n"), "{printed}");
}
