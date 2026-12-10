//! Tests use `remove_tree` to clean up directories they create under `CARGO_TARGET_TMPDIR`.

use std::fs;
use std::path::{Path, PathBuf};

/// Decodes the octal escapes that `/proc/self/mountinfo` writes in a path (space, tab, newline and backslash),
/// with backslash last so the decoded backslash stays literal.
pub fn unescape(field: &str) -> String {
    field
        .replace("\\040", " ")
        .replace("\\011", "\t")
        .replace("\\012", "\n")
        .replace("\\134", "\\")
}

/// `mount_under` returns the first mount point at or below `dir` in a `/proc/self/mountinfo`-format table.
pub fn mount_under(table: &str, dir: &Path) -> Option<PathBuf> {
    table
        .lines()
        .filter_map(|line| line.split(' ').nth(4))
        .map(|field| PathBuf::from(unescape(field)))
        .find(|point| point.starts_with(dir))
}

/// Removes `dir`, a directory the test made. A symbolic link at `dir` and a mount at or below it stop the commentlint: allow(JUDGE)
/// removal, and the path removed is `dir` itself under its resolved parent. commentlint: allow(JUDGE)
pub fn remove_tree(dir: &Path) {
    let entry = fs::symlink_metadata(dir).expect("read the directory's own entry");
    assert!(
        entry.file_type().is_dir(),
        "a test directory is a directory and no link: {}",
        dir.display()
    );
    let parent =
        fs::canonicalize(dir.parent().expect("a parent directory")).expect("resolve the parent");
    let real = parent.join(dir.file_name().expect("a directory name"));
    let table = fs::read_to_string("/proc/self/mountinfo").expect("read the mount table");
    let mount = mount_under(&table, &real);
    assert_eq!(mount, None, "a mount stands at or under {}", real.display());
    fs::remove_dir_all(&real).expect("remove the test directory");
}

#[test]
fn a_mount_at_or_under_the_directory_stops_the_removal() {
    let dir = Path::new("/scratch/case 1");
    let line =
        |point: &str| format!("36 35 98:0 / {point} rw,noatime master:1 - ext3 /dev/root rw");
    let cases = [
        ("/scratch/case\\0401", Some("/scratch/case 1")),
        ("/scratch/case\\0401/inner", Some("/scratch/case 1/inner")),
        ("/scratch/case\\04010", None),
        ("/scratch/case\\0402", None),
        ("/scratch", None),
    ];
    for (point, found) in cases {
        let table = format!("{}\n{}", line("/"), line(point));
        assert_eq!(
            mount_under(&table, dir),
            found.map(PathBuf::from),
            "{point}"
        );
    }
    assert_eq!(unescape("a\\011b\\012c\\134040"), "a\tb\nc\\040");
}

#[test]
fn a_link_at_the_directory_leaves_its_target() {
    let root =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("cleanup-link-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let target = root.join("target");
    fs::create_dir_all(&target).expect("make the link's target");
    fs::write(target.join("sentinel"), b"kept").expect("write the sentinel");
    let link = root.join("case");
    std::os::unix::fs::symlink(&target, &link).expect("plant the link");
    let refused = std::panic::catch_unwind(|| remove_tree(&link));
    assert!(refused.is_err(), "a link at the case path is refused");
    assert_eq!(
        fs::read(target.join("sentinel")).expect("the sentinel"),
        b"kept"
    );
    fs::remove_dir_all(&root).expect("remove the fixture");
}
