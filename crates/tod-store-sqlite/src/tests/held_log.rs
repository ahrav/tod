#[path = "../../tests/support/log_entry.rs"]
mod log_entry;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use rusqlite::hooks::{AuthAction, AuthContext, Authorization, TransactionOperation};
use tod_core::ports::record_store::{CommitError, Expect, RecordStore, Transaction};

use super::{clock, connect, fresh, remove, subject};
use crate::{ErrorClass, FILE_NAME, Meta, OpenError, SqliteStore, held_log, sidecar};
use log_entry::{
    FILE, HELD, OTHERS, end_of_a_pipe, held_by_a_writer, lay, passes, read_only, unlay,
    with_no_mode_bit,
};

const UNREADABLE: OpenError = OpenError::Failed {
    step: "check the log's length",
    class: ErrorClass::Io,
    code: 13,
};

fn made(name: &str) -> (PathBuf, PathBuf, SqliteStore) {
    let dir = fresh(name);
    let store = SqliteStore::create(&dir, clock()).expect("create");
    let main = dir.canonicalize().expect("the directory").join(FILE_NAME);
    (dir, sidecar(&main, "-wal"), store)
}

fn closed(name: &str) -> (PathBuf, PathBuf) {
    let (dir, log, store) = made(name);
    drop(store);
    assert!(!log.exists(), "a clean close removes the log");
    (dir, log)
}

fn put(draw: u128) -> Transaction {
    Transaction::new().put(subject(draw), Expect::Absent)
}

fn hooked(
    store: &SqliteStore,
    hook: impl for<'c> FnMut(AuthContext<'c>) -> Authorization + Send + 'static,
) {
    let mut inner = store.raw();
    let connection = inner.connection.as_mut().expect("a live connection");
    let set = connection.authorizer(Some(hook));
    set.expect("set the authorizer");
}

fn reads(store: &SqliteStore, log: &Path, draw: u128, row: &str) {
    let (passes, hook) = passes("TRUNCATE");
    hooked(store, hook);
    for (next, above, ran) in [(0, 1, 0), (1, 0, 1)] {
        store.commit(put(draw + next)).expect(row);
        let length = fs::symlink_metadata(log).expect("the log's entry").len();
        assert!(length > 32, "{row}: the log holds frames");
        store.raw().bound = length + above;
        store.commit(put(draw + 10 + next)).expect(row);
        store.raw().bound = crate::store::BOUND;
        let passed = passes.swap(0, Ordering::Relaxed);
        assert_eq!(
            passed, ran,
            "{row}: at a bound {above} above the log's {length} bytes"
        );
    }
}

#[test]
fn an_open_takes_a_regular_log_or_none_and_refuses_each_other_kind_at_the_log_s_name() {
    let (dir, log) = closed("held-kinds");
    let main = log.with_file_name(FILE_NAME);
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
        let store = SqliteStore::open(&dir, clock()).expect(kind);
        reads(&store, &log, draw, kind);
        drop(store);
    }
    for kind in OTHERS {
        lay(kind, &log);
        let refused = Err(OpenError::NotRegularFile);
        let opened = SqliteStore::open(&dir, clock()).map(drop);
        assert_eq!(opened, refused, "{kind}: open");
        let _writer = held_by_a_writer(kind, &log);
        assert_eq!(held_log(&main).map(drop), refused, "{kind}: the held open");
        unlay(kind, &log);
    }
    remove(&dir);
}

#[test]
fn settle_answers_the_held_open_s_refusal_and_leaves_the_entry_and_the_file() {
    let (dir, log) = closed("held-settled");
    let main = log.with_file_name(FILE_NAME);
    let bytes = fs::read(&main).expect("the store file's bytes");
    lay("a directory", &log);
    let meta = Meta {
        layout: 0,
        level: 0,
    };
    let settled = SqliteStore::settle(
        connect(&dir),
        clock(),
        false,
        true,
        Some(&main),
        Ok((meta, Vec::new())),
        &fs::File::sync_all,
    );
    assert_eq!(settled.map(drop), Err(OpenError::NotRegularFile));
    assert!(log.is_dir(), "the entry stands");
    assert_eq!(fs::read(&main).expect("the store file"), bytes, "its bytes");
    unlay("a directory", &log);
    remove(&dir);
}

#[test]
fn a_handle_opened_beside_no_log_reads_the_length_of_the_log_that_it_makes() {
    for row in ["create", "open", "from_connection"] {
        let (dir, log, store) = if row == "create" {
            made("held-made")
        } else {
            let (dir, log) = closed("held-made");
            let opened = match row {
                "open" => SqliteStore::open(&dir, clock()),
                _ => SqliteStore::from_connection(connect(&dir), clock()),
            };
            (dir, log, opened.expect(row))
        };
        assert_eq!(read_only(&log), [HELD], "{row}: one descriptor");
        reads(&store, &log, 100, row);
        assert_eq!(read_only(&log), [HELD], "{row}: the same behind the reads");
        drop(store);
        assert_eq!(read_only(&log), [], "{row}: none behind the handle's drop");
        remove(&dir);
    }
}

#[test]
fn a_live_handle_reads_its_own_log_behind_each_entry_laid_at_the_name_and_the_next_open_judges_it()
{
    let (dir, log) = closed("held-replaced");
    let aside = dir.with_file_name("aside");
    for (draw, kind) in (1..).map(|at| at * 100).zip([FILE].iter().chain(&OTHERS)) {
        let store = SqliteStore::open(&dir, clock()).expect(kind);
        store.commit(put(draw + 50)).expect("a commit into the log");
        fs::rename(&log, &aside).expect("move the log aside");
        lay(kind, &log);
        reads(&store, &aside, draw, kind);
        if *kind != FILE {
            let next = SqliteStore::open(&dir, clock()).map(drop);
            assert_eq!(next, Err(OpenError::NotRegularFile), "{kind}: the next");
        }
        unlay(kind, &log);
        fs::rename(&aside, &log).expect("move the log back");
        drop(store);
        if *kind == FILE {
            lay(kind, &log);
            let next = SqliteStore::open(&dir, clock()).expect("the next open");
            reads(&next, &log, draw + 20, "the next open's own log");
        }
    }
    remove(&dir);
}

#[test]
fn a_connection_closed_behind_a_denied_rollback_leaves_no_descriptor_of_the_log() {
    let (dir, log, store) = made("held-closed");
    store.commit(put(1)).expect("the first commit");
    assert_eq!(read_only(&log), [HELD], "one ahead of the denied rollback");
    hooked(&store, |context| match context.action {
        AuthAction::Transaction {
            operation: TransactionOperation::Rollback,
        } => Authorization::Deny,
        _ => Authorization::Allow,
    });
    assert_eq!(
        store.commit(put(1)),
        Err(CommitError::Unavailable),
        "a conflict whose rollback is denied"
    );
    assert!(store.raw().connection.is_none(), "the connection is closed");
    assert_eq!(read_only(&log), [], "none behind the close");
    drop(store);
    remove(&dir);
}

#[test]
fn a_commit_reads_0_where_the_seek_fails_or_the_handle_holds_no_log() {
    let (dir, _, store) = made("held-unread");
    store.commit(put(1)).expect("the first commit");
    let (passes, hook) = passes("TRUNCATE");
    hooked(&store, hook);
    for (draw, log) in [(2, Some(end_of_a_pipe())), (3, None)] {
        store.raw().log = log;
        store.raw().bound = 1;
        store.commit(put(draw)).expect("a commit goes on");
        assert_eq!(
            passes.load(Ordering::Relaxed),
            0,
            "commit {draw} runs no pass"
        );
    }
    drop(store);
    remove(&dir);
}

#[test]
fn a_handle_opened_as_found_holds_its_log_and_each_commit_leaves_the_descriptor_at_the_log_s_end() {
    let (dir, log) = closed("held-place");
    let store = SqliteStore::open_as_found(&dir, clock()).expect("open as found");
    assert_eq!(read_only(&log), [HELD], "one descriptor");
    reads(&store, &log, 100, "open_as_found");
    for draw in [1, 2] {
        let length = fs::symlink_metadata(&log).expect("the log's entry").len();
        store.commit(put(draw)).expect("a commit");
        let place = log_entry::places(&log);
        assert_eq!(place, [length], "commit {draw}: a seek to the end");
    }
    drop(store);
    remove(&dir);
}
