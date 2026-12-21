use std::fs;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const EXE: &str = env!("CARGO_BIN_EXE_tod-syncfault");
const HOLD: &str = env!("CARGO_BIN_EXE_tod-solehold");

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Case {
    dir: PathBuf,
}

fn library() -> PathBuf {
    let profile = Path::new(EXE).parent().expect("the binary's directory");
    let name = "libtod_syncfault.so";
    let mut found = vec![profile.join(name), profile.join("deps").join(name)];
    let units = fs::read_dir(profile.join("build/tod-syncfault"));
    let units = units.into_iter().flatten().flatten();
    found.extend(units.map(|unit| unit.path().join("out").join(name)));
    let modified = |path: &PathBuf| fs::metadata(path).and_then(|data| data.modified()).ok();
    let dated = found
        .into_iter()
        .filter_map(|path| Some((modified(&path)?, path)));
    let (_, newest) = dated
        .max()
        .expect("the harness's library in the target directory");
    newest
}

fn said(command: &mut Command) -> String {
    let output = command.output().expect("start the harness");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn wait_for(path: &Path, what: &str) {
    let began = Instant::now();
    while !path.exists() {
        assert!(began.elapsed() < Duration::from_secs(60), "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn log_under(root: &Path) -> Option<PathBuf> {
    for entry in fs::read_dir(root).into_iter().flatten().flatten() {
        let path = entry.path();
        let found = if path.is_dir() {
            log_under(&path)
        } else {
            Some(path).filter(|path| path.to_string_lossy().ends_with("-wal"))
        };
        if found.is_some() {
            return found;
        }
    }
    None
}

impl Case {
    fn new() -> Self {
        let number = NEXT.fetch_add(1, Ordering::SeqCst);
        let name = format!("tod-header-sum-{}-{number}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        let made = Command::new(EXE).arg("scratch").arg(&dir).status();
        assert!(made.is_ok_and(|status| status.success()), "make the case");
        Self { dir }
    }

    fn under_the_library(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        for (name, _) in std::env::vars_os() {
            let name = name.to_string_lossy().into_owned();
            if name.starts_with("SYNCFAULT_") || name.starts_with("PASS_") {
                command.env_remove(name);
            }
        }
        command
            .env("LD_PRELOAD", library())
            .env("SYNCFAULT_SHADOW", self.dir.join("shadow"))
            .env("SYNCFAULT_STEP", self.dir.join("step"))
            .env("SYNCFAULT_KERNEL", "skip")
            .env("SYNCFAULT_NAMES", "journal")
            .env("SYNCFAULT_DATA", "drop")
            .env("SYNCFAULT_FAIL", "0");
        command
    }

    fn puts(&self, store: &str, count: &str) -> Command {
        let mut command = self.under_the_library(EXE);
        command
            .args(["pass", "puts", store])
            .arg(self.dir.join("world"))
            .arg(self.dir.join("log"))
            .arg(count);
        command
    }

    fn check_live(&self, store: &str) -> String {
        let world = self.dir.join("world");
        if std::env::var_os("HEADER_SUM_DROP").is_none() {
            return self.check(store, &world);
        }
        if let Some(log) = log_under(&world) {
            let mut advise = self.under_the_library(HOLD);
            advise.arg("advise").arg(log).args(["1", "clean"]);
            said(&mut advise);
        }
        let mut command = self.under_the_library(EXE);
        command
            .args(["pass", "check", store])
            .arg(&world)
            .arg(self.dir.join("log"));
        let text = said(&mut command);
        let line = text.lines().next().unwrap_or_default();
        line.replace('\t', " ").chars().take(160).collect()
    }

    fn filled(store: &str) -> Self {
        let case = Self::new();
        let started = case.puts(store, "30").status().expect("start the set-up");
        assert!(started.success(), "the set-up start puts 30 times");
        let gate = case.dir.join("linger");
        let mut writer = case.puts(store, "40");
        let mut writer = writer
            .env("PASS_LINGER", &gate)
            .spawn()
            .expect("start the writer");
        wait_for(&case.dir.join("linger.reached"), "the writer puts 40 times");
        writer.kill().expect("end the writer");
        writer.wait().expect("wait for the writer");
        case
    }

    fn later(&self, store: &str, fault: Fault, cut: Option<u64>) -> (Vec<String>, bool) {
        let reads = self.dir.join("reads");
        let shadow = self.dir.join("shadow");
        fs::create_dir_all(&reads).expect("make the read fault's directory");
        if let Fault::Once(arm) = fault {
            fs::write(reads.join("arm"), format!("{arm}\n")).expect("arm the read fault");
        }
        if let Fault::Stays(..) = fault {
            fs::write(shadow.join("hold.arm"), "any byte").expect("arm the gate");
        }
        let mut later = self.puts(store, "5");
        later
            .env("SYNCFAULT_READS", &reads)
            .env("SYNCFAULT_EVENTS", "1");
        if let Some(cut) = cut {
            later.env("SYNCFAULT_CUT_EVENT", cut.to_string());
        }
        let mut later = later.spawn().expect("start the later process");
        let mut changed = false;
        if let Fault::Stays(log, nth) = fault {
            changed = stand_ahead_of_a_one_byte_read(&shadow, log, nth, &mut later);
            if changed {
                self.change_the_live_header();
                fs::write(shadow.join("hold.release"), "").expect("release the later start");
            }
        }
        later.wait().expect("wait for the later process");
        for mark in ["hold.arm", "hold.reached", "hold.release"] {
            let _ = fs::remove_file(shadow.join(mark));
        }
        let events = fs::read_to_string(shadow.join("events.log")).unwrap_or_default();
        let fields = |line: &str| {
            let fields: Vec<&str> = line.split('\t').collect();
            let name = Path::new(fields[3]).extension().unwrap_or_default();
            let name = name.to_string_lossy();
            format!("{} {} {} {}", fields[2], name, fields[4], fields[5])
        };
        (
            events.lines().map(fields).collect(),
            changed || self.flipped(),
        )
    }

    fn change_the_live_header(&self) {
        let log = log_under(&self.dir.join("world")).expect("the world's log");
        let file = fs::OpenOptions::new().read(true).write(true).open(log);
        let file = file.expect("open the live log");
        let mut byte = [0];
        let at = changed_byte();
        file.read_exact_at(&mut byte, at)
            .expect("read the header byte");
        file.write_all_at(&[byte[0] ^ 2], at)
            .expect("write the header byte");
    }

    fn refusal(&self) -> String {
        let said = fs::read_to_string(self.dir.join("log")).unwrap_or_default();
        let refused = said.lines().find(|line| line.contains("\tERR"));
        let refused = refused.unwrap_or("-").replace('\t', " ");
        refused.chars().take(110).collect()
    }

    fn flipped(&self) -> bool {
        let log = fs::read_to_string(self.dir.join("reads/log")).unwrap_or_default();
        let header = |line: &str| line.contains("\t0\t32\t") && line.ends_with("flip 32");
        log.lines().any(header)
    }

    fn admitted(&self, root: &Path) -> String {
        let Some(log) = log_under(root) else {
            return "no log".to_owned();
        };
        let text = said(Command::new(EXE).arg("frames").arg(log));
        let field = |head: &str, name: &str| {
            let line = text.lines().find(|line| line.starts_with(head));
            let found = line.and_then(|line| line.split('\t').find(|part| part.starts_with(name)));
            found.unwrap_or("-").to_owned()
        };
        if text.starts_with("LOG\tbytes=0\t") || field("LOG", "header=") == "-" {
            return "empty".to_owned();
        }
        format!(
            "{} {} {}",
            field("LOG", "header="),
            field("END", "frames="),
            field("END", "commit=")
        )
    }

    fn check(&self, store: &str, root: &Path) -> String {
        let mut command = Command::new(EXE);
        command
            .args(["pass", "check", store])
            .arg(root)
            .arg(self.dir.join("log"));
        let text = said(&mut command);
        let line = text.lines().next().unwrap_or_default();
        line.replace('\t', " ").chars().take(160).collect()
    }

    fn image(&self) -> PathBuf {
        let image = self.dir.join("image");
        let mut command = Command::new(EXE);
        let made = command.args(["image", "synced"]).arg(&self.dir).arg(&image);
        assert!(made.status().is_ok_and(|status| status.success()), "image");
        image
    }
}

impl Drop for Case {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }
}

struct Row {
    event: String,
    whole: bool,
    flipped: bool,
    durable: bool,
}

#[derive(Clone, Copy)]
enum Fault<'a> {
    AsWritten,
    Once(&'a str),
    Stays(&'a str, usize),
}

fn stand_ahead_of_a_one_byte_read(shadow: &Path, log: &str, nth: usize, child: &mut Child) -> bool {
    let (arm, reached) = (shadow.join("hold.arm"), shadow.join("hold.reached"));
    let began = Instant::now();
    let mut seen = 0;
    loop {
        let name = fs::read_to_string(&reached).unwrap_or_default();
        if name.is_empty() {
            if child.try_wait().expect("the process's state").is_some() {
                return false;
            }
            assert!(began.elapsed() < Duration::from_secs(120), "the gate");
            std::thread::sleep(Duration::from_millis(2));
            continue;
        }
        seen += usize::from(name.ends_with(log));
        if seen == nth {
            return true;
        }
        fs::remove_file(&reached).expect("clear the gate's mark");
        fs::write(&arm, "any byte").expect("arm the gate");
        fs::write(shadow.join("hold.release"), "").expect("release the process");
    }
}

fn rows(store: &str, fault: Fault) -> Vec<Row> {
    let label = match fault {
        Fault::AsWritten => "as-written",
        Fault::Once(_) => "once",
        Fault::Stays(..) => "stays",
    };
    let probe = Case::filled(store);
    let (events, _) = probe.later(store, fault, None);
    let emptied = events
        .iter()
        .position(|event| event == "ftruncate db-wal 0 0");
    let last = emptied.map_or(events.len(), |at| (at + 3).min(events.len()));
    drop(probe);
    let mut found = Vec::new();
    for cut in (1..=last).map(Some).chain([None]) {
        let case = Case::filled(store);
        let number = cut.map(|cut| u64::try_from(cut).expect("a cut's number"));
        let (seen, flipped) = case.later(store, fault, number);
        let (at, event) = match cut {
            Some(cut) => {
                assert_eq!(seen.len(), cut, "the later start ends ahead of event {cut}");
                assert_eq!(seen[cut - 1], events[cut - 1], "event {cut} of the cut run");
                (cut.to_string(), seen[cut - 1].clone())
            }
            None => ("none".to_owned(), format!("{} events", seen.len())),
        };
        let said = case.refusal();
        let image = case.image();
        let (device, cached) = (
            case.admitted(&image),
            case.admitted(&case.dir.join("world")),
        );
        let durable = case.check(store, &image);
        let live = case.check_live(store);
        let again = case.check_live(store);
        let third = case.check_live(store);
        println!(
            "ROW|{store}|{label}|{at}|{event}|flipped={flipped}|said={said}|live={live}|image={durable}|live-log={cached}|image-log={device}|again={again}|third={third}"
        );
        let whole = [&live, &durable]
            .iter()
            .all(|sum| sum.ends_with(" absent=0"));
        let durable = durable.ends_with(" absent=0");
        found.push(Row {
            event,
            whole,
            flipped,
            durable,
        });
    }
    found
}

fn lost(rows: &[Row]) -> Vec<usize> {
    let cuts = rows.iter().enumerate().filter(|(_, row)| !row.whole);
    cuts.map(|(at, _)| at + 1).collect()
}

const RECORDS: &str = "store.db-wal@0 flip:24 4 once";
const SPOOL: &str = "spool.db-wal@0 flip:24 4 once";
const BLOBS: &str = ".db-wal@0 flip:24 3 once";

fn changed_byte() -> u64 {
    let given = std::env::var("HEADER_SUM_BYTE").ok();
    given.and_then(|text| text.parse().ok()).unwrap_or(24)
}

fn arm(read: &str) -> String {
    read.replace("flip:24", &format!("flip:{}", changed_byte()))
}

#[test]
fn record_store_reads_every_commit_behind_a_stop_inside_its_first_use_pass_over_a_header_read_as_written()
 {
    assert_eq!(lost(&rows("records", Fault::AsWritten)), [0_usize; 0]);
}

#[test]
fn spool_reads_every_delivery_behind_a_stop_inside_its_first_use_pass_over_a_header_read_as_written()
 {
    assert_eq!(lost(&rows("spool", Fault::AsWritten)), [0_usize; 0]);
}

#[test]
fn blob_store_reads_every_payload_behind_a_stop_inside_its_first_use_pass_over_a_header_read_as_written()
 {
    assert_eq!(lost(&rows("blobs", Fault::AsWritten)), [0_usize; 0]);
}

fn changed(store: &str, arm: &str) -> Vec<usize> {
    let rows = rows(store, Fault::Once(arm));
    assert!(
        rows.iter().any(|row| row.flipped),
        "a 32-byte read at the log's start takes the changed byte"
    );
    assert!(
        rows.iter().any(|row| row.event == "pwrite db-wal 0 32"),
        "the pass writes the log's header"
    );
    lost(&rows)
}

const RECORDS_STAY: Fault = Fault::Stays("store.db-wal", 2);
const SPOOL_STAY: Fault = Fault::Stays("spool.db-wal", 1);
const BLOBS_STAY: Fault = Fault::Stays(".db-wal", 1);

#[test]
#[ignore = "prints the rows of the record store where one read of the header answers one byte changed, byte 24 or the byte HEADER_SUM_BYTE names, and asserts no outcome"]
fn rows_of_the_record_store_under_a_header_read_changed_once() {
    rows("records", Fault::Once(&arm(RECORDS)));
}

#[test]
#[ignore = "prints the rows of the spool where one read of the header answers one byte changed, byte 24 or the byte HEADER_SUM_BYTE names, and asserts no outcome"]
fn rows_of_the_spool_under_a_header_read_changed_once() {
    rows("spool", Fault::Once(&arm(SPOOL)));
}

#[test]
#[ignore = "prints the rows of the blob store where one read of the header answers one byte changed, byte 24 or the byte HEADER_SUM_BYTE names, and asserts no outcome"]
fn rows_of_the_blob_store_under_a_header_read_changed_once() {
    rows("blobs", Fault::Once(&arm(BLOBS)));
}

#[test]
#[ignore = "prints the rows of the record store where one byte of the live header stays changed, byte 24 or the byte HEADER_SUM_BYTE names, and asserts no outcome"]
fn rows_of_the_record_store_under_a_live_header_that_stays_changed() {
    rows("records", RECORDS_STAY);
}

#[test]
#[ignore = "prints the rows of the spool where one byte of the live header stays changed, byte 24 or the byte HEADER_SUM_BYTE names, and asserts no outcome"]
fn rows_of_the_spool_under_a_live_header_that_stays_changed() {
    rows("spool", SPOOL_STAY);
}

#[test]
#[ignore = "prints the rows of the blob store where one byte of the live header stays changed, byte 24 or the byte HEADER_SUM_BYTE names, and asserts no outcome"]
fn rows_of_the_blob_store_under_a_live_header_that_stays_changed() {
    rows("blobs", BLOBS_STAY);
}

#[test]
#[ignore = "fails on main at 99558568: the first-use step writes the log's header back as read and syncs it, the next recovery admits no frame, and a stop ahead of the store file's sync leaves 40 of 70 acknowledged commits absent or a store file that no open admits"]
fn record_store_reads_every_commit_behind_a_stop_inside_its_first_use_pass_over_a_header_read_with_its_sum_changed()
 {
    assert_eq!(changed("records", RECORDS), [0_usize; 0]);
}

#[test]
#[ignore = "fails on main at 99558568: the first-use step writes the log's header back as read and syncs it, the next recovery admits no frame, and a stop ahead of the spool file's sync leaves 40 of 70 acknowledged deliveries absent or a spool file that no open admits"]
fn spool_reads_every_delivery_behind_a_stop_inside_its_first_use_pass_over_a_header_read_with_its_sum_changed()
 {
    assert_eq!(changed("spool", SPOOL), [0_usize; 0]);
}

#[test]
#[ignore = "fails on main at 99558568: the first-use step writes the log's header back as read ahead of the frames and writes its sum anew behind them, and a kill between the two writes leaves 40 of 70 acknowledged payloads absent in the live files"]
fn blob_store_reads_every_payload_behind_a_stop_inside_its_first_use_pass_over_a_header_read_with_its_sum_changed()
 {
    assert_eq!(changed("blobs", BLOBS), [0_usize; 0]);
}

#[test]
fn blob_store_reads_every_payload_in_the_synced_image_behind_a_stop_inside_its_first_use_pass_over_a_header_read_with_its_sum_changed()
 {
    let rows = rows("blobs", Fault::Once(BLOBS));
    assert!(rows.iter().any(|row| row.flipped), "the read fault fires");
    let lost = rows.iter().filter(|row| !row.durable).count();
    assert_eq!(
        lost, 0,
        "cuts whose synced image lacks an acknowledged payload"
    );
}

fn at_every_read(store: &str, log: &str) -> bool {
    let case = Case::filled(store);
    let arm = format!("{log}@0 flip:24 1 rest");
    let (events, flipped) = case.later(store, Fault::Once(&arm), None);
    let events = events.len();
    let image = case.image();
    let durable = case.check(store, &image);
    let live = case.check(store, &case.dir.join("world"));
    println!(
        "ROW|{store}|changed-at-every-read|-|{events} events|flipped={flipped}|live={live}|image={durable}"
    );
    assert!(
        flipped,
        "a 32-byte read at the log's start takes the changed byte"
    );
    [&live, &durable]
        .iter()
        .all(|sum| sum.ends_with(" absent=0"))
}

#[test]
#[ignore = "fails on main at 99558568: the engine's recovery admits no frame of a log whose header reads with its sum changed, the first-use step compares nothing at a count of 0 and empties the log, and 40 of 75 acknowledged puts are absent"]
fn each_store_reads_every_put_where_each_read_of_the_log_header_returns_its_sum_changed() {
    let stores = [
        ("records", "store.db-wal"),
        ("spool", "spool.db-wal"),
        ("blobs", ".db-wal"),
    ];
    let whole = stores.map(|(store, log)| at_every_read(store, log));
    assert_eq!(whole, [true; 3]);
}

/// One row of a later start over a log whose header's sum fails at the engine's recovery, so that the first-use
/// step stands at a count of 0. `answer` is the read fault's kind for the step's read of the header, the `nth`
/// read at offset 0 of the log, or `none`. The row holds whether a read took the fault, whether the later start
/// emptied the log, the later start's first refusal, and the counts of acknowledged puts absent from the live
/// files and from the synced image.
fn at_a_count_of_0(store: &str, log: &str, nth: usize, answer: &str) -> (bool, bool, [String; 3]) {
    let case = Case::filled(store);
    case.change_the_live_header();
    let arm = format!("{log}@0 {answer} {nth} once");
    let fault = match answer {
        "none" => Fault::AsWritten,
        _ => Fault::Once(&arm),
    };
    let (events, _) = case.later(store, fault, None);
    let emptied = events.iter().any(|event| event == "ftruncate db-wal 0 0");
    let met = fs::read_to_string(case.dir.join("reads/log")).is_ok_and(|text| !text.is_empty());
    let said = case.refusal();
    let image = case.image();
    let durable = case.check(store, &image);
    let live = case.check(store, &case.dir.join("world"));
    println!(
        "ROW|{store}|count-0|byte={}|{answer}|met={met}|emptied={emptied}|said={said}|live={live}|image={durable}",
        changed_byte()
    );
    (met, emptied, [said, live, durable])
}

const STEP_READS: [(&str, &str, usize); 3] = [
    ("records", "store.db-wal", 4),
    ("spool", "spool.db-wal", 4),
    ("blobs", ".db-wal", 3),
];

#[test]
#[ignore = "prints the rows of each store at a count of 0 over a header whose sum fails, byte 24 or the byte HEADER_SUM_BYTE names, where the step's read of the header answers an error, the file's end or a short count, and asserts no outcome"]
fn rows_of_each_store_at_a_count_of_0_under_a_header_read_that_fails_or_ends_short() {
    for (store, log, nth) in STEP_READS {
        for answer in ["none", "eio", "zero", "cut", "short"] {
            at_a_count_of_0(store, log, nth, answer);
        }
    }
}

#[test]
#[ignore = "fails on main at f653f19e: the engine's recovery admits no frame of a log whose header reads with its sum changed, the first-use step makes no read of the header at a count of 0 and empties the log, and 40 of 75 acknowledged puts are absent"]
fn each_store_keeps_its_log_at_a_count_of_0_where_the_header_read_fails_or_ends_short() {
    for (store, log, nth) in STEP_READS {
        for answer in ["eio", "zero", "cut"] {
            let (_, emptied, [said, live, durable]) = at_a_count_of_0(store, log, nth, answer);
            assert!(!emptied, "{store}, {answer}: the later start keeps the log");
            assert!(
                durable.ends_with(" absent=0"),
                "{store}, {answer}: the synced image holds every acknowledged put: {durable}; {said}; {live}"
            );
        }
    }
}

/// The engine's own read of the log's header during its recovery: the 1st read at offset 0 of the record
/// store's and a compartment's log, the 2nd of the spool's.
const ENGINE_READS: [(&str, &str, usize); 3] = [
    ("records", "store.db-wal", 1),
    ("spool", "spool.db-wal", 2),
    ("blobs", ".db-wal", 1),
];

fn at_the_engine_s_read(store: &str, log: &str, nth: usize) -> bool {
    let case = Case::filled(store);
    let arm = format!("{log}@0 flip:{} {nth} once", changed_byte());
    let (events, flipped) = case.later(store, Fault::Once(&arm), None);
    let events = events.len();
    let image = case.image();
    let durable = case.check(store, &image);
    let live = case.check(store, &case.dir.join("world"));
    println!(
        "ROW|{store}|changed-at-the-engine-s-read|byte={}|{events} events|flipped={flipped}|live={live}|image={durable}",
        changed_byte()
    );
    assert!(
        flipped,
        "the engine's 32-byte read at the log's start takes the changed byte"
    );
    [&live, &durable]
        .iter()
        .all(|sum| sum.ends_with(" absent=0"))
}

#[test]
#[ignore = "fails on main at f653f19e: the engine's recovery admits no frame where its one read of the log's header returns a byte changed, the first-use step empties the log at that count of 0, and 40 of 75 acknowledged puts are absent"]
fn each_store_reads_every_put_where_the_engine_s_read_of_the_log_header_returns_one_byte_changed() {
    let whole = ENGINE_READS.map(|(store, log, nth)| at_the_engine_s_read(store, log, nth));
    assert_eq!(whole, [true; 3]);
}
