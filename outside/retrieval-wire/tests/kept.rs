use std::path::PathBuf;
use std::process::Command;

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("kept-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("the target directory takes a directory");
    dir
}

fn kept(args: &[&str]) -> Vec<String> {
    let output = Command::new(env!("CARGO_BIN_EXE_kept"))
        .args(args)
        .output()
        .expect("the program starts");
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(
        output.status.success(),
        "kept {args:?} ends with success: {text}"
    );
    let last = text.lines().last().unwrap_or_default();
    last.split('\t').map(str::to_owned).collect()
}

#[test]
fn each_mode_makes_its_writes_and_its_opens() {
    let root = scratch("modes");
    let dir = root.to_str().expect("a path of text");
    let rows = [
        ("store", "never", "0", "0"),
        ("store", "beside", "2", "0"),
        ("store", "again", "2", "0"),
        ("store", "twice", "2", "2"),
        ("spool", "never", "0", "0"),
        ("spool", "again", "2", "0"),
        ("spool", "twice", "2", "2"),
    ];
    for (what, open, opens, seconds) in rows {
        let every = if open == "never" { "0" } else { "20" };
        let row = kept(&[what, dir, "60", every, open, "none"]);
        assert_eq!(row.len(), 25, "{what} {open}: the row's cells: {row:?}");
        assert_eq!(
            (row[1].as_str(), row[4].as_str()),
            (what, "60"),
            "{what} {open}: the writes"
        );
        let (lengthen, inside): (u64, u64) = (
            row[6].parse().expect("a count"),
            row[11].parse().expect("a count"),
        );
        assert_eq!(
            lengthen + inside,
            60,
            "{what} {open}: each write is of one kind"
        );
        assert_eq!(row[16], opens, "{what} {open}: the opens");
        assert_eq!(row[20], seconds, "{what} {open}: the second opens");
        let wrote: u64 = row[22].parse().expect("a sum of microseconds");
        assert!(wrote > 0, "{what} {open}: the writes take time");
        let greatest: u64 = row[24].parse().expect("microseconds");
        assert!(
            greatest <= wrote,
            "{what} {open}: one write is no longer than all"
        );
    }
    std::fs::remove_dir_all(&root).expect("the directory goes");
}

#[test]
fn a_store_left_with_its_handle_open_is_opened_by_the_next_process() {
    let root = scratch("left");
    for what in ["left-store", "left-spool", "left-blob"] {
        let dir = root.join(what);
        let dir = dir.to_str().expect("a path of text");
        let made = kept(&[what, dir, "5"]);
        assert_eq!(
            made[2], "made true",
            "{what}: the first process makes the store"
        );
        let found = kept(&[what, dir, "5"]);
        assert_eq!(
            found[2], "made false",
            "{what}: the second process opens it"
        );
        assert_eq!(
            found[4], "writes 5",
            "{what}: and writes behind the first's writes"
        );
    }
    let both = root.join("root");
    let made = kept(&["root", both.to_str().expect("a path of text")]);
    assert_eq!(made[0], "root", "the two stores are made");
    for store in ["records", "blobs"] {
        assert!(both.join(store).is_dir(), "the root holds {store}");
    }
    let read = kept(&["reading", root.to_str().expect("a path of text"), "100"]);
    assert_eq!(read[2], "readings 100", "the reading is timed: {read:?}");
    std::fs::remove_dir_all(&root).expect("the directory goes");
}
