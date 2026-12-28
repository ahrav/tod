#[path = "../../../tod-store-sqlite/tests/support/log_entry.rs"]
mod log_entry;

use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rusqlite::hooks::{AuthAction, AuthContext, Authorization, TransactionOperation};
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::BlobStore;
use tod_core::records::{CompartmentId, ContentHash};

use super::{compartment, created, fresh, made_store, numbered, open, stored};
use crate::file::{held_log, open_file, sidecar};
use crate::{Durability, ErrorClass, FsBlobStore, OpenError};
use log_entry::{
    FILE, HELD, OTHERS, PIPE, end_of_a_pipe, held_by_a_writer, lay, passes, read_only, unlay,
    with_no_mode_bit,
};

const UNREADABLE: OpenError = OpenError::Failed {
    step: "check the log's length",
    class: ErrorClass::Io,
    code: 13,
};

fn at() -> CompartmentId {
    compartment(585)
}

fn put(store: &FsBlobStore, draw: usize, row: &str) {
    let bytes = numbered(draw, 100);
    assert_eq!(
        store.put(at(), &bytes),
        Ok(ContentHash::of(&bytes)),
        "{row}"
    );
}

fn hooked(
    store: &FsBlobStore,
    hook: impl for<'c> FnMut(AuthContext<'c>) -> Authorization + Send + 'static,
) {
    let mut state = store.lock();
    let entry = state.open.get_mut(&at()).expect("the compartment is open");
    let set = entry.connection.authorizer(Some(hook));
    set.expect("set the authorizer");
}

fn reads(store: &FsBlobStore, log: &Path, draw: usize, row: &str) {
    put(store, draw, row);
    let (passes, hook) = passes("TRUNCATE");
    hooked(store, hook);
    for (next, above, ran) in [(1, 1, 0), (2, 0, 1)] {
        put(store, draw + next, row);
        let length = fs::symlink_metadata(log).expect("the log's entry").len();
        assert!(length > 32, "{row}: the log holds frames");
        store.lock().bound = length + above;
        put(store, draw + 10 + next, row);
        store.lock().bound = crate::write::LOG_BOUND;
        let passed = passes.swap(0, Ordering::Relaxed);
        assert_eq!(
            passed, ran,
            "{row}: at a bound {above} above the log's {length} bytes"
        );
    }
}

#[test]
fn an_open_takes_a_regular_log_or_none_and_refuses_each_other_kind_at_the_log_s_name() {
    let (dir, root) = stored("held_kinds", at(), b"first");
    let first = ContentHash::of(b"first");
    let main = open(&root).path(at());
    let log = sidecar(&main, "-wal");
    assert!(matches!(held_log(&main), Ok(None)), "no entry");
    for (draw, kind) in [(100, "no entry"), (200, FILE)] {
        if kind == FILE {
            lay(kind, &log);
            assert!(matches!(held_log(&main), Ok(Some(_))), "{kind}");
            with_no_mode_bit(&log, |refused| {
                let held = held_log(&main).map(|held| held.is_some());
                let answer = if refused { Err(UNREADABLE) } else { Ok(true) };
                assert_eq!(held, answer, "{kind} with no mode bit");
            });
        }
        let store = open(&root);
        let read = store.get(at(), &first);
        assert_eq!(read, Ok(Some(b"first".to_vec())), "{kind}");
        reads(&store, &log, draw, kind);
    }
    for kind in OTHERS {
        lay(kind, &log);
        let refused = Err(OpenError::NotRegularFile);
        let detail = "the compartment's file: NotRegularFile";
        let answer = Err(PortError::new(PortErrorKind::Refused, detail));
        let store = open(&root);
        assert_eq!(store.get(at(), &first), answer, "{kind}: the lazy open");
        let _writer = held_by_a_writer(kind, &log);
        assert_eq!(held_log(&main).map(drop), refused, "{kind}: the held open");
        if kind == PIPE {
            let connection = open_file(&main).expect("open a connection");
            assert_eq!(store.adopt(at(), connection), refused, "{kind}: adopt");
        }
        unlay(kind, &log);
    }
    dir.finish();
}

#[test]
fn an_adopt_whose_first_metadata_read_fails_answers_its_error_and_leaves_no_log_of_its_own() {
    let dir = fresh("held_unshared");
    let name = OsStr::from_bytes(b"root-\xff");
    let root = dir.join(name);
    made_store(&dir, &root, &[at()]);
    let first = created(&dir, &root, Durability::Full).put(at(), b"first");
    assert_eq!(first, Ok(ContentHash::of(b"first")), "the first put");
    let alias = dir.made_file(dir.join("alias"));
    symlink(".", &alias).expect("lay the alias");
    let store = open(&alias.join(name));
    let main = open(&root).path(at());
    let made = ["-wal", "-shm"].map(|suffix| sidecar(&main, suffix));
    let mut connection = open_file(&main).expect("open a connection");
    fs::remove_file(&alias).expect("take the alias away");
    let (both, beside) = (Arc::new(AtomicBool::new(false)), made.clone());
    let seen = Arc::clone(&both);
    let hook = move |context: AuthContext<'_>| {
        match context.action {
            AuthAction::Pragma {
                pragma_name: "database_list",
                ..
            } => symlink(".", &alias).expect("lay the alias again"),
            AuthAction::Pragma {
                pragma_name: "max_page_count",
                ..
            } => seen.store(beside.iter().all(|at| at.exists()), Ordering::Relaxed),
            _ => {}
        }
        Authorization::Allow
    };
    let set = connection.authorizer(Some(hook));
    set.expect("set the authorizer");
    let unread = OpenError::Failed {
        step: "read a compartment file's metadata",
        class: ErrorClass::Io,
        code: 2,
    };
    assert_eq!(store.adopt(at(), connection), Err(unread));
    assert!(both.load(Ordering::Relaxed), "the checks made both files");
    assert_eq!(made.map(|at| at.exists()), [false; 2], "neither stands");
    assert!(store.lock().open.is_empty(), "no compartment is installed");
    drop(store);
    dir.finish();
}

#[test]
fn an_adopt_beside_a_pipe_at_the_log_s_name_refuses_it_ahead_of_its_failed_first_metadata_read() {
    let dir = fresh("held_unshared_pipe");
    let name = OsStr::from_bytes(b"root-\xff");
    let root = dir.join(name);
    made_store(&dir, &root, &[at()]);
    let first = created(&dir, &root, Durability::Full).put(at(), b"first");
    assert_eq!(first, Ok(ContentHash::of(b"first")), "the first put");
    let alias = dir.made_file(dir.join("alias"));
    symlink(".", &alias).expect("lay the alias");
    let store = open(&alias.join(name));
    let main = open(&root).path(at());
    let log = sidecar(&main, "-wal");
    lay(PIPE, &log);
    let _writer = held_by_a_writer(PIPE, &log);
    let mut connection = open_file(&main).expect("open a connection");
    fs::remove_file(&alias).expect("take the alias away");
    let hook = move |context: AuthContext<'_>| {
        if let AuthAction::Pragma {
            pragma_name: "database_list",
            ..
        } = context.action
        {
            symlink(".", &alias).expect("lay the alias again");
        }
        Authorization::Allow
    };
    let set = connection.authorizer(Some(hook));
    set.expect("set the authorizer");
    let refused = Err(OpenError::NotRegularFile);
    assert_eq!(store.adopt(at(), connection), refused, "the held open");
    assert!(store.lock().open.is_empty(), "no compartment is installed");
    drop(store);
    unlay(PIPE, &log);
    dir.finish();
}

#[test]
fn a_handle_opened_beside_no_log_reads_the_length_of_the_log_that_it_makes() {
    for row in ["the lazy open", "adopt"] {
        let (dir, root) = stored("held_made", at(), b"first");
        let store = open(&root);
        let main = store.path(at());
        let log = sidecar(&main, "-wal");
        assert!(!log.exists(), "{row}: a clean close removes the log");
        if row == "adopt" {
            let connection = open_file(&main).expect("open a connection");
            store.adopt(at(), connection).expect(row);
        } else {
            let read = store.get(at(), &ContentHash::of(b"first"));
            assert_eq!(read, Ok(Some(b"first".to_vec())), "{row}");
        }
        assert_eq!(read_only(&log), [HELD], "{row}: one descriptor");
        reads(&store, &log, 100, row);
        assert_eq!(read_only(&log), [HELD], "{row}: the same behind the reads");
        drop(store);
        assert_eq!(read_only(&log), [], "{row}: none behind the handle's drop");
        dir.finish();
    }
}

#[test]
fn a_live_handle_reads_its_own_log_behind_each_entry_laid_at_the_name_and_the_next_open_judges_it()
{
    let (dir, root) = stored("held_replaced", at(), b"first");
    let aside = dir.made_file(dir.join("aside"));
    for (draw, kind) in (1..).map(|at| at * 100).zip([FILE].iter().chain(&OTHERS)) {
        let store = open(&root);
        let log = sidecar(&store.path(at()), "-wal");
        put(&store, draw + 50, kind);
        fs::rename(&log, &aside).expect("move the log aside");
        lay(kind, &log);
        reads(&store, &aside, draw, kind);
        if *kind != FILE {
            let next = open(&root).get(at(), &ContentHash::of(b"first"));
            let kind_of = next.map_err(|error| error.kind());
            assert_eq!(kind_of, Err(PortErrorKind::Refused), "{kind}: the next");
        }
        unlay(kind, &log);
        fs::rename(&aside, &log).expect("move the log back");
        drop(store);
        if *kind == FILE {
            lay(kind, &log);
            reads(&open(&root), &log, draw + 20, "the next open's own log");
        }
    }
    dir.finish();
}

#[test]
fn a_retired_compartment_leaves_no_descriptor_of_its_log_and_the_next_read_opens_one() {
    let (dir, root) = stored("held_retired", at(), b"first");
    let store = open(&root);
    let log = sidecar(&store.path(at()), "-wal");
    put(&store, 1, "ahead of the stuck put");
    assert_eq!(read_only(&log), [HELD], "one ahead of the stuck put");
    hooked(&store, |context| match context.action {
        AuthAction::Insert { table_name: "blob" }
        | AuthAction::Transaction {
            operation: TransactionOperation::Rollback,
        } => Authorization::Deny,
        _ => Authorization::Allow,
    });
    let stuck = store.put(at(), b"second").map_err(|error| error.kind());
    assert_eq!(stuck, Err(PortErrorKind::Unavailable), "the stuck put");
    assert!(store.lock().open.is_empty(), "the compartment is retired");
    assert_eq!(read_only(&log), [], "none behind the retire");
    let read = store.get(at(), &ContentHash::of(b"first"));
    assert_eq!(read, Ok(Some(b"first".to_vec())), "the read opens anew");
    assert_eq!(read_only(&log), [HELD], "one behind the read");
    drop(store);
    dir.finish();
}

#[test]
fn a_put_reads_0_where_the_seek_fails_or_the_handle_holds_no_log() {
    let (dir, root) = stored("held_unread", at(), b"first");
    let store = open(&root);
    put(&store, 1, "the first put");
    let (passes, hook) = passes("TRUNCATE");
    hooked(&store, hook);
    for (draw, log) in [(2, Some(end_of_a_pipe())), (3, None)] {
        let mut state = store.lock();
        let entry = state.open.get_mut(&at()).expect("the compartment is open");
        entry.share.as_mut().expect("its share").1 = log;
        state.bound = 1;
        drop(state);
        put(&store, draw, "a put goes on");
        assert_eq!(passes.load(Ordering::Relaxed), 0, "put {draw} runs no pass");
    }
    drop(store);
    dir.finish();
}

#[test]
fn a_put_that_is_no_repeat_leaves_the_held_descriptor_at_the_log_s_end_and_a_repeat_moves_it_not() {
    let (dir, root) = stored("held_place", at(), b"first");
    let store = open(&root);
    let log = sidecar(&store.path(at()), "-wal");
    put(&store, 1, "the first put");
    let length = fs::symlink_metadata(&log).expect("the log's entry").len();
    put(&store, 2, "a put that is no repeat");
    assert_eq!(log_entry::places(&log), [length], "a seek to the end");
    let longer = fs::symlink_metadata(&log).expect("the log's entry").len();
    assert!(longer > length, "the put lengthened the log");
    put(&store, 2, "a repeat");
    assert_eq!(
        log_entry::places(&log),
        [length],
        "a repeat reads no length"
    );
    drop(store);
    dir.finish();
}
