use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use rusqlite::Connection;
use rusqlite::config::DbConfig;
use rusqlite::hooks::{AuthAction, AuthContext, Authorization, TransactionOperation};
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
fn a_held_empty_log_sync_failure_refuses_the_read_and_quarantines_the_store() {
    let (dir, root) = super::stored("held_empty_sync", at(), FIRST);
    let mut store = open(&root);
    store.hold();
    store.sync = failed_at_an_empty_log;
    let read = store.get(at(), &ContentHash::of(FIRST));
    let found = "sync the compartment's log failed: I/O error, code 22";
    assert_eq!(read, Err(unavailable(found)));
    assert!(store.fault().is_some());
    drop(store);
    dir.finish();
}

#[test]
fn a_held_last_close_after_empty_log_admission_keeps_pending_frames_and_cleans_a_fully_copied_log()
{
    for (writes, full) in [(false, false), (true, false), (true, true)] {
        let (dir, root) = super::stored("held_empty_close", at(), FIRST);
        let store = open(&root);
        let file = store.path(at());
        store.hold();
        assert_eq!(
            store.get(at(), &ContentHash::of(FIRST)),
            Ok(Some(FIRST.to_vec()))
        );
        let [initial, empty] = file_and_log(&file);
        assert!(empty.is_empty());
        if writes {
            let peer = open(&root);
            peer.put(at(), SECOND).expect("the peer commits");
            if full {
                let (busy, frames, copied): (i64, i64, i64) = peer.lock().open[&at()]
                    .connection
                    .query_one("PRAGMA wal_checkpoint(FULL)", [], |row| row.try_into())
                    .expect("the peer checkpoints");
                assert!(busy == 0 && frames > 0 && copied == frames);
            }
        }
        let wal = sidecar(&file, "-wal");
        let [main, log] = file_and_log(&file);
        assert_eq!(main != initial, full);
        assert_eq!(!log.is_empty(), writes);
        drop(store);
        assert!(
            fs::read(&file).expect("the closed file") == main,
            "the held close copies no frame"
        );
        if writes && !full {
            assert_eq!(fs::read(&wal).expect("the peer's log"), log);
        } else {
            assert!(!wal.exists() && !sidecar(&file, "-shm").exists());
        }
        if writes {
            read_held(&open(&root), at());
        }
        dir.finish();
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

#[test]
fn a_held_read_under_a_replaced_root_is_refused_ahead_of_a_release_and_keeps_both_files() {
    let (dir, root, file) = killed("held_replaced");
    let before = file_and_log(&file);
    let store = open(&root);
    store.hold();
    let away = dir.join("away");
    made_store(&dir, &away, &[at()]);
    fs::rename(&root, &away).expect("the root moves away");
    dir.made_dir(&away);
    dir.owner_dir(&root);
    for entry in fs::read_dir(&away).expect("the moved root lists") {
        let from = entry.expect("an entry").path();
        let name = from.file_name().expect("an entry's name");
        fs::copy(&from, root.join(name)).expect("a file of the replacement");
    }
    let refusal = unavailable("sync the root failed: other error, code 0");
    for hash in [FIRST, SECOND].map(ContentHash::of) {
        assert_eq!(store.get(at(), &hash), Err(refusal.clone()));
        let within = store.get_within(at(), &hash, 64);
        assert_eq!(within, Err(refusal.clone()));
    }
    assert_eq!(store.fault(), None);
    drop(store);
    let moved = away.join(file.file_name().expect("the file's name"));
    assert!(file_and_log(&moved) == before, "the moved root");
    assert!(file_and_log(&file) == before, "the replacement");
    dir.finish();
}

#[test]
fn a_held_store_that_syncs_nothing_compares_no_root() {
    let dir = fresh("held_no_sync");
    let root = dir.join("root");
    made_store(&dir, &root, &[at()]);
    let store = created(&dir, &root, Durability::NoSync);
    store.put(at(), SECOND).expect("a put");
    store.hold();
    let away = dir.join("away");
    made_store(&dir, &away, &[at()]);
    fs::rename(&root, &away).expect("the root moves away");
    dir.made_dir(&away);
    dir.owner_dir(&root);
    read_held(&store, at());
    drop(store);
    dir.finish();
}

/// Changes a page byte of the frame at index `frame` of the log.
fn change_a_page_byte(file: &Path, frame: usize) {
    let [_, mut log] = file_and_log(file);
    log[32 + frame * FRAME + 124] ^= 1;
    lay(&sidecar(file, "-wal"), &log);
}

const FRAME: usize = 536;

#[test]
fn a_held_read_refuses_whole_puts_behind_a_failing_frame_and_keeps_its_bytes() {
    let line = "whole commits stand in this compartment's log behind a frame that fails; copy the data \
                directory aside with the service stopped and run no word on this root";
    let (dir, root, file) = killed("held_later_puts");
    let store = open(&root);
    for byte in 1..=4 {
        store.put(at(), &[byte; 40]).expect("a put of the case");
    }
    let names = SUFFIXES.map(|suffix| sidecar(&file, suffix));
    let stood = names.each_ref().map(|at| fs::read(at).expect("a file"));
    drop(store);
    let marked = |frame: &usize| stood[1][32 + frame * FRAME + 4..][..4] != [0; 4];
    let marks: Vec<_> = (0..(stood[1].len() - 32) / FRAME).filter(marked).collect();
    assert_eq!(marks.len(), 4, "one mark for each put: {marks:?}");
    for frame in [0, marks[0] + 1] {
        for (at, bytes) in names.iter().zip(&stood) {
            lay(at, bytes);
        }
        change_a_page_byte(&file, frame);
        let before = file_and_log(&file);
        let store = open(&root);
        store.hold();
        let read = store.get(at(), &ContentHash::of(FIRST));
        assert_eq!(read, Err(unavailable(line)), "frame {frame}");
        let step = "find no whole commit behind a frame that fails";
        assert_eq!(store.fault().map(|fault| fault.step), Some(step));
        drop(store);
        assert!(file_and_log(&file) == before, "frame {frame}");
    }
    dir.finish();
}

/// A held store whose `release` ended busy beside a reader at the log's end. The reader has closed.
fn held_back(name: &str) -> (Scratch, FsBlobStore, PathBuf) {
    let (dir, root, file) = killed(name);
    let store = open(&root);
    store.hold();
    read_held(&store, at());
    let wait = std::time::Duration::from_millis(20);
    let mut state = store.lock();
    super::set_wait(state.open.get_mut(&at()).expect("the compartment"), wait);
    drop(state);
    let before = file_and_log(&file);
    let reader = super::open_file(&file).expect("a further connection");
    let kept = DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE;
    reader
        .set_db_config(kept, true)
        .expect("the close copies nothing");
    let pinned = reader.execute_batch("BEGIN; SELECT count(*) FROM blob");
    pinned.expect("a snapshot at the log's end");
    let busy = "empty the compartment's log failed: busy error, code 5";
    assert_eq!(store.release(), Err(unavailable(busy)));
    drop(reader);
    let left = file_and_log(&file);
    assert!(left[0] != before[0], "the pass copied the log's frames");
    assert!(left[1] == before[1], "the log keeps its bytes");
    (dir, store, file)
}

#[test]
fn a_release_that_a_reader_held_back_keeps_the_hold_and_a_later_one_passes() {
    let (dir, store, file) = held_back("held_busy");
    assert_eq!(store.fault(), None);
    let refusal = unavailable("a held store puts nothing ahead of its release");
    assert_eq!(store.put(at(), SECOND), Err(refusal));
    assert_eq!(store.release(), Ok(()));
    assert_eq!(file_and_log(&file)[1].len(), 0, "the log is empty");
    assert_eq!(store.put(at(), FIRST), Ok(ContentHash::of(FIRST)));
    drop(store);
    dir.finish();
}

#[test]
fn a_store_whose_release_a_reader_held_back_changes_nothing_at_its_drop() {
    let (dir, store, file) = held_back("held_busy_drop");
    let left = file_and_log(&file);
    drop(store);
    assert!(file_and_log(&file) == left);
    dir.finish();
}

#[test]
fn a_held_read_refuses_a_log_that_differs_from_a_reader_s_index_and_keeps_its_bytes() {
    let (dir, root, file) = killed("held_behind_an_index");
    let [main, sound] = file_and_log(&file);
    let reader = super::open_file(&file).expect("a further connection");
    let kept = DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE;
    reader
        .set_db_config(kept, true)
        .expect("the close copies nothing");
    let counted = reader.execute_batch("SELECT count(*) FROM blob");
    counted.expect("the reader's index counts the log's frames");
    let (mut marked, mut torn) = (sound.clone(), sound.clone());
    marked[32 + 7] ^= 1;
    torn[24] ^= 0xff;
    let short = sound[..sound.len() - 1].to_vec();
    let logs = [
        ("another mark in the first frame", marked),
        ("another sum in the header", torn),
        ("a log without its last byte", short),
    ];
    for (what, log) in logs {
        lay(&sidecar(&file, "-wal"), &log);
        let store = open(&root);
        store.hold();
        let read = store.get(at(), &ContentHash::of(FIRST));
        let read = read.expect_err(what);
        assert_eq!(read.kind(), PortErrorKind::Unavailable, "{what}");
        let step = "compare the log with the engine's index";
        assert!(read.to_string().contains(step), "{what}: {read}");
        drop(store);
        assert!(file_and_log(&file) == [main.clone(), log], "{what}");
    }
    drop(reader);
    dir.finish();
}

#[test]
fn a_held_read_beside_a_writer_is_refused_busy_and_keeps_its_bytes() {
    let (dir, root, file) = killed("held_beside_a_writer");
    let writer = super::open_file(&file).expect("a further connection");
    let kept = DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE;
    writer
        .set_db_config(kept, true)
        .expect("the close copies nothing");
    let locked = writer.execute_batch("BEGIN IMMEDIATE");
    locked.expect("the writer holds the write lock");
    let before = file_and_log(&file);
    let store = open(&root);
    store.hold();
    let mut state = store.lock();
    let entry = store
        .opened(&mut state, at())
        .expect("the compartment opens");
    super::set_wait(entry.expect("the compartment"), std::time::Duration::ZERO);
    drop(state);
    let busy = "empty the compartment's log failed: busy error, code 5";
    let read = store.get(at(), &ContentHash::of(FIRST));
    assert_eq!(read, Err(unavailable(busy)));
    drop(store);
    assert!(file_and_log(&file) == before);
    drop(writer);
    dir.finish();
}

const MARKED: &str = "empty the compartment's log failed: busy error, code 5";

fn mark(file: &Path, word: u32) {
    let index = OpenOptions::new().write(true).open(sidecar(file, "-shm"));
    let marked = index.and_then(|index| index.write_all_at(&word.to_ne_bytes(), 132));
    marked.expect("the word of the index");
}

/// `peer` keeps the index attached so a later open reuses it.
fn beside_an_index(name: &str) -> (Scratch, FsBlobStore, PathBuf, Connection) {
    let (dir, root, file) = killed(name);
    let peer = super::open_file(&file).expect("a further connection");
    let kept = DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE;
    peer.set_db_config(kept, true)
        .expect("the close copies nothing");
    let counted = peer.execute_batch("SELECT count(*) FROM blob");
    counted.expect("the index counts the log's frames");
    let store = open(&root);
    store.hold();
    (dir, store, file, peer)
}

fn behind_the_comparison(
    store: &FsBlobStore,
    change: impl Fn() + Send + 'static,
) -> Arc<AtomicUsize> {
    let begun = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&begun);
    let mut state = store.lock();
    let entry = store.opened(&mut state, at()).expect("the file opens");
    let hook = move |context: AuthContext<'_>| {
        match context.action {
            AuthAction::Transaction {
                operation: TransactionOperation::Begin,
            } => drop(counted.fetch_add(1, Ordering::SeqCst)),
            AuthAction::Transaction {
                operation: TransactionOperation::Rollback,
            } => change(),
            _ => {}
        }
        Authorization::Allow
    };
    let connection = &mut entry.expect("the compartment").connection;
    connection.authorizer(Some(hook)).expect("the hook");
    begun
}

#[test]
fn a_held_read_over_the_word_is_refused_as_a_first_use_is_and_keeps_its_bytes() {
    for behind in [false, true] {
        let (dir, store, file, peer) = beside_an_index("held_word");
        let before = file_and_log(&file);
        let marking = file.clone();
        let word = u32::from(behind);
        let begun = behind_the_comparison(&store, move || mark(&marking, word));
        mark(&file, u32::from(!behind));
        let read = || store.get(at(), &ContentHash::of(FIRST)).map(drop);
        assert_eq!(read(), Err(unavailable(MARKED)), "behind: {behind}");
        let transactions = begun.load(Ordering::SeqCst);
        assert_eq!(transactions, usize::from(behind), "none over the word");
        let first = open(file.parent().expect("the root"));
        let used = first.get(at(), &ContentHash::of(FIRST)).map(drop);
        assert_eq!(used, Err(unavailable(MARKED)), "a first use");
        assert_eq!((store.fault(), first.fault()), (None, None));
        drop(first);
        assert!(file_and_log(&file) == before, "beside the peer");
        if behind {
            let release = store.release();
            assert_eq!(release, Err(unavailable(MARKED)), "the read stays owed");
        }
        drop(peer);
        drop(store);
        assert!(file_and_log(&file) == before, "behind the last close");
        dir.finish();
    }
}

#[test]
fn a_held_read_whose_index_does_not_read_is_refused_as_a_first_use_is_and_keeps_its_bytes() {
    let compared = "compare the log with the engine's index failed: other error, code 0";
    for (behind, found) in [(false, compared), (true, MARKED)] {
        let (dir, store, file, peer) = beside_an_index("held_unread_index");
        let before = file_and_log(&file);
        let (index, second) = (sidecar(&file, "-shm"), dir.join("second"));
        dir.made_file(&second);
        let name = {
            let second = second.clone();
            move || drop(fs::hard_link(&index, &second))
        };
        match behind {
            true => drop(behind_the_comparison(&store, name)),
            false => {
                let opened = store.opened(&mut store.lock(), at()).map(|_| ());
                opened.expect("the file opens ahead of the second name");
                name();
            }
        }
        let read = store.get(at(), &ContentHash::of(FIRST)).map(drop);
        assert_eq!(read, Err(unavailable(found)), "behind: {behind}");
        assert!(second.exists(), "the index has a second name");
        assert_eq!(store.fault().is_some(), !behind);
        drop(peer);
        drop(store);
        assert!(file_and_log(&file) == before, "behind the last close");
        dir.finish();
    }
}
