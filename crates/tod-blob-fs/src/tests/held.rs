use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use tod_core::port_error::PortErrorKind;
use tod_core::ports::blob_store::BlobStore;
use tod_core::records::{CompartmentId, ContentHash};

use super::scratch::Scratch;
use super::{compartment, open, stored};
use crate::file::sidecar;

const FIRST: &[u8] = b"a payload in the file";
const SECOND: &[u8] = b"a payload in the log";
const SUFFIXES: [&str; 3] = ["", "-wal", "-shm"];

fn at() -> CompartmentId {
    compartment(623)
}

fn file_and_log(file: &Path) -> [Vec<u8>; 2] {
    ["", "-wal"].map(|suffix| fs::read(sidecar(file, suffix)).expect("a compartment's file"))
}

fn lay(at: &Path, bytes: &[u8]) {
    let mut options = OpenOptions::new();
    let options = options.write(true).create(true).truncate(true).mode(0o600);
    let laid = options.open(at).and_then(|mut file| file.write_all(bytes));
    laid.expect("the file is laid");
}

/// A root whose payload `SECOND` stands in its compartment's log alone, as a process that ended by a signal leaves
/// it, and that compartment's file.
fn killed(name: &str) -> (Scratch, PathBuf, PathBuf) {
    let (dir, root) = stored(name, at(), FIRST);
    let store = open(&root);
    store.put(at(), SECOND).expect("a put");
    let file = store.path(at());
    let read = |suffix| fs::read(sidecar(&file, suffix)).expect("a file of the live store");
    let stood = SUFFIXES.map(read);
    drop(store);
    for (suffix, bytes) in SUFFIXES.into_iter().zip(stood) {
        lay(&sidecar(&file, suffix), &bytes);
    }
    assert!(file_and_log(&file)[1].len() > 32);
    (dir, root, file)
}

#[test]
fn a_held_store_reads_the_log_s_payload_and_its_drop_leaves_the_file_and_the_log() {
    let (dir, root, file) = killed("held_reads");
    let before = file_and_log(&file);
    let store = open(&root);
    store.hold();
    for payload in [FIRST, SECOND] {
        let read = store.get(at(), &ContentHash::of(payload));
        assert_eq!(read, Ok(Some(payload.to_vec())));
    }
    assert!(file_and_log(&file) == before, "beside the held store");
    drop(store);
    assert!(file_and_log(&file) == before, "behind its drop");
    dir.finish();
}

#[test]
fn a_release_empties_the_log_of_each_compartment_read_and_the_store_puts() {
    let (dir, root, file) = killed("held_releases");
    let store = open(&root);
    store.hold();
    let read = store.get(at(), &ContentHash::of(SECOND));
    assert_eq!(read, Ok(Some(SECOND.to_vec())));
    assert_eq!(store.release(), Ok(()));
    assert_eq!(file_and_log(&file)[1].len(), 0, "the log is empty");
    let third = b"a payload behind the release";
    assert_eq!(store.put(at(), third), Ok(ContentHash::of(third)));
    assert_eq!(store.release(), Ok(()), "a second call");
    assert!(file_and_log(&file)[1].len() > 32, "copies nothing");
    drop(store);
    assert!(!sidecar(&file, "-wal").exists(), "the last close");
    dir.finish();
}

#[test]
fn a_release_leaves_a_compartment_that_no_read_named() {
    let (dir, root, file) = killed("held_unread");
    let before = file_and_log(&file);
    let store = open(&root);
    store.hold();
    assert_eq!(store.release(), Ok(()));
    assert!(file_and_log(&file) == before);
    let read = store.get(at(), &ContentHash::of(SECOND));
    assert_eq!(read, Ok(Some(SECOND.to_vec())));
    assert_eq!(file_and_log(&file)[1].len(), 0, "a read's first use");
    drop(store);
    dir.finish();
}

#[test]
fn a_changed_log_is_refused_by_a_held_read_and_by_a_release_and_keeps_its_bytes() {
    let (dir, root, file) = killed("held_changed");
    let store = open(&root);
    store.hold();
    store.get(at(), &ContentHash::of(SECOND)).expect("a read");
    let [main, mut log] = file_and_log(&file);
    log[24] ^= 0xff;
    lay(&sidecar(&file, "-wal"), &log);
    let released = store.release().expect_err("the release is refused");
    drop(store);
    let store = open(&root);
    store.hold();
    let read = store.get(at(), &ContentHash::of(SECOND));
    let read = read.expect_err("the read is refused");
    for error in [released, read] {
        assert_eq!(error.kind(), PortErrorKind::Unavailable);
        let step = "compare the log with the engine's index";
        assert!(error.to_string().contains(step), "{error}");
    }
    drop(store);
    assert!(file_and_log(&file) == [main, log]);
    dir.finish();
}
