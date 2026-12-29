use std::cell::Cell;
use std::fmt::Write as _;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags};
use tod_core::ports::record_store::{RecordStore, Versioned};

use super::super::super::{clock, connect, layout, remove};
use super::{bytes, closed_store, holds, len, log, logged_store, plant, put, subject};
use crate::{ErrorClass, FILE_NAME, OpenError, SqliteStore, index_owner_only, repair_mode};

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
    fs::set_permissions(path, fs::Permissions::from_mode(bits)).expect("set the mode");
}

fn absent(path: &Path) -> bool {
    match fs::symlink_metadata(path) {
        Ok(_) => false,
        Err(error) if error.kind() == ErrorKind::NotFound => true,
        Err(error) => panic!("read the entry {}: {error}", path.display()),
    }
}

fn file_of(found: &fs::Metadata) -> (u64, u64) {
    (found.dev(), found.ino())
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

fn entered(dir: &Path) -> (Result<SqliteStore, OpenError>, Option<(u64, u32)>) {
    let seen = Cell::new(None);
    let at = index(dir);
    let opened = SqliteStore::enter(
        dir,
        clock(),
        &|path: &Path| {
            let found = fs::symlink_metadata(&at).expect("read the index");
            seen.set(Some((found.len(), found.permissions().mode() & 0o777)));
            File::open(path)
        },
        &File::sync_all,
    );
    (opened, seen.get())
}

fn reader(dir: &Path, rows: i64) -> Connection {
    let mut uri = String::from("file:");
    for &byte in dir.join(FILE_NAME).as_os_str().as_bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~".contains(&byte) {
            uri.push(char::from(byte));
        } else {
            write!(uri, "%{byte:02X}").expect("write to a string");
        }
    }
    uri.push_str("?readonly_shm=1");
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_URI
        | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let reader = Connection::open_with_flags(uri, flags).expect("open the reader");
    let read: i64 = reader
        .query_row("SELECT count(*) FROM record", [], |row| row.get(0))
        .expect("read through the reader");
    assert_eq!(read, rows, "the reader reads every record");
    reader
}

#[test]
fn open_sets_0600_on_an_empty_index_at_a_masked_mode_and_every_record_reads() {
    for bits in [0o400, 0o200, 0o000, 0o700] {
        let dir = planted("masked-index", 0o600);
        let pin = File::open(index(&dir)).expect("hold the index's file");
        set_mode(&index(&dir), bits);
        let found = pin.metadata().expect("read the planted index");
        let (store, seen) = entered(&dir);
        let store = store.expect("open beside the masked index");
        assert_eq!(
            seen,
            Some((0, 0o600)),
            "{bits:03o}: the index ahead of the engine"
        );
        for draw in [1, 2] {
            let record = subject(draw);
            let read = store.get(&record.key());
            assert_eq!(
                read,
                Ok(Some(Versioned::new(record, 1))),
                "{bits:03o}: record {draw}"
            );
        }
        assert!(store.fault().is_none(), "{bits:03o}: no fault stands");
        let after = fs::symlink_metadata(index(&dir)).expect("read the index");
        let held = (file_of(&after), after.permissions().mode() & 0o777);
        assert_eq!(
            held,
            (file_of(&found), 0o600),
            "{bits:03o}: the same index at 0600"
        );
        store.commit(put(3)).expect("one more commit");
        assert!(holds(&store, 3), "{bits:03o}: the new record reads");
        drop(store);
        drop(pin);
        remove(&dir);
    }
    for bits in [0o400, 0o200, 0o000, 0o700] {
        let row = format!("{bits:03o}, through the public open");
        let dir = planted("masked-index-public-open", 0o600);
        let pin = File::open(index(&dir)).expect("hold the index's file");
        set_mode(&index(&dir), bits);
        let found = pin.metadata().expect("read the planted index");
        let store = SqliteStore::open(&dir, clock()).expect("open beside the masked index");
        for draw in [1, 2] {
            let record = subject(draw);
            let read = store.get(&record.key());
            assert_eq!(
                read,
                Ok(Some(Versioned::new(record, 1))),
                "{row}: record {draw}"
            );
        }
        assert!(store.fault().is_none(), "{row}: no fault stands");
        let after = fs::symlink_metadata(index(&dir)).expect("read the index");
        let held = (file_of(&after), after.permissions().mode() & 0o777);
        assert_eq!(
            held,
            (file_of(&found), 0o600),
            "{row}: the same index at 0600"
        );
        store.commit(put(3)).expect("one more commit");
        assert!(holds(&store, 3), "{row}: the new record reads");
        drop(store);
        drop(pin);
        remove(&dir);
    }
}

#[test]
fn open_changes_nothing_of_an_empty_index_at_0600_ahead_of_the_engine() {
    let dir = planted("empty-index-at-0600", 0o600);
    let at = index(&dir);
    let planted = fs::symlink_metadata(&at).expect("read the planted index");
    let calls = crate::tests::INDEX_REPAIR_CALLS.get();
    let seen = Cell::new(None);
    let opened = SqliteStore::enter(
        &dir,
        clock(),
        &|path: &Path| {
            let found = fs::symlink_metadata(&at).expect("read the index");
            seen.set(Some((
                file_of(&found),
                found.len(),
                found.permissions().mode() & 0o777,
                (found.ctime(), found.ctime_nsec()),
            )));
            File::open(path)
        },
        &File::sync_all,
    );
    let store = opened.expect("open beside an empty index at 0600");
    assert_eq!(
        crate::tests::INDEX_REPAIR_CALLS.get(),
        calls,
        "open skips the repair"
    );
    assert_eq!(
        seen.get(),
        Some((
            file_of(&planted),
            0,
            0o600,
            (planted.ctime(), planted.ctime_nsec())
        )),
        "the index ahead of the engine: its file, length, mode and time of change"
    );
    assert!(holds(&store, 1) && holds(&store, 2), "every record reads");
    store.commit(put(3)).expect("one more commit");
    drop(store);
    remove(&dir);
}

#[test]
fn open_sets_0600_on_an_empty_index_beside_no_log_or_an_empty_log_and_the_handle_writes() {
    for log_stands in [false, true] {
        for bits in [0o400, 0o200, 0o000] {
            let row = format!("{bits:03o}, a log standing: {log_stands}");
            let dir = closed_store("masked-index-no-log");
            if log_stands {
                File::create_new(log(&dir)).expect("make an empty log");
                set_mode(&log(&dir), 0o600);
            }
            let pin = File::create_new(index(&dir)).expect("make an empty index");
            set_mode(&index(&dir), bits);
            let found = pin.metadata().expect("read the planted index");
            let length = (!absent(&log(&dir))).then(|| mode_and_len(&log(&dir)).1);
            assert_eq!(
                length,
                log_stands.then_some(0),
                "{row}: the log ahead of the open"
            );
            let (store, seen) = entered(&dir);
            let store = store.expect("open beside the masked index");
            assert_eq!(
                seen,
                Some((0, 0o600)),
                "{row}: the index ahead of the engine"
            );
            let after = fs::symlink_metadata(index(&dir)).expect("read the index");
            let held = (file_of(&after), after.permissions().mode() & 0o777);
            assert_eq!(
                held,
                (file_of(&found), 0o600),
                "{row}: the same index at 0600"
            );
            store.commit(put(2)).expect("a commit through the handle");
            assert!(
                holds(&store, 1) && holds(&store, 2),
                "{row}: every record reads"
            );
            assert!(store.fault().is_none(), "{row}: no fault stands");
            drop(store);
            drop(pin);
            remove(&dir);
        }
    }
    for log_stands in [false, true] {
        for bits in [0o400, 0o200, 0o000] {
            let row = format!("{bits:03o}, a log standing: {log_stands}, through the public open");
            let dir = closed_store("masked-index-no-log-public-open");
            if log_stands {
                File::create_new(log(&dir)).expect("make an empty log");
                set_mode(&log(&dir), 0o600);
            }
            let pin = File::create_new(index(&dir)).expect("make an empty index");
            set_mode(&index(&dir), bits);
            let found = pin.metadata().expect("read the planted index");
            let length = (!absent(&log(&dir))).then(|| mode_and_len(&log(&dir)).1);
            assert_eq!(
                length,
                log_stands.then_some(0),
                "{row}: the log ahead of the open"
            );
            let store = SqliteStore::open(&dir, clock()).expect("open beside the masked index");
            let after = fs::symlink_metadata(index(&dir)).expect("read the index");
            let held = (file_of(&after), after.permissions().mode() & 0o777);
            assert_eq!(
                held,
                (file_of(&found), 0o600),
                "{row}: the same index at 0600"
            );
            store.commit(put(2)).expect("a commit through the handle");
            assert!(
                holds(&store, 1) && holds(&store, 2),
                "{row}: every record reads"
            );
            assert!(store.fault().is_none(), "{row}: no fault stands");
            drop(store);
            drop(pin);
            remove(&dir);
        }
    }
}

fn mode_and_len(path: &Path) -> (u32, u64) {
    let found = fs::symlink_metadata(path).expect("read the entry");
    (found.permissions().mode() & 0o777, found.len())
}

#[test]
fn open_beside_a_reader_of_the_same_process_on_a_read_only_index_and_a_log_with_bytes_fails_until_it_closes()
 {
    let dir = planted("same-process-reader?#%20", 0o400);
    let held = reader(&dir, 2);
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
    drop(held);
    let store = SqliteStore::open(&dir, clock()).expect("open once the reader closed");
    assert!(holds(&store, 1) && holds(&store, 2), "every record reads");
    store.commit(put(3)).expect("one more commit");
    drop(store);
    remove(&dir);

    let dir = planted("same-process-plain-reader", 0o400);
    if !mode_binds(&index(&dir)) {
        println!("a plain attach: write access passed over the index's mode 0400");
        remove(&dir);
        return;
    }
    let held = connect(&dir);
    let read: i64 = held
        .query_row("SELECT count(*) FROM record", [], |row| row.get(0))
        .expect("read through the log");
    assert_eq!(read, 2, "the plain reader reads both records");
    set_mode(&index(&dir), 0o400);
    let before = bytes(&dir);
    let opened = SqliteStore::open(&dir, clock()).map(drop);
    let refused = OpenError::Failed {
        step: "empty the store's log",
        class: ErrorClass::Other,
        code: 8,
    };
    assert_eq!(
        opened,
        Err(refused),
        "beside the plain reader's read-only index"
    );
    assert_eq!(
        mode(&index(&dir)),
        0o600,
        "beside the plain reader the repair set the index's mode"
    );
    assert_eq!(
        bytes(&dir),
        before,
        "beside the plain reader the log keeps its bytes"
    );
    drop(held);
    let store = SqliteStore::open(&dir, clock()).expect("open once the plain reader closed");
    assert!(
        holds(&store, 1) && holds(&store, 2),
        "behind the plain reader every record reads"
    );
    store.commit(put(3)).expect("one more commit");
    drop(store);
    remove(&dir);
}

#[test]
fn open_beside_a_reader_of_the_same_process_on_a_read_only_index_and_an_empty_log_gives_a_handle_that_cannot_commit()
 {
    let dir = closed_store("same-process-reader-empty-log");
    File::create_new(index(&dir)).expect("make an empty index");
    set_mode(&index(&dir), 0o400);
    let held = reader(&dir, 1);
    assert_eq!(mode_and_len(&log(&dir)).1, 0, "the reader's log is empty");
    set_mode(&index(&dir), 0o400);
    let store = SqliteStore::open(&dir, clock()).expect("open beside the reader");
    assert_eq!(mode(&index(&dir)), 0o600, "the repair set the index's mode");
    assert!(store.fault().is_none(), "no fault stands behind the open");
    assert!(store.commit(put(2)).is_err(), "the first commit fails");
    assert!(store.fault().is_some(), "the failed commit leaves a fault");
    drop(store);
    drop(held);
    let store = SqliteStore::open(&dir, clock()).expect("open once both closed");
    store.commit(put(2)).expect("a commit behind the reopen");
    assert!(holds(&store, 1) && holds(&store, 2), "every record reads");
    drop(store);
    remove(&dir);
}

#[test]
fn open_beside_a_main_file_at_0700_repairs_an_empty_index_and_the_engine_sets_the_main_file_s_mode()
{
    let dir = planted("main-file-at-0700", 0o400);
    set_mode(&dir.join(FILE_NAME), 0o700);
    let (store, seen) = entered(&dir);
    let store = store.expect("open beside a main file at 0700");
    assert_eq!(seen, Some((0, 0o600)), "the index ahead of the engine");
    assert!(holds(&store, 1) && holds(&store, 2), "every record reads");
    assert_eq!(
        mode(&index(&dir)),
        0o700,
        "the engine's attach sets the main file's mode"
    );
    store.commit(put(3)).expect("one more commit");
    drop(store);
    remove(&dir);
}

#[test]
fn from_connection_leaves_an_empty_index_at_a_masked_mode_to_the_engine() {
    let dir = planted("adopted-masked-index", 0o400);
    let binds = mode_binds(&index(&dir));
    let before = bytes(&dir);
    let (at, seen) = (index(&dir), Cell::new(None));
    let adopted = SqliteStore::adopt(
        connect(&dir),
        clock(),
        layout::STEPS,
        &|path: &Path| {
            seen.set(Some(mode_and_len(&at)));
            File::open(path)
        },
        &File::sync_all,
    );
    assert_eq!(
        seen.get(),
        Some((0o400, 0)),
        "the index when the directory's handle opens"
    );
    left_to_the_engine(&dir, binds, adopted, &before, "adopt");
    remove(&dir);

    let dir = planted("adopted-masked-index", 0o400);
    let (binds, before) = (mode_binds(&index(&dir)), bytes(&dir));
    let answer = SqliteStore::from_connection(connect(&dir), clock());
    left_to_the_engine(&dir, binds, answer, &before, "from_connection");
    remove(&dir);
}

fn mode_binds(index: &Path) -> bool {
    match OpenOptions::new().write(true).open(index) {
        Err(error) if error.kind() == ErrorKind::PermissionDenied => true,
        Err(error) => panic!("a write open of the index at 0400: {error}"),
        Ok(_) => false,
    }
}

fn left_to_the_engine(
    dir: &Path,
    binds: bool,
    answer: Result<SqliteStore, OpenError>,
    before: &(Vec<u8>, Vec<u8>),
    row: &str,
) {
    if binds {
        let refused = OpenError::Failed {
            step: "empty the store's log",
            class: ErrorClass::Other,
            code: 8,
        };
        assert_eq!(
            answer.unwrap_err(),
            refused,
            "{row}: beside a log with bytes"
        );
        assert_eq!(&bytes(dir), before, "{row}: the log keeps its bytes");
        return;
    }
    println!("{row}: write access passed over the index's mode 0400");
    let adopted = answer.expect("the engine writes the index");
    assert_eq!(
        len(dir),
        Some(0),
        "{row}: adoption emptied the existing log"
    );
    drop(adopted);
    let left = bytes(dir).1.len();
    assert_eq!(left, 0, "{row}: the log's bytes behind the handle's drop");
    let store = SqliteStore::open(dir, clock()).expect("open behind the adoption");
    let read = holds(&store, 1) && holds(&store, 2);
    assert!(read, "{row}: the store file holds every record");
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
    assert_eq!(file_of(&after), file_of(&found), "the index keeps its file");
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
        (file_of(&after), mode(&at)),
        (file_of(&found), 0o700),
        "an index with bytes at 0700 keeps its file and its mode"
    );
    drop(store);
    remove(&dir);

    let dir = logged_store("index-of-one-byte");
    let at = index(&dir);
    let cut = OpenOptions::new().write(true).open(&at);
    cut.and_then(|file| file.set_len(1))
        .expect("cut the writer's index to one byte");
    set_mode(&at, 0o700);
    let found = fs::symlink_metadata(&at).expect("read the index of one byte");
    let store = SqliteStore::open(&dir, clock()).expect("open beside an index of one byte at 0700");
    assert!(
        holds(&store, 1) && holds(&store, 2),
        "an index of one byte at 0700: every record reads"
    );
    let after = fs::symlink_metadata(&at).expect("read the index behind the open");
    assert_eq!(
        (file_of(&after), mode(&at)),
        (file_of(&found), 0o700),
        "an index of one byte at 0700 keeps its file and its mode"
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

    let dir = planted("protected-log", 0o400);
    set_mode(&log(&dir), 0o400);
    let before = bytes(&dir);
    let opened = SqliteStore::open(&dir, clock()).map(drop);
    assert_eq!(opened, Err(REFUSED), "a log without the owner's write bit");
    assert_eq!(
        mode_and_len(&index(&dir)),
        (0o400, 0),
        "beside a refused log the empty index keeps its mode"
    );
    assert_eq!(
        bytes(&dir),
        before,
        "beside a refused log the log keeps its bytes"
    );
    remove(&dir);
}

#[test]
fn repair_refuses_an_index_with_a_different_owner_from_the_database() {
    let dir = planted("repair-owner", 0o400);
    let found = fs::symlink_metadata(index(&dir)).expect("read the index");
    assert_eq!(
        crate::repair_mode(&found, &found, found.uid() ^ 1),
        Err(REFUSED)
    );
    remove(&dir);
}

#[test]
fn the_repair_refuses_a_pipe() {
    let (read, _) = std::io::pipe().expect("make a pipe");
    let found = File::from(OwnedFd::from(read)).metadata();
    let found = found.expect("read the pipe's metadata");
    assert_eq!((found.nlink(), found.len()), (1, 0), "one name and no byte");
    assert_eq!(repair_mode(&found, &found, found.uid()), Err(REFUSED));
}

#[test]
#[cfg(target_os = "linux")]
fn the_repair_refuses_a_file_whose_owner_changed_between_the_two_reads() {
    use std::process::{Command, Stdio};

    let mut child = Command::new("cat")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("start a process");
    let status = format!("/proc/{}/status", child.id());
    let pinned = File::open(&status).expect("hold the status file's inode across the two reads");
    let read = || fs::symlink_metadata(&status).expect("read the status file's metadata");
    let found = read();
    child.kill().expect("end the process");
    let until_closed = child.stdout.take().map(std::io::read_to_string);
    assert_eq!(
        until_closed.expect("the output").ok().as_deref(),
        Some(""),
        "the end of cat's output, which Linux closes once it has released cat's memory and changed the status file's owner"
    );
    let held = read();
    child.wait().expect("collect the process");
    drop(pinned);
    assert_eq!(
        (file_of(&held), held.nlink(), held.len()),
        (file_of(&found), 1, 0),
        "one file with one name and no byte"
    );
    for one in [&found, &held] {
        assert_eq!(repair_mode(one, one, one.uid()), Ok(true), "one owner");
    }
    let root = fs::metadata("/proc").expect("read procfs's root").uid();
    if [found.uid(), held.uid()] == [root; 2] {
        println!("an owner's change: both reads show {root}, the owner of /proc, passed over");
        return;
    }
    assert_ne!(held.uid(), found.uid(), "two owners");
    for owner in [found.uid(), held.uid()] {
        assert_eq!(repair_mode(&found, &held, owner), Err(REFUSED), "{owner}");
    }
}

#[test]
fn an_index_whose_metadata_cannot_be_read_fails_the_repair() {
    let found = fs::symlink_metadata(".").expect("read an entry");
    let long = PathBuf::from("i".repeat(4_096));
    let code = fs::symlink_metadata(&long)
        .expect_err("a path past the kernel's bound")
        .raw_os_error()
        .expect("an operating system error");
    assert_eq!(
        index_owner_only(&long, &found, found.uid()),
        Err(OpenError::Failed {
            step: "read a store file's metadata",
            class: ErrorClass::Io,
            code,
        })
    );
}

#[test]
fn the_repair_s_second_read_sets_0600_passes_a_vanished_name_and_refuses_another_file() {
    let dir = planted("second-read", 0o400);
    let at = index(&dir);
    let owner = fs::metadata(dir.join(FILE_NAME))
        .expect("read the database")
        .uid();
    let owner_only = |at: &Path, found: &fs::Metadata| index_owner_only(at, found, owner);
    let pinned = File::open(&at).expect("hold the index's file");
    set_mode(&at, 0o000);
    let found = fs::symlink_metadata(&at).expect("the first read");
    assert_eq!(owner_only(&at, &found), Ok(()), "an empty index at 0000");
    let after = fs::symlink_metadata(&at).expect("read the repaired index");
    assert_eq!(
        (file_of(&after), after.nlink(), after.len()),
        (file_of(&found), 1, 0),
        "the repair keeps the same file, with one link and no bytes"
    );
    assert_eq!(mode(&at), 0o600, "the index at 0600");
    drop(pinned);
    fs::remove_file(&at).expect("remove the index");
    assert_eq!(owner_only(&at, &found), Ok(()), "a vanished name passes");
    assert!(absent(&at), "the vanished name stays absent");

    let mut grown = File::create_new(&at).expect("make an empty index");
    set_mode(&at, 0o400);
    let found = fs::symlink_metadata(&at).expect("the first read");
    grown.write_all(b"i").expect("give the index one byte");
    drop(grown);
    for (bits, answer) in [
        (0o600, Ok(())),
        (0o400, Err(REFUSED)),
        (0o700, Err(REFUSED)),
    ] {
        set_mode(&at, bits);
        assert_eq!(owner_only(&at, &found), answer, "bytes at {bits:03o}");
        assert_eq!(mode(&at), bits, "bytes at {bits:03o}: the mode stays");
        let held = fs::read(&at).expect("read the index");
        assert_eq!(held, b"i", "bytes at {bits:03o}: the byte stays");
    }

    fs::remove_file(&at).expect("remove the index of one byte");
    let mut grown = File::create_new(&at).expect("make an empty index");
    set_mode(&at, 0o400);
    let found = fs::symlink_metadata(&at).expect("the first read");
    grown.write_all(b"index").expect("give the index bytes");
    drop(grown);
    for (bits, answer) in [
        (0o600, Ok(())),
        (0o400, Err(REFUSED)),
        (0o700, Err(REFUSED)),
    ] {
        set_mode(&at, bits);
        assert_eq!(owner_only(&at, &found), answer, "five bytes at {bits:03o}");
        assert_eq!(mode(&at), bits, "five bytes at {bits:03o}: the mode stays");
        let held = fs::read(&at).expect("read the index");
        assert_eq!(held, b"index", "five bytes at {bits:03o}: the bytes stay");
    }

    let other = dir.with_file_name("other");
    for (bits, second) in [(0o400, "second"), (0o600, "second-0600")] {
        fs::remove_file(&at).expect("remove the row's index");
        File::create_new(&at).expect("make an empty index");
        set_mode(&at, 0o400);
        let original = fs::symlink_metadata(&at).expect("the first read");
        File::create_new(&other).expect("make another file");
        set_mode(&other, bits);
        fs::rename(&other, &at).expect("replace the index");
        let replaced = fs::symlink_metadata(&at).expect("read the replaced index");
        assert_ne!(
            file_of(&replaced),
            file_of(&original),
            "another file at the name"
        );
        assert_eq!(
            owner_only(&at, &original),
            Err(REFUSED),
            "a replaced file at {bits:03o}"
        );
        assert_eq!(mode(&at), bits, "the replaced file keeps its mode");

        set_mode(&at, 0o400);
        let single = fs::symlink_metadata(&at).expect("the first read of one link");
        fs::hard_link(&at, dir.with_file_name(second)).expect("link the index");
        plant(&dir, second);
        set_mode(&at, bits);
        assert_eq!(
            owner_only(&at, &single),
            Err(REFUSED),
            "a second link at {bits:03o}"
        );
        assert_eq!(mode(&at), bits, "the linked index keeps its mode");
    }

    fs::remove_file(&at).expect("remove the last row's index");
    File::create_new(&at).expect("make an empty index");
    set_mode(&at, 0o400);
    let found = fs::symlink_metadata(&at).expect("the first read");
    fs::remove_file(&at).expect("remove the index");
    fs::create_dir(&at).expect("make a directory at the index's name");
    assert_eq!(
        owner_only(&at, &found),
        Err(REFUSED),
        "a directory at the name"
    );
    fs::remove_dir(&at).expect("remove the directory");
    remove(&dir);
}

#[test]
fn open_sets_0600_on_an_empty_log_and_an_empty_index_that_both_stand_at_a_masked_mode() {
    let dir = closed_store("masked-log-and-index");
    let files = [(log(&dir), 0o200), (index(&dir), 0o400)];
    let pins = files.each_ref().map(|(at, bits)| {
        let pin = File::create_new(at).expect("make an empty engine file");
        set_mode(at, *bits);
        pin
    });
    let state = |at: &Path| {
        let found = fs::symlink_metadata(at).expect("read the engine file");
        (file_of(&found), found.len(), mode(at))
    };
    let planted = files.each_ref().map(|(at, _)| state(at));
    assert_eq!(
        planted.map(|(_, length, bits)| (length, bits)),
        [(0, 0o200), (0, 0o400)],
        "the log and the index ahead of the open"
    );
    let seen = Cell::new(None);
    let opened = SqliteStore::enter(
        &dir,
        clock(),
        &|path: &Path| {
            seen.set(Some(files.each_ref().map(|(at, _)| state(at))));
            File::open(path)
        },
        &File::sync_all,
    );
    let store = opened.expect("open beside the masked log and the masked index");
    assert_eq!(
        seen.get(),
        Some(planted.map(|(file, _, _)| (file, 0, 0o600))),
        "when the directory's handle opens, the same empty log and the same empty index stand at 0600"
    );
    store.commit(put(2)).expect("a commit through the handle");
    assert!(holds(&store, 1) && holds(&store, 2), "every record reads");
    assert!(store.fault().is_none(), "no fault stands");
    drop(store);
    drop(pins);
    remove(&dir);
}
