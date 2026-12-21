use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const EXE: &str = env!("CARGO_BIN_EXE_tod-syncfault");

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

    fn puts(&self, store: &str, count: &str) -> Command {
        let mut command = Command::new(EXE);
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
            .env("SYNCFAULT_FAIL", "0")
            .args(["pass", "puts", store])
            .arg(self.dir.join("world"))
            .arg(self.dir.join("log"))
            .arg(count);
        command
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

    fn later(&self, store: &str, arm: Option<&str>, cut: Option<u64>) -> Vec<String> {
        let reads = self.dir.join("reads");
        fs::create_dir_all(&reads).expect("make the read fault's directory");
        if let Some(arm) = arm {
            fs::write(reads.join("arm"), format!("{arm}\n")).expect("arm the read fault");
        }
        let mut later = self.puts(store, "5");
        later
            .env("SYNCFAULT_READS", &reads)
            .env("SYNCFAULT_EVENTS", "1");
        if let Some(cut) = cut {
            later.env("SYNCFAULT_CUT_EVENT", cut.to_string());
        }
        later.status().expect("start the later process");
        let events = fs::read_to_string(self.dir.join("shadow/events.log")).unwrap_or_default();
        let fields = |line: &str| {
            let fields: Vec<&str> = line.split('\t').collect();
            let name = Path::new(fields[3]).extension().unwrap_or_default();
            let name = name.to_string_lossy();
            format!("{} {} {} {}", fields[2], name, fields[4], fields[5])
        };
        events.lines().map(fields).collect()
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
    whole: bool,
    flipped: bool,
    durable: bool,
}

fn rows(store: &str, arm: Option<&str>) -> Vec<Row> {
    let label = if arm.is_some() {
        "changed"
    } else {
        "as-written"
    };
    let probe = Case::filled(store);
    let events = probe.later(store, arm, None);
    let header = events
        .iter()
        .position(|event| event == "pwrite db-wal 0 32");
    let header = header.expect("the pass writes the log's header back");
    let emptied = events
        .iter()
        .position(|event| event == "ftruncate db-wal 0 0");
    let emptied = emptied.expect("the pass empties the log");
    assert!(
        header < emptied,
        "the header's write stands ahead of the truncation"
    );
    assert_eq!(
        probe.check(store, &probe.dir.join("world")),
        "SUM acked=75 absent=0",
        "a pass that ran to its end keeps every acknowledged put"
    );
    let last = emptied + 3;
    let mut found = Vec::new();
    for cut in 1..=last {
        let case = Case::filled(store);
        let seen = case.later(
            store,
            arm,
            Some(u64::try_from(cut).expect("a cut's number")),
        );
        let event = seen.last().cloned().unwrap_or_default();
        assert_eq!(seen.len(), cut, "the later start ends ahead of event {cut}");
        assert_eq!(event, events[cut - 1], "event {cut} of the cut run");
        let flipped = case.flipped();
        let image = case.image();
        let (device, cached) = (
            case.admitted(&image),
            case.admitted(&case.dir.join("world")),
        );
        let durable = case.check(store, &image);
        let live = case.check(store, &case.dir.join("world"));
        println!(
            "ROW|{store}|{label}|{cut}|{event}|flipped={flipped}|live={live}|image={durable}|live-log={cached}|image-log={device}"
        );
        let whole = [&live, &durable]
            .iter()
            .all(|sum| sum.ends_with(" absent=0"));
        let durable = durable.ends_with(" absent=0");
        found.push(Row {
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

#[test]
fn record_store_reads_every_commit_behind_a_stop_inside_its_first_use_pass_over_a_header_read_as_written()
 {
    assert_eq!(lost(&rows("records", None)), [0_usize; 0]);
}

#[test]
fn spool_reads_every_delivery_behind_a_stop_inside_its_first_use_pass_over_a_header_read_as_written()
 {
    assert_eq!(lost(&rows("spool", None)), [0_usize; 0]);
}

#[test]
fn blob_store_reads_every_payload_behind_a_stop_inside_its_first_use_pass_over_a_header_read_as_written()
 {
    assert_eq!(lost(&rows("blobs", None)), [0_usize; 0]);
}

fn changed(store: &str, arm: &str) -> Vec<usize> {
    let rows = rows(store, Some(arm));
    assert!(
        rows.iter().any(|row| row.flipped),
        "a 32-byte read at the log's start takes the changed byte"
    );
    lost(&rows)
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
    let rows = rows("blobs", Some(BLOBS));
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
    let events = case.later(store, Some(&arm), None).len();
    let flipped = case.flipped();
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
