use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use tod_core::ports::record_store::RecordStore;

use super::super::super::{clock, remove};
use super::{bytes, closed_store, holds, log, logged_store, plant, put};
use crate::{ErrorClass, FILE_NAME, OpenError, SqliteStore, owner_only};

const REFUSED: OpenError = OpenError::Failed {
    step: "open the store file",
    class: ErrorClass::Other,
    code: 0,
};

fn index(dir: &Path) -> PathBuf {
    dir.join(format!("{FILE_NAME}-shm"))
}

fn mode(path: &Path) -> u32 {
    let found = fs::symlink_metadata(path).expect("read the index's entry");
    found.permissions().mode() & 0o777
}

fn set_mode(path: &Path, bits: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(bits)).expect("set the index's mode");
}

fn planted(name: &str, bits: u32) -> PathBuf {
    let dir = logged_store(name);
    OpenOptions::new()
        .write(true)
        .open(index(&dir))
        .and_then(|file| file.set_len(0))
        .expect("empty the index that the writer left");
    set_mode(&index(&dir), bits);
    dir
}

#[test]
fn open_sets_0600_on_an_empty_index_at_a_masked_mode_and_every_record_reads() {
    for bits in [0o400, 0o200, 0o000] {
        let dir = planted("masked-index", bits);
        let found = fs::symlink_metadata(index(&dir)).expect("read the planted index");
        let store = SqliteStore::open(&dir, clock()).expect("open beside the masked index");
        assert!(
            holds(&store, 1) && holds(&store, 2),
            "{bits:03o}: every record reads"
        );
        assert!(store.fault().is_none(), "{bits:03o}: no fault stands");
        assert_eq!(mode(&index(&dir)), 0o600, "{bits:03o}: the index at 0600");
        let after = fs::symlink_metadata(index(&dir)).expect("read the index");
        assert_eq!(
            after.ino(),
            found.ino(),
            "{bits:03o}: the index keeps its file"
        );
        store.commit(put(3)).expect("one more commit");
        assert!(holds(&store, 3), "{bits:03o}: the new record reads");
        drop(store);
        remove(&dir);
    }
}

#[test]
fn open_sets_0600_on_an_empty_index_beside_no_log_and_the_handle_writes() {
    for bits in [0o400, 0o200, 0o000] {
        let dir = closed_store("masked-index-no-log");
        File::create_new(index(&dir)).expect("make an empty index");
        set_mode(&index(&dir), bits);
        assert!(!log(&dir).exists(), "{bits:03o}: no log stands");
        let store = SqliteStore::open(&dir, clock()).expect("open beside the masked index");
        assert_eq!(mode(&index(&dir)), 0o600, "{bits:03o}: the index at 0600");
        store.commit(put(2)).expect("a commit through the handle");
        assert!(
            holds(&store, 1) && holds(&store, 2),
            "{bits:03o}: every record reads"
        );
        assert!(store.fault().is_none(), "{bits:03o}: no fault stands");
        drop(store);
        remove(&dir);
    }
}

#[test]
fn open_beside_a_reader_of_the_same_process_on_a_read_only_index_fails_until_the_reader_closes() {
    let dir = planted("same-process-reader", 0o400);
    if OpenOptions::new().write(true).open(index(&dir)).is_ok() {
        eprintln!("unexercised: this runner opens the index at 0400 for writing");
        remove(&dir);
        return;
    }
    let reader = super::connect(&dir);
    let read: i64 = reader
        .query_row("SELECT count(*) FROM record", [], |row| row.get(0))
        .expect("read through the log");
    assert_eq!(read, 2, "the reader reads both records");
    set_mode(&index(&dir), 0o400);
    let before = bytes(&dir);
    let opened = SqliteStore::open(&dir, clock()).map(drop);
    let refused = OpenError::Failed {
        step: "empty the store's log",
        class: ErrorClass::Other,
        code: 8,
    };
    assert_eq!(opened, Err(refused), "beside the reader's read-only index");
    assert_eq!(mode(&index(&dir)), 0o600, "the repair set the index's mode");
    assert_eq!(bytes(&dir), before, "the log keeps its bytes");
    drop(reader);
    let store = SqliteStore::open(&dir, clock()).expect("open once the reader closed");
    assert!(holds(&store, 1) && holds(&store, 2), "every record reads");
    store.commit(put(3)).expect("one more commit");
    drop(store);
    remove(&dir);
}

#[test]
fn open_keeps_the_landed_answers_for_an_index_with_bytes_and_a_linked_empty_index() {
    let dir = logged_store("index-with-bytes");
    let at = index(&dir);
    let found = fs::symlink_metadata(&at).expect("read the writer's index");
    assert!(found.len() > 0, "the writer's index holds bytes");
    let held = fs::read(&at).expect("read the index's bytes");
    set_mode(&at, 0o400);
    let before = bytes(&dir);
    let opened = SqliteStore::open(&dir, clock()).map(drop);
    assert_eq!(opened, Err(REFUSED), "an index with bytes at 0400");
    let after = fs::symlink_metadata(&at).expect("read the index again");
    assert_eq!(after.ino(), found.ino(), "the index keeps its file");
    assert_eq!(mode(&at), 0o400, "the index keeps its mode");
    assert_eq!(
        fs::read(&at).expect("read the index"),
        held,
        "and its bytes"
    );
    assert_eq!(bytes(&dir), before, "the log keeps its bytes");
    set_mode(&at, 0o700);
    let store = SqliteStore::open(&dir, clock()).expect("open beside an index with bytes at 0700");
    assert!(
        holds(&store, 1) && holds(&store, 2),
        "an index with bytes at 0700: every record reads"
    );
    let after = fs::symlink_metadata(&at).expect("read the index behind the open");
    assert_eq!(
        (after.ino(), mode(&at)),
        (found.ino(), 0o700),
        "an index with bytes at 0700 keeps its file and its mode"
    );
    drop(store);
    remove(&dir);

    let dir = planted("linked-empty-index", 0o400);
    fs::hard_link(index(&dir), dir.with_file_name("second")).expect("link the index");
    plant(&dir, "second");
    let before = bytes(&dir);
    let opened = SqliteStore::open(&dir, clock()).map(drop);
    assert_eq!(
        opened,
        Err(OpenError::NotRegularFile),
        "a linked empty index"
    );
    assert_eq!(mode(&index(&dir)), 0o400, "the linked index keeps its mode");
    assert_eq!(
        bytes(&dir),
        before,
        "beside a linked index the log keeps its bytes"
    );
    remove(&dir);
}

#[test]
fn the_repair_s_second_read_sets_0600_passes_a_vanished_name_and_refuses_another_file() {
    let dir = planted("second-read", 0o400);
    let at = index(&dir);
    let pinned = File::open(&at).expect("hold the index's file");
    set_mode(&at, 0o000);
    let found = fs::symlink_metadata(&at).expect("the first read");
    assert_eq!(owner_only(&at, &found), Ok(()), "an empty index at 0000");
    let after = fs::symlink_metadata(&at).expect("read the repaired index");
    assert_eq!(
        (after.dev(), after.ino(), after.nlink(), after.len()),
        (found.dev(), found.ino(), 1, 0),
        "the repair keeps the same file, with one link and no bytes"
    );
    assert_eq!(mode(&at), 0o600, "the index at 0600");
    drop(pinned);
    fs::remove_file(&at).expect("remove the index");
    assert_eq!(owner_only(&at, &found), Ok(()), "a vanished name passes");
    assert!(!at.exists(), "the vanished name stays absent");

    let mut grown = File::create_new(&at).expect("make an empty index");
    set_mode(&at, 0o400);
    let found = fs::symlink_metadata(&at).expect("the first read");
    grown.write_all(b"index").expect("give the index bytes");
    for (bits, answer) in [(0o600, Ok(())), (0o400, Err(REFUSED))] {
        set_mode(&at, bits);
        assert_eq!(owner_only(&at, &found), answer, "bytes at {bits:03o}");
        assert_eq!(mode(&at), bits, "bytes at {bits:03o}: the mode stays");
        let held = fs::read(&at).expect("read the index");
        assert_eq!(held, b"index", "bytes at {bits:03o}: the bytes stay");
    }

    let other = dir.with_file_name("other");
    for (bits, second) in [(0o400, "second"), (0o600, "second-0600")] {
        File::create_new(&other).expect("make another file");
        set_mode(&other, bits);
        fs::rename(&other, &at).expect("replace the index");
        let replaced = fs::symlink_metadata(&at).expect("read the replaced index");
        assert_ne!(replaced.ino(), found.ino(), "another file at the name");
        assert_eq!(
            owner_only(&at, &found),
            Err(REFUSED),
            "a replaced file at {bits:03o}"
        );
        assert_eq!(mode(&at), bits, "the replaced file keeps its mode");

        fs::hard_link(&at, dir.with_file_name(second)).expect("link the index");
        plant(&dir, second);
        assert_eq!(
            owner_only(&at, &replaced),
            Err(REFUSED),
            "a second link at {bits:03o}"
        );
        assert_eq!(mode(&at), bits, "the linked index keeps its mode");
    }
    drop(grown);
    remove(&dir);
}
