use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use tod::serve::layout::{SINK, SPOOL};
use tod::serve::stop::Stop;
use tod::serve::{References, Stops};
use tod::stores::{BLOBS, RECORDS};
use tod_blob_fs::FsBlobStore;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
use tod_core::records::{
    CompartmentId, ContentHash, Key, Position, ScopeId, SourceCursor, SourceId, Timestamp,
};
use tod_intake_spool::{IntakeSpool, LOCK_FILE};
use tod_store_sqlite::{Sole, Store};

use super::kept_files::{
    Laid, age, close_keeping, files, is_aged, killed_at_its_first_wait, lay, run_keeping, word,
};
use crate::support::{self, Case, LINE, START, StoreClock};

/// The base of the spool that a first start at the store time `START` makes.
const BASE: u64 = START << 20;

fn data(case: &Case) -> PathBuf {
    case.layout().data().to_path_buf()
}

fn killed_life(case: &Case, ids: &[&str]) {
    support::append(&case.layout(), ids);
    killed_at_its_first_wait("child", case);
}

/// A root that a first start made and whose service took one delivery in and ended by signal 9.
fn killed(name: &str) -> Case {
    let case = Case::new(name);
    assert_eq!(crate::start(&case), 0);
    killed_life(&case, &["a"]);
    case
}

fn laid(case: &Case) -> Laid {
    let laid = Laid::of(case);
    let logs = laid.logs();
    let framed = logs.iter().filter(|(_, length)| *length > 32).count();
    assert_eq!((logs.len(), framed), (3, 3), "{logs:?}");
    laid
}

/// The root of a second killed life with the files of `part` of the first.
fn two_lives(name: &str, part: &str) -> Case {
    let case = killed(name);
    let older = files(&data(&case).join(part));
    killed_life(&case, &["b", "c"]);
    lay(&older);
    case
}

fn refused(case: &Case, laid: &Laid, line: &str) {
    laid.refuses_the_words(line);
    laid.refuses_in_process(case, line, || crate::start(case));
    let spawn = || support::spawn("child", crate::CHILD, case.root(), &LINE);
    laid.refuses_two_starts(case, line, spawn);
}

fn at(case: &Case, reason: &str, part: &str, found: &str) -> String {
    format!("{reason}: {}: {found}", data(case).join(part).display())
}

fn above(case: &Case) -> String {
    let (acked, cursor) = (BASE + 3, BASE + 1);
    let found =
        format!("the acknowledged position {acked} stands above the stored cursor {cursor}");
    at(case, "spool", SPOOL, &found)
}

#[test]
fn k1_a_root_of_two_lives_is_refused_and_keeps_each_main_file_and_each_log() {
    let case = two_lives("refused-older-records", RECORDS);
    refused(&case, &laid(&case), &above(&case));
    case.finish();
    let case = two_lives("refused-older-spool", SPOOL);
    let (cursor, last) = (BASE + 3, BASE + 1);
    let found = format!("the stored cursor {cursor} stands past the last position {last}");
    refused(&case, &laid(&case), &at(&case, "spool", SPOOL, &found));
    case.finish();
}

#[test]
fn k2_a_changed_header_of_the_spool_s_log_is_refused_and_keeps_the_record_store_s_files() {
    for byte in [16, 24] {
        let case = killed("refused-spool-header");
        let log = data(&case).join(SPOOL).join("spool.db-wal");
        let mut bytes = fs::read(&log).expect("the spool's log");
        bytes[byte] ^= 0xff;
        fs::write(&log, bytes).expect("the changed header");
        let found = "compare the log with the engine's index failed with code 0";
        refused(&case, &laid(&case), &at(&case, "spool", SPOOL, found));
        case.finish();
    }
}

fn records(case: &Case) -> Store<Sole> {
    support::open_records(&case.layout(), &StoreClock::at(START))
}

fn planted(case: &Case, expect: impl Fn(u64) -> Expect, change: impl FnOnce(&mut SourceCursor)) {
    let records = records(case);
    let row = records.get(&Key::SourceCursor(support::source()));
    let row = row.expect("a read").expect("the cursor");
    let expect = expect(row.version());
    let Record::SourceCursor(mut cursor) = row.into_record() else {
        panic!("a cursor");
    };
    change(&mut cursor);
    let planted = Transaction::new().put(Record::SourceCursor(cursor), expect);
    records.commit(planted).expect("the planted cursor");
    close_keeping(&data(case).join(RECORDS), records);
}

fn compartment(case: &Case) -> PathBuf {
    let blobs = data(case).join(BLOBS);
    let mut names = support::listing(&blobs).into_iter().map(|(name, _)| name);
    let file = names.find(|name| tod_blob_fs::is_compartment_file(name.as_ref()));
    blobs.join(file.expect("the compartment's file"))
}

fn another_source(case: &Case) -> String {
    for name in ["second", "third"] {
        let source = SourceId::new(name).expect("a source");
        planted(case, |_| Expect::Absent, |cursor| cursor.source = source);
    }
    let found = "the store holds another count of source cursors than one";
    at(case, "stores", RECORDS, found)
}

fn another_compartment(case: &Case) -> String {
    let other = ScopeId::mint(Timestamp::from_millis(START), 99).expect("a scope id");
    let change = |cursor: &mut SourceCursor| cursor.compartment = CompartmentId::of(other);
    planted(case, Expect::Version, change);
    let found = "the registration names another compartment, grant or publish set";
    at(case, "stores", RECORDS, found)
}

fn no_blob_of_no_bytes(case: &Case) -> String {
    let removed = run_keeping(
        &compartment(case),
        "DELETE FROM blob WHERE length(data) = 0",
    );
    assert_eq!(removed, 1, "the blob of no bytes");
    let found = "the blob of no bytes does not read back: absent";
    at(case, "stores", BLOBS, found)
}

fn no_event(case: &Case) -> String {
    let dir = data(case).join(SPOOL);
    let spool = IntakeSpool::open(&dir).expect("the case's handle");
    let last = spool.append(&support::source(), &support::arrival("b"));
    let last = last.expect("a delivery");
    close_keeping(&dir, spool);
    planted(case, Expect::Version, |cursor| cursor.position = last);
    let last = Position::get(last);
    let found =
        format!("the delivery at position {last}, under the stored cursor {last}, has no event");
    at(case, "spool", SPOOL, &found)
}

#[test]
fn k3_a_refused_registration_keeps_each_main_file_and_each_log() {
    let faults: [fn(&Case) -> String; 4] = [
        another_source,
        another_compartment,
        no_blob_of_no_bytes,
        no_event,
    ];
    for fault in faults {
        let case = killed("refused-registration");
        let line = fault(&case);
        refused(&case, &laid(&case), &line);
        case.finish();
    }
}

fn second_name(sink: &Path) -> PathBuf {
    sink.with_file_name("sink.second")
}

/// Stands as the start's read of a pair, behind its first check of the sink, and gives the sink a second name.
fn named_again(main: &Path) -> Option<&'static str> {
    let data = main.ancestors().nth(2).expect("the data directory");
    let sink = data.join(SINK);
    let made = fs::hard_link(&sink, second_name(&sink));
    let stands = |error: &std::io::Error| error.kind() == std::io::ErrorKind::AlreadyExists;
    assert!(made.as_ref().map_or_else(stands, |()| true), "{made:?}");
    None
}

#[test]
fn k4_a_refused_sink_keeps_each_store_and_a_refused_root_keeps_the_sink_s_part_line() {
    let case = killed("refused-sink");
    let sink = data(&case).join(SINK);
    let mut masked = laid(&case);
    masked.masked = Some((sink.clone(), 0o200));
    let denied = "Permission denied (os error 13)";
    refused(&case, &masked, &at(&case, "sink", SINK, denied));
    masked.masked = Some((sink.clone(), 0o400));
    let found = format!("the destination file could not be opened: {denied}");
    refused(&case, &masked, &at(&case, "sink", SINK, &found));

    let laid = Laid::of(&case);
    let (layout, clock) = (case.layout(), StoreClock::at(START));
    let hooked = || {
        let mut fns = support::fns();
        fns.read_pair = named_again;
        fns
    };
    let user = crate::user(&case);
    let found = format!("a file, mode 0600, user {user}, 2 names");
    let line = at(&case, "sink", SINK, &found);
    laid.refuses_in_process(&case, &line, || {
        let mut host = support::host(&clock, support::done_at_first_wait(), support::no_stops());
        host.fns = hooked();
        let status = support::entry(support::line(), case.root(), host);
        fs::remove_file(second_name(&sink)).expect("the second name goes");
        status
    });
    let judged = laid.around("a judgment that meets a second name", || {
        let lease = tod::stores::lock(layout.data()).expect("the root's lease");
        let user = crate::user(&case);
        let judged = tod::serve::setup::judge(layout.data(), user, &clock.host(), lease, hooked());
        fs::remove_file(second_name(&sink)).expect("the second name goes");
        judged.map(drop)
    });
    let refusal = judged.expect_err("a refusal").to_string();
    assert_eq!(refusal, line);
    case.finish();

    let case = two_lives("refused-part-line", RECORDS);
    let part = br#"{"key":"torn"#;
    assert_eq!(part.len(), 12);
    fs::write(data(&case).join(SINK), part).expect("a part line");
    refused(&case, &self::laid(&case), &above(&case));
    case.finish();
}

#[test]
fn k4_a_refused_root_is_named_ahead_of_a_sink_that_does_not_open() {
    let case = two_lives("refused-ahead-of-sink", RECORDS);
    let mut masked = laid(&case);
    masked.masked = Some((data(&case).join(SINK), 0o400));
    refused(&case, &masked, &above(&case));
    case.finish();
}

fn level(case: &Case) -> i64 {
    let main = data(case).join(RECORDS).join(tod_store_sqlite::FILE_NAME);
    let store = rusqlite::Connection::open(main).expect("a connection of the case");
    let level = store.query_row("SELECT form_level FROM meta", [], |row| row.get(0));
    level.expect("the form level")
}

#[test]
fn k5_a_start_that_refuses_a_root_leaves_its_form_level() {
    let case = two_lives("refused-level", RECORDS);
    let main = data(&case).join(RECORDS).join(tod_store_sqlite::FILE_NAME);
    let lowered = run_keeping(&main, "UPDATE meta SET form_level = 2");
    assert_eq!(lowered, 1, "the meta row");
    refused(&case, &laid(&case), &above(&case));
    assert_eq!(level(&case), 2);
    case.finish();
}

/// Moving `LOCK_FILE` prevents the producer from joining on the first start.
#[test]
fn a_start_runs_a_pending_layout_step_ahead_of_its_refusal() {
    let case = two_lives("refused-layout", RECORDS);
    let records = data(&case).join(RECORDS);
    let main = records.join(tod_store_sqlite::FILE_NAME);
    for sql in [
        "DROP INDEX record_at_restart_bound",
        "ALTER TABLE record DROP COLUMN at_restart_bound",
        "PRAGMA user_version = 3",
        "UPDATE meta SET layout = 3",
    ] {
        run_keeping(&main, sql);
    }
    let start = || {
        let ran = support::spawn("child", crate::CHILD, case.root(), &LINE);
        (ran.status.code(), crate::stderr(&ran))
    };
    let lock = data(&case).join(SPOOL).join(LOCK_FILE);
    let moved = case.root().join("moved.lock");
    fs::rename(&lock, &moved).expect("the lock file moves away");
    let ran = laid(&case).around("a start whose producer does not join", start);
    assert_eq!(ran, (Some(1), unjoined(&case)));
    fs::rename(&moved, &lock).expect("the lock file moves back");
    fs::write(data(&case).join(SINK), br#"{"key":"torn"#).expect("a part line");
    let mut laid = laid(&case);
    laid.changing = Some(records);
    let ran = laid.around("a start that runs the layout step", start);
    assert_eq!(ran, (Some(1), format!("tod serve: {}\n", above(&case))));
    let store = rusqlite::Connection::open(main).expect("a connection of the case");
    let layout = store.query_row("SELECT layout FROM meta", [], |row| row.get::<_, i64>(0));
    assert_eq!(layout, Ok(tod_store_sqlite::LAYOUT));
    drop(store);
    case.finish();
}

fn emptied(case: &Case, what: &str) {
    let found = Laid::of(case);
    let logs = found.logs();
    assert!(
        logs.iter().all(|(_, length)| *length == 0),
        "{what}: {logs:?}"
    );
}

#[test]
fn k7_a_word_and_a_start_that_pass_empty_each_log() {
    let case = killed("passed-word");
    laid(&case);
    let ran = word("status", &data(&case));
    assert_eq!(ran.status.code(), Some(0), "{ran:?}");
    emptied(&case, "tod status");
    case.finish();

    let case = killed("passed-replacement");
    laid(&case);
    let ran = word("replace-spool", &data(&case));
    assert_eq!(ran.status.code(), Some(0), "{ran:?}");
    emptied(&case, "tod replace-spool");
    case.finish();

    let case = killed("passed-start");
    laid(&case);
    assert_eq!(crate::start(&case), 0);
    emptied(&case, "a start");
    case.finish();
}

fn records_log(case: &Case) -> u64 {
    let log = data(case).join(RECORDS).join("store.db-wal");
    fs::metadata(log).map_or(0, |log| log.len())
}

#[test]
fn a_word_and_an_open_of_the_two_stores_empty_the_record_store_s_log() {
    let case = killed("passed-pause");
    assert!(records_log(&case) > 32);
    let ran = word("pause", &data(&case));
    assert_eq!(ran.status.code(), Some(0), "{ran:?}");
    assert_eq!(records_log(&case), 0, "tod pause");
    case.finish();

    let case = killed("passed-open");
    assert!(records_log(&case) > 32);
    let stores = tod::stores::open_on(&data(&case), StoreClock::at(START).host());
    let stores = stores.expect("the two stores open");
    assert_eq!(records_log(&case), 0, "stores::open_on");
    drop(stores);
    case.finish();
}

#[test]
fn an_open_of_the_two_stores_over_a_quarantined_handle_keeps_the_record_store_s_files() {
    let case = killed("refused-open");
    let records = data(&case).join(RECORDS);
    let laid = laid(&case);
    let opened = laid.around("an open with no directory handle", || {
        let mode = |bits| fs::set_permissions(&records, fs::Permissions::from_mode(bits));
        mode(0o300).expect("a directory that does not read");
        let opened = tod::stores::open_on(&data(&case), StoreClock::at(START).host());
        mode(0o700).expect("the directory reads again");
        opened.map(drop)
    });
    let refusal = opened.expect_err("a quarantined handle");
    let quarantined = matches!(refusal, tod::stores::Error::Quarantined(_));
    assert!(quarantined, "{refusal:?}");
    case.finish();
}

fn unjoined(case: &Case) -> String {
    let found = "hold the live spool failed with code 0";
    format!("tod serve: {}\n", at(case, "spool", SPOOL, found))
}

/// The start waits out the spool's bound of 5,000 ms once, since no lock file lets the producer join.
#[test]
fn k12_a_refused_producer_keeps_each_main_file_and_each_log() {
    let case = killed("refused-producer");
    let lock = data(&case).join(SPOOL).join(LOCK_FILE);
    fs::rename(lock, case.root().join("moved.lock")).expect("the lock file moves away");
    let laid = laid(&case);
    let start = || support::spawn("child", crate::CHILD, case.root(), &LINE);
    let ran = laid.around("a start with no lock file", start);
    assert_eq!(ran.status.code(), Some(1), "{ran:?}");
    assert_eq!(crate::stderr(&ran), unjoined(&case));
    let health = support::status(&case.layout());
    assert_eq!(health, support::unhealthy("spool"));
    let ran = word("status", &data(&case));
    assert_eq!(ran.status.code(), Some(0), "no producer joins: {ran:?}");
    case.finish();
}

fn change_the_header(log: &Path) {
    let mut bytes = fs::read(log).expect("the log");
    bytes[24] ^= 0xff;
    fs::write(log, bytes).expect("the changed header");
}

fn changing(log: PathBuf) -> Stops {
    let clears = AtomicUsize::new(0);
    support::stops(move |stop| {
        if let Stop::Cleared = stop
            && clears.fetch_add(1, Ordering::SeqCst) == 1
        {
            change_the_header(&log);
        }
    })
}

fn start_with(root: &Path, words: Vec<OsString>, stops: Stops) -> u8 {
    start_over(root, words, stops, support::references())
}

fn start_over(root: &Path, words: Vec<OsString>, stops: Stops, references: References) -> u8 {
    let clock = StoreClock::at(START);
    let host = support::host(&clock, support::done_at_first_wait(), stops);
    let stand_in = support::StandIn::serving(&support::keys());
    let (client, names) = (stand_in.program(), Default::default());
    tod::serve::entry(words, root, host, references, client, names)
}

#[test]
fn changing_child() {
    let Some((log, words)) = support::role() else {
        return;
    };
    let root = std::env::current_dir().expect("the child's working directory");
    let status = start_with(&root, words, changing(log.into()));
    std::process::exit(i32::from(status));
}

fn unacknowledged(name: &str) -> Case {
    let case = Case::new(name);
    assert_eq!(crate::start(&case), 0);
    let dir = data(&case).join(SPOOL);
    let spool = IntakeSpool::open(&dir).expect("the case's handle");
    let last = spool.append(&support::source(), &support::arrival("a"));
    last.expect("a delivery");
    close_keeping(&dir, spool);
    let files = files(&dir);
    killed_at_its_first_wait("child", &case);
    lay(&files);
    laid(&case);
    case
}

#[test]
fn a_failed_second_step_is_refused_and_leaves_the_logs_behind_it() {
    let refused = "the record store's adapter refused the store";
    let unread = "the blob of no bytes does not read back: unavailable";
    let step = "compare the log with the engine's index failed";
    let parts = [
        (
            "stores",
            "",
            format!(": {refused}: {step}: other error, code 0"),
        ),
        (
            "stores",
            "/blobs",
            format!(": {unread}: {step}: other error, code 0"),
        ),
        ("spool", "/spool", format!(": {step} with code 0")),
    ];
    for (failing, (reason, part, found)) in parts.into_iter().enumerate() {
        let case = unacknowledged("refused-second-step");
        let compartment = compartment(&case);
        let name = compartment.to_str().expect("a UTF-8 name");
        let logs = [
            data(&case).join(RECORDS).join("store.db-wal"),
            PathBuf::from(format!("{name}-wal")),
            data(&case).join(SPOOL).join("spool.db-wal"),
        ];
        let log = logs[failing].to_str().expect("a UTF-8 name");
        let behind = logs[failing + 1..].iter().flat_map(|log| {
            let main = log.to_str().and_then(|name| name.strip_suffix("-wal"));
            [log.clone(), main.expect("a UTF-8 name").into()]
        });
        let read = |at: PathBuf| {
            age(&at);
            (at.clone(), fs::read(at).expect("a file of a later store"))
        };
        let behind: Vec<_> = behind.map(read).collect();
        let child = "service::refused_root::changing_child";
        let ran = support::spawn(child, log, case.root(), &LINE);
        let data = data(&case);
        let line = format!("tod serve: {reason}: {}{part}{found}\n", data.display());
        assert_eq!((ran.status.code(), crate::stderr(&ran)), (Some(1), line));
        let health = support::status(&case.layout());
        assert_eq!(health, support::unhealthy(reason), "{log}");
        let lengths = logs.map(|log| fs::metadata(log).map_or(0, |log| log.len()));
        let emptied = lengths.map(|length| length == 0);
        assert_eq!(emptied, [failing > 0, failing > 1, false], "{lengths:?}");
        for (at, bytes) in behind {
            assert!(
                is_aged(&at) && fs::read(&at).is_ok_and(|now| now == bytes),
                "{}",
                at.display()
            );
        }
        case.finish();
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_start_refused_behind_its_first_write_closes_each_store_ahead_of_the_lease() {
    use crate::support::watch::{CLOSE_NOWRITE, CLOSE_WRITE, Queue};
    for reason in ["stores", "connections", "listener"] {
        let case = unacknowledged("refused-close-order");
        let [records, blobs, spool] = [RECORDS, BLOBS, SPOOL].map(|part| data(&case).join(part));
        let mut references = support::references();
        let stops = if reason == "stores" {
            changing(records.join("store.db-wal"))
        } else if reason == "listener" {
            references.key = None;
            support::no_stops()
        } else {
            let kind = tod_core::ports::record_store::RecordKind::Connection.code();
            let sql = format!("UPDATE record SET body = x'00' WHERE kind = {kind}");
            let changed = run_keeping(&records.join(tod_store_sqlite::FILE_NAME), &sql);
            assert_eq!(changed, 2, "the two connection rows");
            support::no_stops()
        };
        let mains = [
            records.join(tod_store_sqlite::FILE_NAME),
            compartment(&case),
            spool.join(tod_intake_spool::FILE_NAME),
        ];
        let watched = vec![data(&case), records, blobs, spool];
        let mut queue = Queue::new(watched, CLOSE_WRITE | CLOSE_NOWRITE);
        let status = start_over(case.root(), support::line(), stops, references);
        let events = queue.drain();
        let health = support::status(&case.layout());
        assert_eq!((status, health), (1, support::unhealthy(reason)));
        let last = |at: &Path| {
            events
                .iter()
                .rposition(|(dir, _, name)| dir.join(name) == *at)
        };
        let lease = last(&data(&case)).expect("the lease's close");
        for main in mains {
            let closed = last(&main).expect("a store's close");
            assert!(closed < lease, "{reason}: {}: {events:?}", main.display());
        }
        case.finish();
    }
}

#[test]
fn k3_whole_puts_behind_a_failing_frame_of_the_compartment_keep_each_main_file_and_each_log() {
    const FRAME: usize = 536;
    let case = killed("refused-later-puts");
    let main = compartment(&case);
    for _ in 0..3 {
        assert_eq!(run_keeping(&main, "UPDATE meta SET id = id"), 1);
    }
    let log = PathBuf::from(format!("{}-wal", main.to_str().expect("a UTF-8 name")));
    let sound = fs::read(&log).expect("the compartment's log");
    let marked = |frame: &usize| sound[32 + frame * FRAME + 4..][..4] != [0; 4];
    let marks: Vec<_> = (0..(sound.len() - 32) / FRAME).filter(marked).collect();
    assert!(marks.len() > 3, "{marks:?}");
    let found = "the blob of no bytes does not read back: unavailable: whole commits stand in this compartment's \
                 log behind a frame that fails; copy the data directory aside with the service stopped and run no \
                 word on this root";
    fs::write(data(&case).join(SINK), br#"{"key":"torn"#).expect("a part line");
    for frame in [0, marks[0] + 1] {
        let mut changed = sound.clone();
        changed[32 + frame * FRAME + 124] ^= 1;
        fs::write(&log, changed).expect("the changed log");
        refused(&case, &laid(&case), &at(&case, "stores", BLOBS, found));
    }
    case.finish();
}

#[test]
fn reading_child() {
    let Some((main, words)) = support::role() else {
        return;
    };
    let root = std::env::current_dir().expect("the child's working directory");
    let clears = AtomicUsize::new(0);
    let stops = support::stops(move |stop| {
        if let Stop::Cleared = stop
            && clears.fetch_add(1, Ordering::SeqCst) == 1
        {
            let reader = rusqlite::Connection::open(&main).expect("a reader");
            let pinned = reader.execute_batch("BEGIN; SELECT count(*) FROM record");
            pinned.expect("a snapshot at the log's end");
            std::mem::forget(reader);
        }
    });
    std::process::exit(i32::from(start_with(&root, words, stops)));
}

/// The start waits out the record store's bound of 5,000 ms once, since the reader ends with the start's process.
#[test]
fn a_start_whose_first_second_step_a_reader_holds_back_leaves_the_later_stores() {
    let case = unacknowledged("refused-held-back-step");
    let records = data(&case).join(RECORDS);
    let main = records.join(tod_store_sqlite::FILE_NAME);
    let main = main.to_str().expect("a UTF-8 name");
    let mut laid = laid(&case);
    laid.changing = Some(records);
    let child = "service::refused_root::reading_child";
    let start = || support::spawn(child, main, case.root(), &LINE);
    let ran = laid.around("a start beside a reader", start);
    let found = "the record store's adapter refused the store: empty the store's log failed: busy error, code 5";
    let line = format!("tod serve: stores: {}: {found}\n", data(&case).display());
    assert_eq!((ran.status.code(), crate::stderr(&ran)), (Some(1), line));
    let health = support::status(&case.layout());
    assert_eq!(health, support::unhealthy("stores"));
    case.finish();
}

fn large() -> Vec<u8> {
    vec![7; 2_200_000]
}

fn sidecar(main: &Path, suffix: &str) -> PathBuf {
    PathBuf::from(format!("{}{suffix}", main.to_str().expect("a UTF-8 name")))
}

fn index_word(case: &Case) -> u32 {
    let index = fs::read(sidecar(&compartment(case), "-shm")).expect("the index");
    u32::from_ne_bytes(index[132..136].try_into().expect("a word"))
}

fn long(name: &str) -> (Case, CompartmentId) {
    let case = Case::new(name);
    assert_eq!(crate::start(&case), 0);
    let stores = tod::stores::open(&data(&case)).expect("the two stores open");
    let at = CompartmentId::of(support::registered(&stores.records));
    let stored = stores.blobs.put(at, &large());
    assert_eq!(stored, Ok(ContentHash::of(&large())));
    drop(stores);
    let records = data(&case).join(RECORDS).join(tod_store_sqlite::FILE_NAME);
    let spool = data(&case).join(SPOOL).join(tod_intake_spool::FILE_NAME);
    for (main, table) in [(records, "meta"), (spool, "base")] {
        let framed = run_keeping(&main, &format!("UPDATE {table} SET id = id"));
        assert_eq!(framed, 1, "{table}");
    }
    let log = fs::metadata(sidecar(&compartment(&case), "-wal")).expect("the log");
    assert!(log.len() >= 32 + 4_096 * 536, "{} bytes", log.len());
    assert_eq!(index_word(&case), 1, "an unsynced copy");
    (case, at)
}

/// An `F_OFD_SETLK` lock belongs to the open file description, so closing another descriptor of the index leaves it.
#[cfg(target_os = "linux")]
fn attached(case: &Case) -> fs::File {
    use std::os::fd::AsRawFd;
    let mut options = fs::File::options();
    let index = options.read(true).write(true);
    let index = index.open(sidecar(&compartment(case), "-shm"));
    let index = index.expect("the index");
    let lock = libc::flock {
        l_type: libc::F_RDLCK as libc::c_short,
        l_whence: libc::SEEK_SET as libc::c_short,
        l_start: 128,
        l_len: 1,
        l_pid: 0,
    };
    // SAFETY: `lock` is an initialized `flock` record that outlives the call, and `index` is an open descriptor.
    let set = unsafe { libc::fcntl(index.as_raw_fd(), libc::F_OFD_SETLK, &raw const lock) };
    assert_eq!(set, 0, "{}", std::io::Error::last_os_error());
    index
}

fn marked(case: &Case, at: CompartmentId) -> String {
    let blobs = FsBlobStore::open(&data(case).join(BLOBS)).expect("the blob store opens");
    let used = blobs.get(at, &ContentHash::of(&[]));
    let used = used.expect_err("a first use over the word").to_string();
    let text = "unavailable: empty the compartment's log failed: busy error, code 5";
    assert_eq!(used, text);
    let found = format!("the blob of no bytes does not read back: {used}");
    self::at(case, "stores", BLOBS, &found)
}

fn serves(case: &Case, at: CompartmentId, ids: &[&str]) {
    assert_eq!(crate::start(case), 0);
    assert_eq!(support::status(&case.layout()), support::healthy());
    support::delivered(&case.layout(), &StoreClock::at(START), ids);
    let stores = tod::stores::open(&data(case)).expect("the two stores open");
    let read = stores.blobs.get(at, &ContentHash::of(&large()));
    assert!(read == Ok(Some(large())), "the payload of the long log");
}

#[test]
fn a_held_judgment_over_a_long_log_passes_and_keeps_each_byte_and_the_start_behind_it_serves() {
    let (case, at) = long("passed-long-log");
    let sink = data(&case).join(SINK);
    let mut masked = laid(&case);
    masked.masked = Some((sink, 0o400));
    let found = "the destination file could not be opened: Permission denied (os error 13)";
    refused(&case, &masked, &self::at(&case, "sink", SINK, found));
    support::append(&case.layout(), &["a"]);
    serves(&case, at, &["a"]);
    case.finish();
}

#[cfg(target_os = "linux")]
#[test]
fn a_status_and_a_start_over_the_word_are_refused_as_a_first_use_is_and_keep_each_file() {
    let (case, at) = long("refused-word");
    let holder = attached(&case);
    let laid = laid(&case);
    let line = marked(&case, at);
    laid.refuses_the_word("status", &format!("the stores did not open: {line}"));
    laid.refuses_in_process(&case, &line, || crate::start(&case));
    let spawn = || support::spawn("child", crate::CHILD, case.root(), &LINE);
    laid.refuses_two_starts(&case, &line, spawn);
    assert_eq!(index_word(&case), 1, "behind the last refusal");
    drop(holder);
    support::append(&case.layout(), &["a"]);
    serves(&case, at, &["a"]);
    case.finish();
}

#[cfg(target_os = "linux")]
#[test]
fn a_replacement_over_a_long_log_and_over_the_word_is_refused_and_keeps_each_file() {
    let (case, at) = long("refused-word-replacement");
    let dir = data(&case).join(SPOOL);
    let spool = IntakeSpool::open(&dir).expect("the case's handle");
    let last = spool.append(&support::source(), &support::arrival("a"));
    last.expect("a delivery");
    close_keeping(&dir, spool);
    let laid = laid(&case);
    let line = format!(
        "1 deliveries of the spool are not acknowledged (acknowledged={BASE} last={}); start the service, stop \
         it once it has taken the spool in and tod status reads unread=0, and say the word again found=-",
        BASE + 1
    );
    laid.refuses_the_word("replace-spool", &line);
    laid.lay();
    let holder = attached(&case);
    let line = marked(&case, at);
    laid.refuses_the_word("replace-spool", &format!("the stores did not open: {line}"));
    assert_eq!(index_word(&case), 1, "behind the refusal");
    drop(holder);
    serves(&case, at, &["a"]);
    let ran = word("replace-spool", &data(&case));
    assert_eq!(ran.status.code(), Some(0), "{ran:?}");
    case.finish();
}
