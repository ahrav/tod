//! At first use, the index reports equal, nonzero copied and admitted frame counts. The cases reach that
//! state three ways and check each acknowledged rewrite after first use and again after recovery.

use std::fs::{self, DirBuilder, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::{DirBuilderExt, FileExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;

use rusqlite::Connection;
use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
use tod_core::records::{CompartmentId, ScopeId, Subject, SubjectId, SubjectKind, Timestamp};
use tod_store_sqlite::{OpenError, SqliteStore};

const AT: u64 = 1_700_000_000_000;
const EXE: &str = env!("CARGO_BIN_EXE_tod-syncfault");
const FILE: &str = "store.db";
/// Draws of the fill's lowest and highest subjects, on the table's first and last leaves.
const LOW: u128 = 10_000;
const HIGH: u128 = 10_599;
const NOOP: &str = "PRAGMA main.wal_checkpoint(NOOP)";
const FULL: &str = "PRAGMA main.wal_checkpoint(FULL)";

fn subject(draw: u128) -> Record {
    let at = Timestamp::from_millis(AT);
    let scope = ScopeId::mint(at, 1).expect("an id time inside the id range");
    let id = SubjectId::mint(at, draw).expect("an id time inside the id range");
    let kind = SubjectKind::new("finding").expect("a valid label");
    Record::Subject(Subject::new(id, kind, scope, CompartmentId::of(scope), at))
}

fn clock() -> tod_store_sqlite::HostClock {
    Arc::new(tod_store_sqlite::system_clock)
}

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("copied-count-{name}"));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("make the case's directory");
    dir
}

fn log_of(records: &Path) -> PathBuf {
    records.join(format!("{FILE}-wal"))
}

/// `copy` runs `cp` in a child process. Closing a descriptor of a store file in this process would release
/// the record locks its connections hold on that file.
fn copy(from: &Path, to: &Path) {
    let done = Command::new("cp")
        .arg("--preserve=mode")
        .arg(from)
        .arg(to)
        .status();
    assert!(done.is_ok_and(|status| status.success()), "copy {from:?}");
}

/// When `index` is false, the engine rebuilds the WAL index at the image's first open.
fn image(records: &Path, into: &Path, index: bool) -> PathBuf {
    let made = DirBuilder::new().mode(0o700).create(into);
    made.expect("make the image's directory");
    let names = [
        FILE.to_owned(),
        format!("{FILE}-wal"),
        format!("{FILE}-shm"),
    ];
    for name in &names[..if index { 3 } else { 2 }] {
        if records.join(name).exists() {
            copy(&records.join(name), &into.join(name));
        }
    }
    into.to_owned()
}

/// Version 0 denotes a missing subject.
fn version(store: &SqliteStore, draw: u128) -> Result<u64, String> {
    let found = store.get(&subject(draw).key());
    let found = found.map_err(|error| format!("{error:?}"))?;
    Ok(found.map_or(0, |held| held.version()))
}

fn rewrite(store: &SqliteStore, draws: &[u128]) {
    let mut transaction = Transaction::new();
    for &draw in draws {
        let held = version(store, draw).expect("read the subject to rewrite");
        transaction = transaction.put(subject(draw), Expect::Version(held));
    }
    store.commit(transaction).expect("commit the rewrite");
}

fn row(connection: &Connection, sql: &str) -> (i64, i64, i64) {
    let read = connection.query_row(sql, [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)));
    read.unwrap_or_else(|error| panic!("{sql}: {error}"))
}

fn engine(records: &Path) -> Connection {
    let connection = Connection::open(records.join(FILE)).expect("open the store's file");
    let set = connection.execute_batch("PRAGMA synchronous = FULL; PRAGMA wal_autocheckpoint = 0");
    set.expect("set the connection");
    let read = connection.query_row("SELECT count(*) FROM main.sqlite_schema", [], |_| Ok(()));
    read.expect("the connection's first read");
    connection
}

struct Base {
    dir: PathBuf,
    /// The WAL as the device holds it: the four rewrites, then frames of the ten earlier rewrites.
    device: Vec<u8>,
    /// The WAL with the last commit, as the page cache holds it.
    cached: Vec<u8>,
    /// The lowest subject's version after the four rewrites.
    acknowledged: u64,
}

impl Base {
    /// When `earlier` is true, ten rewrites and a FULL checkpoint precede the four, so `device` holds their
    /// frames beyond the fourth. When `earlier` is false, `device` ends at the fourth frame.
    fn make(name: &str, earlier: bool, last: &[u128]) -> Self {
        let dir = scratch(name);
        let made = dir.join("made");
        let store = SqliteStore::create(&made, clock()).expect("create the store");
        for group in 0..10 {
            let mut fill = Transaction::new();
            for at in 0..60 {
                fill = fill.put(subject(LOW + group * 60 + at), Expect::Absent);
            }
            store.commit(fill).expect("commit the fill");
        }
        drop(store);
        assert!(!log_of(&made).exists(), "the close removes the WAL");
        let store = SqliteStore::open(&made, clock()).expect("open the store");
        if earlier {
            for _ in 0..10 {
                rewrite(&store, &[LOW]);
            }
            let second = engine(&made);
            assert_eq!(
                row(&second, FULL),
                (0, 10, 10),
                "the checkpoint copies ten frames"
            );
        }
        for _ in 0..4 {
            rewrite(&store, &[LOW]);
        }
        let acknowledged = version(&store, LOW).expect("read the lowest subject");
        let device = fs::read(log_of(&made)).expect("read the WAL");
        rewrite(&store, last);
        let cached = fs::read(log_of(&made)).expect("read the WAL");
        image(&made, &dir.join("root"), false);
        drop(store);
        Self {
            dir,
            device,
            cached,
            acknowledged,
        }
    }

    fn root(&self) -> PathBuf {
        self.dir.join("root")
    }

    fn drop_pages(&self) {
        let log = OpenOptions::new().write(true).open(log_of(&self.root()));
        let log = log.expect("open the WAL");
        let mut bytes = self.device.clone();
        bytes.resize(self.cached.len(), 0);
        log.write_all_at(&bytes, 0)
            .expect("write the device's bytes");
    }

    /// Opening the copy rebuilds its WAL index before `recovered` reads the versions of `LOW` and `HIGH`.
    fn recovered(&self, records: &Path, name: &str) -> Result<[u64; 2], String> {
        let copy = image(records, &self.dir.join(name), false);
        let store = SqliteStore::open(&copy, clock()).map_err(|error| format!("{error:?}"))?;
        Ok([version(&store, LOW)?, version(&store, HIGH)?])
    }

    /// The versions read through an admitted handle, then the versions a later recovery reads. The handle
    /// closes after the copy, so recovery reads the pre-close snapshot.
    fn reads(&self, step: Result<SqliteStore, OpenError>) -> Vec<Result<[u64; 2], String>> {
        let through = step.as_ref().ok();
        let through = through.map(|store| Ok([version(store, LOW)?, version(store, HIGH)?]));
        let later = self.recovered(&self.root(), "later");
        through.into_iter().chain([later]).collect()
    }
}

/// The page number of each frame of a WAL, in frame order.
fn pages(log: &[u8]) -> Vec<u32> {
    let word = |at: usize| u32::from_be_bytes([log[at], log[at + 1], log[at + 2], log[at + 3]]);
    let frame = 24 + usize::try_from(word(8)).expect("a page size");
    (32..log.len()).step_by(frame).map(word).collect()
}

/// Byte offsets of the copied count and the attempted count in the index file, behind its two headers.
const COPIED: u64 = 96;
const ATTEMPTED: u64 = 128;

/// The index mapping sees `dd`'s write through the shared page cache.
fn plant(records: &Path, at: u64, count: u32) {
    let index = records.join(format!("{FILE}-shm"));
    let mut child = Command::new("dd")
        .arg(format!("of={}", index.display()))
        .arg(format!("seek={at}"))
        .args(["bs=1", "conv=notrunc", "status=none"])
        .stdin(Stdio::piped())
        .spawn()
        .expect("start dd");
    let mut input = child.stdin.take().expect("the child's input");
    input
        .write_all(&count.to_ne_bytes())
        .expect("write the count");
    drop(input);
    assert!(child.wait().is_ok_and(|status| status.success()), "dd");
}

fn opened(records: &Path) -> Result<SqliteStore, OpenError> {
    SqliteStore::open(records, clock())
}

/// The second connection copies every frame from the page cache before eviction.
fn copied_before_eviction(name: &str, last: &[u128]) -> (Base, Connection) {
    let base = Base::make(name, true, last);
    let second = engine(&base.root());
    let frames = 4 + i64::try_from(last.len()).expect("a count of frames");
    assert_eq!(row(&second, FULL), (0, frames, frames), "the copy");
    base.drop_pages();
    assert_eq!(
        row(&second, NOOP),
        (0, frames, frames),
        "the index keeps both counts"
    );
    (base, second)
}

/// The second connection recovers the index from the page cache before eviction and copies the device's
/// frames after it.
fn copied_after_eviction(name: &str, earlier: bool, last: &[u128]) -> (Base, Connection) {
    let base = Base::make(name, earlier, last);
    let second = engine(&base.root());
    let frames = 4 + i64::try_from(last.len()).expect("a count of frames");
    assert_eq!(
        row(&second, NOOP),
        (0, frames, 0),
        "the recovery admits the last commit"
    );
    base.drop_pages();
    assert_eq!(row(&second, FULL), (0, frames, frames), "the copy");
    (base, second)
}

fn admitted(step: &Result<SqliteStore, OpenError>) -> Result<bool, String> {
    let fault = step.as_ref().map(|store| store.fault().is_some());
    fault.map_err(|error| format!("{error:?}"))
}

fn kept(base: &Base, reads: &[Result<[u64; 2], String>]) -> bool {
    let whole = |read: &Result<[u64; 2], String>| matches!(read, Ok([low, high]) if *low >= base.acknowledged && *high >= 1);
    reads.iter().all(whole)
}

const COMPARED: &str =
    "Failed { step: \"compare the log with the engine's index\", class: Other, code: 0 }";

#[test]
fn first_use_refuses_a_store_that_a_copy_from_the_page_cache_left_whole_while_the_copier_lives() {
    let (base, second) = copied_before_eviction("cache", &[LOW, HIGH]);
    let step = opened(&base.root());
    assert_eq!(admitted(&step), Err(COMPARED.to_owned()));
    assert_eq!(
        row(&second, NOOP),
        (0, 6, 6),
        "the refused step leaves the WAL"
    );
    assert_eq!(base.reads(step), [Ok([base.acknowledged, 2])]);
}

#[test]
fn an_adopted_connection_that_copied_from_the_page_cache_is_refused() {
    let (base, second) = copied_before_eviction("cache-adopted", &[LOW, HIGH]);
    let step = SqliteStore::from_connection(second, clock());
    assert_eq!(admitted(&step), Err(COMPARED.to_owned()));
    assert_eq!(base.reads(step), [Ok([base.acknowledged, 2])]);
}

/// The device's WAL ends at the fourth rewrite. Recovery reads the lowest subject's page from that frame and
/// the highest subject's page from the store file, which holds the last commit.
#[test]
fn the_files_as_found_after_a_copy_from_the_page_cache_recover_half_of_the_last_commit() {
    let (base, _second) = copied_before_eviction("cache-found", &[LOW, HIGH]);
    let found = base.recovered(&base.root(), "found");
    assert_eq!(found, Ok([base.acknowledged, 2]));
}

/// Under each frame of the last commit, the device holds an earlier frame of the same page.
#[test]
fn first_use_keeps_each_acknowledged_rewrite_after_a_copy_of_the_devices_frames() {
    let (base, _second) = copied_after_eviction("device", true, &[LOW]);
    assert_eq!(pages(&base.device)[4], pages(&base.cached)[4]);
    let found = base.recovered(&base.root(), "found");
    assert_eq!(found, Ok([base.acknowledged, 1]), "the files as found");
    let step = opened(&base.root());
    let answer = admitted(&step);
    let reads = base.reads(step);
    assert_eq!(answer, Err(COMPARED.to_owned()), "the first use's answer");
    assert!(
        kept(&base, &reads),
        "first use answered {answer:?}; reads {reads:?}"
    );
}

#[test]
#[ignore = "fails on main at e50ddda5: a second connection copies the device's frames into the store file ahead of first use; first use answers the comparison's refusal and truncates nothing, and the read behind it answers the engine's code 11"]
fn first_use_keeps_each_subject_after_a_copy_of_the_devices_frames_of_another_page() {
    let (base, _second) = copied_after_eviction("device-two", true, &[LOW, HIGH]);
    assert_ne!(pages(&base.device)[5], pages(&base.cached)[5]);
    let step = opened(&base.root());
    let answer = admitted(&step);
    let reads = base.reads(step);
    assert!(
        kept(&base, &reads),
        "first use answered {answer:?}; reads {reads:?}"
    );
}

#[test]
fn first_use_keeps_each_acknowledged_rewrite_after_a_copy_of_a_frame_the_device_lacks() {
    let (base, _second) = copied_after_eviction("device-short", false, &[LOW]);
    assert_eq!(pages(&base.device).len(), 4);
    let step = opened(&base.root());
    let answer = admitted(&step);
    let reads = base.reads(step);
    assert_eq!(answer, Err(COMPARED.to_owned()), "the first use's answer");
    assert!(
        kept(&base, &reads),
        "first use answered {answer:?}; reads {reads:?}"
    );
}

#[test]
fn an_adopted_connection_that_copied_the_devices_frames_keeps_each_acknowledged_rewrite() {
    let (base, second) = copied_after_eviction("device-adopted", true, &[LOW]);
    let step = SqliteStore::from_connection(second, clock());
    let answer = admitted(&step);
    let reads = base.reads(step);
    assert_eq!(answer, Err(COMPARED.to_owned()), "the first use's answer");
    assert!(
        kept(&base, &reads),
        "first use answered {answer:?}; reads {reads:?}"
    );
}

/// The handle's first rewrite restarts the WAL after the second connection's FULL checkpoint.
fn restarted(name: &str) -> (PathBuf, SqliteStore, Connection) {
    let dir = scratch(name);
    let records = dir.join("root");
    let holder = SqliteStore::create(&records, clock()).expect("create the store");
    let mut fill = Transaction::new();
    for at in 0..60 {
        fill = fill.put(subject(LOW + at), Expect::Absent);
    }
    holder.commit(fill).expect("commit the fill");
    let second = engine(&records);
    let (busy, frames, copied) = row(&second, FULL);
    assert!(
        busy == 0 && frames > 0 && frames == copied,
        "{frames} frames, {copied} copied"
    );
    for _ in 0..4 {
        rewrite(&holder, &[LOW]);
    }
    assert_eq!(
        row(&second, NOOP),
        (0, 4, 0),
        "the restarted WAL holds four frames"
    );
    (dir, holder, second)
}

fn stale(records: &Path, count: u32) {
    plant(records, COPIED, count);
    plant(records, ATTEMPTED, count);
}

fn rewrites(dir: &Path, step: Result<SqliteStore, OpenError>) -> Vec<Result<u64, String>> {
    let through = step.as_ref().ok().map(|store| version(store, LOW));
    let later = opened(&image(&dir.join("root"), &dir.join("later"), false));
    let later = later.map_err(|error| format!("{error:?}"));
    let later = later.and_then(|store| version(&store, LOW));
    through.into_iter().chain([later]).collect()
}

#[test]
fn first_use_copies_the_rewrites_of_a_restarted_wal_whose_copied_count_is_0() {
    let (dir, _holder, second) = restarted("count-0");
    let step = opened(&dir.join("root"));
    assert_eq!(admitted(&step), Ok(false));
    assert_eq!(row(&second, NOOP), (0, 0, 0), "first use truncated the WAL");
    assert_eq!(rewrites(&dir, step), [Ok(5), Ok(5)]);
}

#[test]
#[ignore = "finding 115: first use truncates a WAL whose stale copied count covers uncopied frames"]
fn first_use_keeps_the_rewrites_of_a_wal_whose_stale_copied_count_equals_its_admitted_count() {
    let (dir, _holder, second) = restarted("count-equal");
    stale(&dir.join("root"), 4);
    assert_eq!(row(&second, NOOP), (0, 4, 4));
    let step = opened(&dir.join("root"));
    let answer = admitted(&step);
    let reads = rewrites(&dir, step);
    let whole = reads.iter().all(|read| *read == Ok(5));
    assert!(whole, "first use answered {answer:?}; reads {reads:?}");
}

#[test]
fn first_use_keeps_the_rewrites_of_a_wal_whose_stale_copied_count_exceeds_its_admitted_count() {
    let (dir, _holder, second) = restarted("count-above");
    stale(&dir.join("root"), 10);
    assert_eq!(row(&second, NOOP), (0, 4, 10));
    let step = opened(&dir.join("root"));
    let answer = admitted(&step);
    let reads = rewrites(&dir, step);
    assert_eq!(answer, Err(COMPARED.to_owned()), "the first use's answer");
    let whole = reads.iter().all(|read| *read == Ok(5));
    assert!(whole, "first use answered {answer:?}; reads {reads:?}");
}

/// The copy includes the stale index. When the engine opens the copy alone, it rebuilds the index from the
/// WAL.
#[test]
fn a_process_that_opens_a_stale_index_alone_recovers_a_copied_count_of_0_and_each_rewrite() {
    let (dir, _holder, second) = restarted("count-alone");
    stale(&dir.join("root"), 4);
    assert_eq!(row(&second, NOOP), (0, 4, 4));
    let alone = engine(&image(&dir.join("root"), &dir.join("found"), true));
    assert_eq!(row(&alone, NOOP), (0, 4, 0), "the engine rebuilt the index");
    let found = opened(&image(&dir.join("root"), &dir.join("found-opened"), true));
    let found = found.expect("open the copy");
    assert_eq!(version(&found, LOW), Ok(5));
}

#[test]
fn a_process_that_opens_alone_after_a_copy_from_the_page_cache_recovers_a_copied_count_of_0() {
    let (base, _second) = copied_before_eviction("cache-alone", &[LOW]);
    let alone = engine(&image(&base.root(), &base.dir.join("found"), true));
    assert_eq!(
        row(&alone, NOOP),
        (0, 4, 0),
        "the engine rebuilt the index from the device's WAL"
    );
}

/// The harness's `frames` verb compares the WAL with the index header: the admitted count's checksum chain,
/// the last admitted frame's checksum and the salts.
fn judged(records: &Path) -> String {
    let index = records.join(format!("{FILE}-shm"));
    let output = Command::new(EXE)
        .arg("frames")
        .arg(log_of(records))
        .arg(index)
        .output();
    let output = output.expect("start the harness");
    let printed = String::from_utf8_lossy(&output.stdout).into_owned();
    let judge = printed.lines().find(|line| line.starts_with("JUDGE"));
    judge
        .unwrap_or_else(|| panic!("a JUDGE line: {printed}"))
        .to_owned()
}

fn bytes(path: &Path) -> Vec<u8> {
    let output = Command::new("cat").arg(path).output().expect("start cat");
    assert!(output.status.success(), "read {path:?}");
    output.stdout
}

/// For each page among the first `admitted` frames, the store file's page equals the page's last such frame.
fn file_holds_frames(records: &Path, admitted: i64) -> bool {
    let (log, file) = (bytes(&log_of(records)), bytes(&records.join(FILE)));
    let numbers = pages(&log);
    let size = (log.len() - 32) / numbers.len() - 24;
    let admitted = usize::try_from(admitted).expect("a count of frames");
    let last = |frame: usize| !numbers[frame + 1..admitted].contains(&numbers[frame]);
    (0..admitted).filter(|&frame| last(frame)).all(|frame| {
        let from = 32 + frame * (24 + size) + 24;
        let at = (usize::try_from(numbers[frame]).expect("a page number") - 1) * size;
        file.get(at..at + size) == Some(&log[from..from + size])
    })
}

const SAME: &str = "JUDGE\tchain=holds\tsum=same\tsalts=same";
const DIFFERS: &str = "JUDGE\tchain=breaks\tsum=differs\tsalts=same";

#[test]
fn the_index_header_and_the_store_file_each_compared_with_the_wal_tell_four_states_apart() {
    let (dir, _holder, checkpointed) = restarted("told-whole");
    assert_eq!(row(&checkpointed, FULL), (0, 4, 4));
    let whole = dir.join("root");
    assert_eq!(
        (judged(&whole).as_str(), file_holds_frames(&whole, 4)),
        (SAME, true)
    );

    let (before, _first) = copied_before_eviction("told-cache", &[LOW]);
    let cache = (judged(&before.root()), file_holds_frames(&before.root(), 5));
    assert_eq!((cache.0.as_str(), cache.1), (DIFFERS, false));

    let (after, _second) = copied_after_eviction("told-device", true, &[LOW]);
    let device = (judged(&after.root()), file_holds_frames(&after.root(), 5));
    assert_eq!((device.0.as_str(), device.1), (DIFFERS, true));

    let (dir, _holder, third) = restarted("told-count");
    stale(&dir.join("root"), 4);
    assert_eq!(row(&third, NOOP), (0, 4, 4));
    let count = dir.join("root");
    assert_eq!(
        (judged(&count).as_str(), file_holds_frames(&count, 4)),
        (SAME, false)
    );
}

#[test]
fn first_use_admits_a_whole_store_beside_a_holder_whose_checkpoint_copied_each_frame() {
    let (dir, _holder, second) = restarted("count-whole");
    assert_eq!(row(&second, FULL), (0, 4, 4));
    let step = opened(&dir.join("root"));
    assert_eq!(admitted(&step), Ok(false));
    assert_eq!(row(&second, NOOP), (0, 0, 0), "first use truncated the WAL");
    assert_eq!(rewrites(&dir, step), [Ok(5), Ok(5)]);
}

const ROOT: &str = "COPIED_COUNT_ROOT";
const ORDER: &str = "COPIED_COUNT_ORDER";

fn await_file(path: &Path) -> String {
    for _ in 0..6_000 {
        if let Ok(text) = fs::read_to_string(path) {
            return text;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("no file {path:?} within 30 s");
}

/// `ROOT` distinguishes a child launched by `beside_a_process` from an ordinary test run.
#[test]
fn second_process() {
    let Ok(root) = std::env::var(ROOT) else {
        return;
    };
    let records = PathBuf::from(root);
    let signals = records.parent().expect("the case's directory");
    let second = engine(&records);
    let before = std::env::var(ORDER).is_ok_and(|order| order == "before");
    if before {
        row(&second, FULL);
    }
    fs::write(signals.join("recovered"), "").expect("signal the recovery");
    await_file(&signals.join("evicted"));
    if !before {
        row(&second, FULL);
    }
    let copied = format!("{:?}", row(&second, NOOP));
    fs::write(signals.join("copied"), copied).expect("signal the copy");
    await_file(&signals.join("done"));
}

/// The child recovers the index from the page cache. With `order` "before" it copies every frame before the
/// eviction, and with "after" it copies them after it.
fn beside_a_process(name: &str, order: &str) -> (Base, std::process::Child) {
    let base = Base::make(name, true, &[LOW]);
    let child = Command::new(std::env::current_exe().expect("this binary"))
        .args(["--exact", "second_process"])
        .env(ROOT, base.root())
        .env(ORDER, order)
        .stdout(Stdio::null())
        .spawn()
        .expect("start the second process");
    await_file(&base.dir.join("recovered"));
    base.drop_pages();
    fs::write(base.dir.join("evicted"), "").expect("signal the eviction");
    assert_eq!(await_file(&base.dir.join("copied")), "(0, 5, 5)");
    (base, child)
}

fn ended(base: &Base, mut child: std::process::Child) {
    fs::write(base.dir.join("done"), "").expect("signal the end");
    assert!(child.wait().is_ok_and(|status| status.success()));
}

#[test]
fn first_use_refuses_a_whole_store_beside_a_process_that_copied_from_the_page_cache() {
    let (base, child) = beside_a_process("process-cache", "before");
    let step = opened(&base.root());
    assert_eq!(admitted(&step), Err(COMPARED.to_owned()));
    assert_eq!(base.reads(step), [Ok([base.acknowledged, 1])]);
    ended(&base, child);
}

#[test]
fn first_use_keeps_each_acknowledged_rewrite_beside_a_process_that_copied_the_devices_frames() {
    let (base, child) = beside_a_process("process-device", "after");
    let step = opened(&base.root());
    let answer = admitted(&step);
    let reads = base.reads(step);
    ended(&base, child);
    assert_eq!(answer, Err(COMPARED.to_owned()), "the first use's answer");
    assert!(
        kept(&base, &reads),
        "first use answered {answer:?}; reads {reads:?}"
    );
}

#[test]
fn first_use_admits_a_whole_store_after_a_recovery_and_a_copy_that_both_follow_the_eviction() {
    let base = Base::make("device-recovered", true, &[LOW]);
    base.drop_pages();
    let second = engine(&base.root());
    assert_eq!(row(&second, FULL), (0, 4, 4));
    let step = opened(&base.root());
    assert_eq!(admitted(&step), Ok(false));
    let whole = Ok([base.acknowledged, 1]);
    assert_eq!(base.reads(step), [whole.clone(), whole]);
}

/// The copy models recovery after power loss with the root's store file and `log` as the WAL bytes on the
/// device.
fn recovered_from(base: &Base, name: &str, log: &[u8]) -> Result<[u64; 2], String> {
    let copy = image(&base.root(), &base.dir.join(name), false);
    fs::write(log_of(&copy), log).expect("write the image's WAL");
    let store = opened(&copy).map_err(|error| format!("{error:?}"))?;
    Ok([version(&store, LOW)?, version(&store, HIGH)?])
}

/// The page cache still holds the last commit when first use runs. First use writes the cached WAL back and
/// syncs it before it truncates the WAL.
#[test]
fn a_power_loss_behind_the_second_write_recovers_the_last_commit_whole_while_the_page_cache_holds_it()
 {
    let base = Base::make("second-write", true, &[LOW, HIGH]);
    let second = engine(&base.root());
    assert_eq!(row(&second, FULL), (0, 6, 6));
    let whole = Ok([base.acknowledged + 1, 2]);
    let ahead = recovered_from(&base, "ahead", &base.device);
    assert_eq!(ahead, Ok([base.acknowledged, 2]), "the device's WAL");
    let behind = recovered_from(&base, "behind", &base.cached);
    assert_eq!(behind, whole, "the WAL that the second write syncs");
    let step = opened(&base.root());
    assert_eq!(admitted(&step), Ok(false));
    assert_eq!(base.reads(step), [whole.clone(), whole]);
}
