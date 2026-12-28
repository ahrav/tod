use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use tod::serve::layout::{SINK, SPOOL};
use tod::serve::stop::Stop;
use tod::stores::{BLOBS, RECORDS};
use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
use tod_core::records::{CompartmentId, Key, Position, ScopeId, SourceCursor, SourceId, Timestamp};
use tod_intake_spool::{IntakeSpool, LOCK_FILE};
use tod_store_sqlite::SqliteStore;

use super::kept_files::{
    Laid, close_keeping, files, killed_at_its_first_wait, lay, run_keeping, word,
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
    laid.refuses_in_process(case, line, || crate::start(case) == 0);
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

fn records(case: &Case) -> SqliteStore {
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
    let status = laid.around("a start that meets a second name", || {
        let mut host = support::host(&clock, support::done_at_first_wait(), support::no_stops());
        host.fns = hooked();
        let status = support::entry(support::line(), case.root(), host);
        fs::remove_file(second_name(&sink)).expect("the second name goes");
        status
    });
    assert_eq!(status, 1);
    assert_eq!(support::status(&layout), support::unhealthy("sink"));
    let judged = laid.around("a judgment that meets a second name", || {
        let lease = tod::stores::lock(layout.data()).expect("the root's lease");
        let user = crate::user(&case);
        let judged = tod::serve::setup::judge(layout.data(), user, &clock.host(), lease, hooked());
        fs::remove_file(second_name(&sink)).expect("the second name goes");
        judged.map(drop)
    });
    let user = crate::user(&case);
    let found = format!("a file, mode 0600, user {user}, 2 names");
    let refusal = judged.expect_err("a refusal").to_string();
    assert_eq!(refusal, at(&case, "sink", SINK, &found));
    case.finish();

    let case = two_lives("refused-part-line", RECORDS);
    let part = br#"{"key":"torn"#;
    assert_eq!(part.len(), 12);
    fs::write(data(&case).join(SINK), part).expect("a part line");
    refused(&case, &self::laid(&case), &above(&case));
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

#[test]
fn a_start_runs_a_pending_layout_step_ahead_of_its_refusal() {
    let case = two_lives("refused-layout", RECORDS);
    let main = data(&case).join(RECORDS).join(tod_store_sqlite::FILE_NAME);
    for sql in [
        "DROP INDEX record_at_restart_bound",
        "ALTER TABLE record DROP COLUMN at_restart_bound",
        "PRAGMA user_version = 3",
        "UPDATE meta SET layout = 3",
    ] {
        run_keeping(&main, sql);
    }
    let ran = support::spawn("child", crate::CHILD, case.root(), &LINE);
    let line = format!("tod serve: {}\n", above(&case));
    assert_eq!((ran.status.code(), crate::stderr(&ran)), (Some(1), line));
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
    let found = "hold the live spool failed with code 0";
    let line = format!("tod serve: {}\n", at(&case, "spool", SPOOL, found));
    assert_eq!(crate::stderr(&ran), line);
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

#[test]
fn a_failed_second_step_is_refused_and_leaves_the_logs_behind_it() {
    let parts = [(RECORDS, "stores"), (BLOBS, "stores"), (SPOOL, "spool")];
    for (failing, (part, reason)) in parts.into_iter().enumerate() {
        let case = Case::new("refused-second-step");
        assert_eq!(crate::start(&case), 0);
        let dir = data(&case).join(SPOOL);
        let spool = IntakeSpool::open(&dir).expect("the case's handle");
        spool
            .append(&support::source(), &support::arrival("a"))
            .expect("a delivery");
        close_keeping(&dir, spool);
        let unacknowledged = files(&dir);
        killed_at_its_first_wait("child", &case);
        lay(&unacknowledged);
        laid(&case);
        let compartment = compartment(&case);
        let name = compartment.to_str().expect("a UTF-8 name");
        let logs = [
            data(&case).join(RECORDS).join("store.db-wal"),
            PathBuf::from(format!("{name}-wal")),
            dir.join("spool.db-wal"),
        ];
        let (changed, clears) = (logs[failing].clone(), AtomicUsize::new(0));
        let stops = support::stops(move |stop| {
            if let Stop::Cleared = stop
                && clears.fetch_add(1, Ordering::SeqCst) == 1
            {
                change_the_header(&changed);
            }
        });
        let clock = StoreClock::at(START);
        let host = support::host(&clock, support::done_at_first_wait(), stops);
        let status = support::entry(support::line(), case.root(), host);
        let health = support::status(&case.layout());
        assert_eq!((status, health), (1, support::unhealthy(reason)), "{part}");
        let emptied = logs.map(|log| fs::metadata(log).map_or(0, |log| log.len()) == 0);
        assert_eq!(emptied, [failing > 0, failing > 1, false], "{part}");
        case.finish();
    }
}
