//! The cases check `writes list` and `writes apply` against a dm-log-writes log built in the test.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const EXE: &str = env!("CARGO_BIN_EXE_tod-syncfault");
const SECTOR: usize = 512;

fn sector(words: [u64; 4], text: &[u8]) -> Vec<u8> {
    let mut bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
    bytes.extend_from_slice(text);
    bytes.resize(SECTOR, 0);
    bytes
}

/// The log holds a write of two sectors at sector 3, the mark `start`, a discard of sector 3, and a
/// flushed write of sector 0.
fn log(name: &str) -> (PathBuf, PathBuf) {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("make the case's directory");
    let mut bytes = sector([0x006a_7366_7773_6872, 1, 4, SECTOR as u64], b"");
    bytes.extend(sector([3, 2, 0, 0], b""));
    bytes.extend([0xaa_u8; 2 * SECTOR]);
    bytes.extend(sector([0, 0, 8, 5], b"start"));
    bytes.extend(sector([3, 1, 4, 0], b""));
    bytes.extend(sector([0, 1, 3, 0], b""));
    bytes.extend([0x55_u8; SECTOR]);
    let (log, image) = (dir.join("log.img"), dir.join("disk.img"));
    fs::write(&log, bytes).expect("write the log");
    fs::write(&image, [0x11_u8; 8 * SECTOR]).expect("write the image");
    (log, image)
}

fn harness(args: &[&str], paths: &[&Path], rest: &[&str]) -> String {
    let output = Command::new(EXE)
        .args(args)
        .args(paths)
        .args(rest)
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

fn sectors(image: &Path) -> Vec<u8> {
    let bytes = fs::read(image).expect("read the image");
    let fills = bytes.chunks(SECTOR).map(|sector| {
        assert!(
            sector.iter().all(|byte| *byte == sector[0]),
            "one fill a sector"
        );
        sector[0]
    });
    fills.collect()
}

#[test]
fn list_prints_each_entry_with_its_flags_and_mark() {
    let (log, _) = log("device-log-list");
    let printed = harness(&["writes", "list"], &[&log], &[]);
    let expected = "0\t3\t2\t\t\n1\t0\t0\tmark\tstart\n2\t3\t1\tdiscard\t\n3\t0\t1\tflush,fua\t\n";
    assert_eq!(printed, expected);
}

#[test]
fn apply_writes_whole_entries_in_the_log_s_order() {
    let (log, image) = log("device-log-whole");
    harness(&["writes", "apply"], &[&log, &image], &["0", "1", "0"]);
    assert_eq!(
        sectors(&image),
        [0x11, 0x11, 0x11, 0xaa, 0xaa, 0x11, 0x11, 0x11]
    );
    harness(&["writes", "apply"], &[&log, &image], &["1", "4", "0"]);
    assert_eq!(
        sectors(&image),
        [0x55, 0x11, 0x11, 0, 0xaa, 0x11, 0x11, 0x11]
    );
}

#[test]
fn apply_writes_the_first_sectors_of_the_entry_behind_its_range() {
    let (log, image) = log("device-log-part");
    harness(&["writes", "apply"], &[&log, &image], &["0", "0", "1"]);
    assert_eq!(
        sectors(&image),
        [0x11, 0x11, 0x11, 0xaa, 0x11, 0x11, 0x11, 0x11]
    );
}

#[test]
fn apply_leaves_a_skipped_entry_out() {
    let (log, image) = log("device-log-skip");
    harness(
        &["writes", "apply"],
        &[&log, &image],
        &["0", "4", "0", "0", "2"],
    );
    assert_eq!(
        sectors(&image),
        [0x55, 0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x11]
    );
}

#[test]
fn subsets_prints_each_subset_of_each_flush_window() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("device-log-subsets");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("make the case's directory");
    let mut bytes = sector([0x006a_7366_7773_6872, 1, 8, SECTOR as u64], b"");
    bytes.extend(sector([0, 0, 8, 5], b"start"));
    for (at, flags) in [(1, 0), (2, 0), (0, 1), (3, 2), (4, 0), (0, 1)] {
        let sectors = u64::from(flags != 1);
        bytes.extend(sector([at, sectors, flags, 0], b""));
        bytes.extend(vec![0xaa_u8; SECTOR * usize::from(flags != 1)]);
    }
    bytes.extend(sector([0, 0, 8, 3], b"end"));
    let log = dir.join("log.img");
    fs::write(&log, bytes).expect("write the log");
    let printed = harness(&["writes", "subsets"], &[&log], &["0", "7"]);
    assert_eq!(
        printed,
        "1 skip:1:3\n1 skip:2:3\n1 skip:1,2:3\n5 skip:5:6\n"
    );
}
