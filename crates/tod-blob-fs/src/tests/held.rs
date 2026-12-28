use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::BlobStore;
use tod_core::records::{CompartmentId, ContentHash};

use super::scratch::Scratch;
use super::{compartment, created, failed_sync, fresh, made_store, open};
use crate::file::sidecar;
use crate::{Durability, FsBlobStore};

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

/// The fixture simulates signal termination: in each compartment in `ats`, only the WAL contains `SECOND`.
fn killed_in(name: &str, ats: &[CompartmentId]) -> (Scratch, PathBuf, Vec<PathBuf>) {
    let dir = fresh(name);
    let root = dir.join("root");
    made_store(&dir, &root, ats);
    let first = created(&dir, &root, Durability::Full);
    for &at in ats {
        first.put(at, FIRST).expect("a put");
    }
    drop(first);
    let store = open(&root);
    for &at in ats {
        store.put(at, SECOND).expect("a put");
    }
    let files: Vec<PathBuf> = ats.iter().map(|&at| store.path(at)).collect();
    let read = |at: PathBuf| {
        let bytes = fs::read(&at).expect("a file of the live store");
        (at, bytes)
    };
    let named = files
        .iter()
        .flat_map(|file| SUFFIXES.map(|suffix| sidecar(file, suffix)));
    let stood: Vec<_> = named.map(read).collect();
    drop(store);
    for (at, bytes) in stood {
        lay(&at, &bytes);
    }
    assert!(files.iter().all(|file| file_and_log(file)[1].len() > 32));
    (dir, root, files)
}

fn killed(name: &str) -> (Scratch, PathBuf, PathBuf) {
    let (dir, root, mut files) = killed_in(name, &[at()]);
    (dir, root, files.remove(0))
}

fn read_held(store: &FsBlobStore, at: CompartmentId) {
    let read = store.get(at, &ContentHash::of(SECOND));
    assert_eq!(read, Ok(Some(SECOND.to_vec())));
}

fn change_the_header(file: &Path) {
    let [_, mut log] = file_and_log(file);
    log[24] ^= 0xff;
    lay(&sidecar(file, "-wal"), &log);
}

fn unavailable(detail: &str) -> PortError {
    PortError::new(PortErrorKind::Unavailable, detail)
}

#[test]
fn a_held_store_reads_the_log_s_payload_and_its_drop_leaves_the_file_and_the_log() {
    let (dir, root, file) = killed("held_reads");
    let before = file_and_log(&file);
    let mut store = open(&root);
    store.sync = failed_sync;
    super::SYNCED.take();
    store.hold();
    for payload in [FIRST, SECOND] {
        let read = store.get(at(), &ContentHash::of(payload));
        assert_eq!(read, Ok(Some(payload.to_vec())));
    }
    assert_eq!(super::SYNCED.take(), [], "a held read syncs no log");
    assert!(file_and_log(&file) == before, "beside the held store");
    drop(store);
    assert!(file_and_log(&file) == before, "behind its drop");
    dir.finish();
}

#[test]
fn a_release_empties_the_log_of_each_compartment_read_and_the_store_puts() {
    let ats = [at(), compartment(624)];
    let (dir, root, files) = killed_in("held_releases", &ats);
    let lengths = || files.iter().map(|file| file_and_log(file)[1].len());
    let store = open(&root);
    store.hold();
    for at in ats {
        read_held(&store, at);
    }
    assert!(lengths().all(|length| length > 32), "beside the held store");
    assert_eq!(store.release(), Ok(()));
    assert!(lengths().all(|length| length == 0), "each log is empty");
    let file = &files[0];
    let third = b"a payload behind the release";
    assert_eq!(store.put(at(), third), Ok(ContentHash::of(third)));
    assert_eq!(store.release(), Ok(()), "a second call");
    assert!(file_and_log(file)[1].len() > 32, "copies nothing");
    drop(store);
    assert!(!sidecar(file, "-wal").exists(), "the last close");
    dir.finish();
}

#[test]
fn a_held_store_refuses_a_put_and_keeps_its_files_and_puts_behind_the_release() {
    let (dir, root, file) = killed("held_put");
    let before = file_and_log(&file);
    let store = open(&root);
    store.hold();
    let refusal = unavailable("a held store puts nothing ahead of its release");
    let (third, unbuilt) = (b"a payload ahead of the release", compartment(624));
    for (at, payload) in [(at(), SECOND), (at(), &third[..]), (unbuilt, SECOND)] {
        assert_eq!(store.put(at, payload), Err(refusal.clone()));
        let batch = store.put_batch(at, &[payload]);
        assert_eq!(batch, Err(refusal.clone()));
    }
    assert_eq!(store.put_batch(at(), &[]), Ok(Vec::new()));
    assert_eq!(store.fault(), None);
    assert!(!store.path(unbuilt).exists(), "no file is built");
    read_held(&store, at());
    assert!(file_and_log(&file) == before);
    assert_eq!(store.release(), Ok(()));
    assert_eq!(file_and_log(&file)[1].len(), 0, "the log is empty");
    assert_eq!(store.put(at(), third), Ok(ContentHash::of(third)));
    drop(store);
    dir.finish();
}

#[test]
fn a_release_behind_a_refused_held_read_writes_no_other_compartment() {
    let ats = [at(), compartment(624)];
    assert!(ats.is_sorted(), "the whole log comes first");
    let (dir, root, files) = killed_in("held_quarantine", &ats);
    change_the_header(&files[1]);
    let before: Vec<_> = files.iter().map(|file| file_and_log(file)).collect();
    let stand = || {
        files
            .iter()
            .zip(&before)
            .all(|(file, was)| file_and_log(file) == *was)
    };
    let store = open(&root);
    store.hold();
    read_held(&store, ats[0]);
    let read = store.get(ats[1], &ContentHash::of(SECOND));
    let found = "compare the log with the engine's index failed: other error, code 0";
    assert_eq!(read, Err(unavailable(found)));
    let first = format!("the handle is quarantined by its first fault: {found}");
    assert_eq!(store.release(), Err(unavailable(&first)));
    assert!(stand(), "behind the refused release");
    drop(store);
    assert!(stand(), "behind the drop");
    dir.finish();
}

#[test]
fn a_release_under_a_replaced_root_is_refused_and_keeps_the_log() {
    let (dir, root, file) = killed("held_moved");
    let before = file_and_log(&file);
    let store = open(&root);
    store.hold();
    read_held(&store, at());
    let away = dir.join("away");
    made_store(&dir, &away, &[at()]);
    fs::rename(&root, &away).expect("the root moves away");
    dir.made_dir(&away);
    dir.owner_dir(&root);
    let refusal = unavailable("sync the root failed: other error, code 0");
    assert_eq!(store.release(), Err(refusal));
    let moved = away.join(file.file_name().expect("the file's name"));
    assert!(file_and_log(&moved) == before, "behind the refused release");
    read_held(&store, at());
    drop(store);
    assert!(file_and_log(&moved) == before, "behind the drop");
    dir.finish();
}

fn failed_at_an_empty_log(log: &File) -> std::io::Result<()> {
    match log.metadata()?.len() {
        0 => failed_sync(log),
        _ => Ok(()),
    }
}

#[test]
fn a_release_whose_sync_fails_quarantines_the_store_and_its_drop_changes_nothing() {
    type Sync = fn(&File) -> std::io::Result<()>;
    let syncs: [(Sync, bool); 2] = [(failed_sync, false), (failed_at_an_empty_log, true)];
    for (sync, passed) in syncs {
        let (dir, root, file) = killed("held_failed_sync");
        let before = file_and_log(&file);
        let mut store = open(&root);
        store.hold();
        read_held(&store, at());
        store.sync = sync;
        let found = "sync the compartment's log failed: I/O error, code 22";
        assert_eq!(store.release(), Err(unavailable(found)));
        assert!(store.fault().is_some());
        let left = file_and_log(&file);
        assert_eq!(left[1].is_empty(), passed, "the pass empties the log");
        assert_eq!(left == before, !passed);
        drop(store);
        assert!(file_and_log(&file) == left, "behind the drop");
        let store = open(&root);
        read_held(&store, at());
        drop(store);
        dir.finish();
    }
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
    change_the_header(&file);
    let changed = file_and_log(&file);
    read_held(&store, at());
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
    assert!(file_and_log(&file) == changed);
    dir.finish();
}
