use std::fs::{self, File, OpenOptions};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use tod_core::ports::record_store::RecordStore;

use super::super::super::{clock, remove};
use super::{bytes, holds, logged_store, plant, put};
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
        let store = SqliteStore::open(&dir, clock()).expect("open beside the masked index");
        assert!(
            holds(&store, 1) && holds(&store, 2),
            "{bits:03o}: every record reads"
        );
        assert!(store.fault().is_none(), "{bits:03o}: no fault stands");
        assert_eq!(mode(&index(&dir)), 0o600, "{bits:03o}: the index at 0600");
        store.commit(put(3)).expect("one more commit");
        assert!(holds(&store, 3), "{bits:03o}: the new record reads");
        drop(store);
        remove(&dir);
    }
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
    remove(&dir);

    let dir = planted("linked-empty-index", 0o400);
    fs::hard_link(index(&dir), dir.with_file_name("second")).expect("link the index");
    plant(&dir, "second");
    let opened = SqliteStore::open(&dir, clock()).map(drop);
    assert_eq!(
        opened,
        Err(OpenError::NotRegularFile),
        "a linked empty index"
    );
    assert_eq!(mode(&index(&dir)), 0o400, "the linked index keeps its mode");
    remove(&dir);
}

#[test]
fn the_repair_s_second_read_sets_0600_passes_a_vanished_name_and_refuses_another_file() {
    let dir = planted("second-read", 0o000);
    let at = index(&dir);
    let found = fs::symlink_metadata(&at).expect("the first read");
    assert_eq!(owner_only(&at, &found), Ok(()), "an empty index at 0000");
    assert_eq!(mode(&at), 0o600, "the index at 0600");
    fs::remove_file(&at).expect("remove the index");
    assert_eq!(owner_only(&at, &found), Ok(()), "a vanished name passes");
    assert!(!at.exists(), "the vanished name stays absent");

    File::create_new(&at).expect("make an empty index");
    let found = fs::symlink_metadata(&at).expect("the first read");
    fs::write(&at, b"index").expect("give the index bytes");
    for (bits, answer) in [(0o600, Ok(())), (0o400, Err(REFUSED))] {
        set_mode(&at, bits);
        assert_eq!(owner_only(&at, &found), answer, "bytes at {bits:03o}");
        assert_eq!(mode(&at), bits, "bytes at {bits:03o}: the mode stays");
        let held = fs::read(&at).expect("read the index");
        assert_eq!(held, b"index", "bytes at {bits:03o}: the bytes stay");
    }

    let other = dir.with_file_name("other");
    File::create_new(&other).expect("make another file");
    set_mode(&other, 0o400);
    fs::rename(&other, &at).expect("replace the index");
    let replaced = fs::symlink_metadata(&at).expect("read the replaced index");
    assert_ne!(replaced.ino(), found.ino(), "another file at the name");
    assert_eq!(owner_only(&at, &found), Err(REFUSED), "a replaced file");
    assert_eq!(mode(&at), 0o400, "the replaced file keeps its mode");

    fs::hard_link(&at, dir.with_file_name("second")).expect("link the index");
    plant(&dir, "second");
    assert_eq!(owner_only(&at, &replaced), Err(REFUSED), "a second link");
    assert_eq!(mode(&at), 0o400, "the linked index keeps its mode");
    remove(&dir);
}
