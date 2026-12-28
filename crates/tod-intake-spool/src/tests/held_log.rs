#[path = "../../../tod-store-sqlite/tests/support/log_entry.rs"]
mod log_entry;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;

use rusqlite::hooks::{AuthContext, Authorization};
use tod_core::ports::intake::Intake;
use tod_core::records::Timestamp;

use super::{FAIL_METADATA, NOW, arrival, case, other, pragma, source, spool};
use crate::{FILE_NAME, GROWTH, IntakeSpool, LOG, OpenError, THRESHOLD, held_log, sidecar, whole};
use log_entry::{
    FILE, HELD, OTHERS, PIPE, end_of_a_pipe, held_by_a_writer, lay, passes, read_only, unlay,
    with_no_mode_bit,
};

const REFUSED: OpenError = OpenError::Failed { step: LOG, code: 0 };
const UNREADABLE: OpenError = OpenError::Failed {
    step: LOG,
    code: 13,
};

fn log_in(dir: &Path) -> PathBuf {
    let dir = dir.canonicalize().expect("the spool's directory");
    sidecar(&dir.join(FILE_NAME), "-wal")
}

fn hooked(
    handle: &IntakeSpool,
    hook: impl for<'c> FnMut(AuthContext<'c>) -> Authorization + Send + 'static,
) {
    let mut slot = handle.lock();
    let connection = slot.as_mut().expect("a live connection");
    let set = connection.authorizer(Some(hook));
    set.expect("set the authorizer");
}

fn reads(handle: &mut IntakeSpool, log: &Path, key: &str, row: &str) {
    let (readings, hook) = passes("NOOP");
    hooked(handle, hook);
    let name = source("producer");
    for (call, above, ran) in [
        ("append", 1, 0),
        ("append", 0, 1),
        ("ack", 1, 0),
        ("ack", 0, 1),
    ] {
        let key = format!("{key}-{call}-{above}");
        let end = handle.append(&name, &arrival(&key)).expect(row);
        let length = fs::symlink_metadata(log).expect("the log's entry").len();
        let frames = whole(4_096, length);
        assert!(frames > 0, "{row}: the log holds frames");
        handle.threshold = frames + above;
        if call == "ack" {
            handle.ack(&name, end).expect(row);
        } else {
            let next = handle.append(&name, &arrival(&format!("{key}-next")));
            next.expect(row);
        }
        handle.threshold = THRESHOLD;
        assert_eq!(
            readings.swap(0, Ordering::Relaxed),
            ran,
            "{row}: {call} at a threshold {above} above the log's {frames} frames"
        );
    }
}

#[test]
fn an_open_takes_a_regular_log_or_none_and_refuses_each_other_kind_at_the_log_s_name() {
    let mut case = case("held-kinds");
    let (dir, created) = spool(&mut case);
    drop(created);
    let log = log_in(&dir);
    let main = log.with_file_name(FILE_NAME);
    assert!(matches!(held_log(&main), Ok(None)), "no entry");
    let below_a_file = held_log(&main.join("below"));
    assert!(matches!(below_a_file, Ok(None)), "a name under a file");
    for kind in ["no entry", FILE] {
        if kind == FILE {
            lay(kind, &log);
            assert!(matches!(held_log(&main), Ok(Some(_))), "{kind}");
            with_no_mode_bit(&log, |refused| {
                let held = held_log(&main).map(|held| held.is_some());
                let answer = if refused { Err(UNREADABLE) } else { Ok(true) };
                assert_eq!(held, answer, "{kind} with no mode bit");
            });
        }
        let mut handle = IntakeSpool::open(&dir).expect(kind);
        reads(&mut handle, &log, kind, kind);
    }
    for kind in OTHERS {
        lay(kind, &log);
        let opened = IntakeSpool::open(&dir).map(drop);
        assert_eq!(opened, Err(REFUSED), "{kind}: open");
        let _writer = held_by_a_writer(kind, &log);
        assert_eq!(held_log(&main).map(drop), Err(REFUSED), "{kind}: held");
        if kind == PIPE {
            let connection = other(&dir, Duration::from_secs(5));
            let adopted = IntakeSpool::adopt(connection, &main, None, None, &fs::File::sync_all);
            assert_eq!(adopted.map(drop), Err(REFUSED), "{kind}: adopt");
        }
        unlay(kind, &log);
    }
    case.remove();
}

#[test]
fn a_handle_opened_beside_no_log_reads_the_length_of_the_log_that_it_makes() {
    for row in ["create", "open", "open_sole"] {
        let mut case = case("held-made");
        let dir = case.spool("spool");
        let created = IntakeSpool::create(&dir, Timestamp::from_millis(NOW)).expect("create");
        let log = log_in(&dir);
        let mut handle = if row == "create" {
            created
        } else {
            drop(created);
            assert!(!log.exists(), "{row}: a clean close removes the log");
            let opened = match row {
                "open" => IntakeSpool::open(&dir),
                _ => IntakeSpool::open_sole(&dir),
            };
            opened.expect(row)
        };
        assert_eq!(read_only(&log), [HELD], "{row}: one descriptor");
        reads(&mut handle, &log, "made", row);
        assert_eq!(read_only(&log), [HELD], "{row}: the same behind the reads");
        FAIL_METADATA.set(Some(sidecar(&handle.path, "-wal")));
        let failed = handle.append(&source("producer"), &arrival("failed"));
        let failed = failed.expect_err("the read of the log's length fails");
        let detail = "read the spool's metadata failed with code 5";
        assert_eq!(failed.detail(), detail, "{row}");
        assert!(handle.is_dead(), "{row}: the slot is empty");
        assert_eq!(read_only(&log), [], "{row}: none behind the emptied slot");
        drop(handle);
        case.remove();
    }
}

#[test]
fn a_live_handle_reads_its_own_log_behind_each_entry_laid_at_the_name_and_the_next_open_judges_it()
{
    let mut case = case("held-replaced");
    let (dir, created) = spool(&mut case);
    drop(created);
    let (log, aside) = (log_in(&dir), case.path().join("aside"));
    let aside = case.file(aside);
    for kind in [FILE].iter().chain(&OTHERS) {
        let mut handle = IntakeSpool::open(&dir).expect(kind);
        let first = handle.append(&source("producer"), &arrival("first"));
        first.expect("an append into the log");
        fs::rename(&log, &aside).expect("move the log aside");
        lay(kind, &log);
        reads(&mut handle, &aside, "replaced", kind);
        if *kind != FILE {
            let next = IntakeSpool::open(&dir).map(drop);
            assert_eq!(next, Err(REFUSED), "{kind}: the next open");
        }
        unlay(kind, &log);
        fs::rename(&aside, &log).expect("move the log back");
        drop(handle);
        if *kind == FILE {
            lay(kind, &log);
            let mut next = IntakeSpool::open(&dir).expect("the next open");
            reads(&mut next, &log, "next", "the next open's own log");
        }
    }
    case.remove();
}

#[test]
fn a_pipe_at_the_log_s_name_holds_no_append_and_no_acknowledgement() {
    let mut case = case("held-header");
    let (dir, created) = spool(&mut case);
    drop(created);
    let (log, aside) = (log_in(&dir), case.path().join("aside"));
    let aside = case.file(aside);
    let name = source("producer");
    for (call, reserve) in [("append", 2 * GROWTH), ("ack", GROWTH)] {
        let mut handle = IntakeSpool::open(&dir).expect(call);
        let end = handle.append(&name, &arrival(call)).expect(call);
        let second = other(&dir, Duration::ZERO);
        let rows = "SELECT count(*) FROM delivery";
        let rows = second.query_row(rows, [], |row| row.get::<_, i64>(0));
        rows.expect("the second connection opens the log");
        let length = fs::metadata(&log).expect("the log").len();
        let (frames, smallest) = (whole(4_096, length), whole(512, length));
        assert!(0 < frames && frames < smallest, "{call}: the log's frames");
        handle.frames = pragma(&handle, "page_count") + reserve + frames;
        fs::rename(&log, &aside).expect("move the log aside");
        lay(PIPE, &log);
        let answer = match call {
            "append" => handle.append(&name, &arrival("next")).map(drop),
            _ => handle.ack(&name, end),
        };
        let failed = answer.expect_err(call);
        let detail = "read the log's header failed with code 0";
        assert_eq!(failed.detail(), detail, "{call}");
        assert!(handle.is_dead(), "{call}: the slot is empty");
        let lock = second.execute_batch("BEGIN IMMEDIATE; ROLLBACK");
        lock.expect("the second connection takes the write lock");
        unlay(PIPE, &log);
        fs::rename(&aside, &log).expect("move the log back");
    }
    case.remove();
}

#[test]
fn the_header_read_follows_no_link_at_the_log_s_name_and_leaves_no_descriptor_of_its_own() {
    let mut case = case("held-header-kinds");
    let (dir, created) = spool(&mut case);
    drop(created);
    let (log, aside) = (log_in(&dir), case.path().join("aside"));
    let aside = case.file(aside);
    let name = source("producer");
    let kinds = [
        ("the handle's own log", None),
        ("a link to a file", Some(40)),
        ("a link to nothing", Some(40)),
        ("a directory", Some(21)),
        ("a socket", Some(6)),
    ];
    for (kind, code) in kinds {
        let mut handle = IntakeSpool::open(&dir).expect(kind);
        handle.append(&name, &arrival(kind)).expect(kind);
        let second = other(&dir, Duration::ZERO);
        let rows = "SELECT count(*) FROM delivery";
        let rows = second.query_row(rows, [], |row| row.get::<_, i64>(0));
        rows.expect("the second connection opens the log");
        let length = fs::metadata(&log).expect("the log").len();
        let (frames, smallest) = (whole(4_096, length), whole(512, length));
        assert!(0 < frames && frames < smallest, "{kind}: the log's frames");
        handle.frames = pragma(&handle, "page_count") + 2 * GROWTH + frames;
        let next = arrival(&format!("{kind}, next"));
        let Some(code) = code else {
            handle.append(&name, &next).expect("the header is read");
            assert_eq!(read_only(&log), [HELD], "{kind}: the held one alone");
            continue;
        };
        fs::rename(&log, &aside).expect("move the log aside");
        lay(kind, &log);
        let failed = handle.append(&name, &next).expect_err(kind);
        let detail = format!("read the log's header failed with code {code}");
        assert_eq!(failed.detail(), detail, "{kind}");
        assert!(handle.is_dead(), "{kind}: the slot is empty");
        assert_eq!(read_only(&log), [], "{kind}: none at the name");
        let lock = second.execute_batch("BEGIN IMMEDIATE; ROLLBACK");
        lock.expect("the second connection takes the write lock");
        unlay(kind, &log);
        fs::rename(&aside, &log).expect("move the log back");
    }
    case.remove();
}

#[test]
fn an_append_reads_0_where_the_handle_holds_no_log_and_refuses_where_the_seek_fails() {
    let mut case = case("held-unread");
    let (_, mut handle) = spool(&mut case);
    let name = source("producer");
    handle.append(&name, &arrival("a")).expect("append");
    let (readings, hook) = passes("NOOP");
    let hold = |handle: &IntakeSpool, log| {
        let mut slot = handle.lock();
        slot.as_mut().expect("a live connection").log = log;
    };
    hooked(&handle, hook);
    hold(&handle, None);
    handle.threshold = 1;
    handle.append(&name, &arrival("b")).expect("no log");
    assert_eq!(readings.load(Ordering::Relaxed), 0, "no log: no reading");
    hold(&handle, Some(end_of_a_pipe()));
    let failed = handle.append(&name, &arrival("c"));
    let failed = failed.expect_err("a pipe has no end to seek to");
    let detail = "read the spool's metadata failed with code 29";
    assert_eq!(failed.detail(), detail, "the failed seek");
    assert!(handle.is_dead(), "the slot is empty");
    drop(handle);
    case.remove();
}
