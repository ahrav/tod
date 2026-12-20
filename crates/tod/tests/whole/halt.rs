//! A reader stopped while holding a read mark prevents the truncation of its spool's log.

use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use tod_core::ports::intake::{Arrival, Intake};
use tod_core::records::{DeliveryKey, EventKind, Position, SourceId};
use tod_intake_spool::IntakeSpool;
use tod_store_sqlite::system_clock;

use crate::{SPOOL, Shape, source};

pub const PIN_SPOOL: &str = "TOD_WHOLE_PIN_SPOOL";
pub const HALT_MS: &str = "TOD_WHOLE_HALT_MS";
pub const HALT_LATER: &str = "TOD_WHOLE_HALT_LATER";
pub const HALT_SPOOL: &str = "TOD_WHOLE_HALT_SPOOL";
const STOP_FILE: &str = "pin.stop";
const MAX_FRAMES: u64 = 4_096 * (u16::MAX as u64 - 8) + 4_062;
const UNDER: u64 = 100;
const READ_MARKS: std::ops::RangeInclusive<u64> = 124..=127;

pub fn pin(root: &Path) {
    let name = std::env::var(PIN_SPOOL).unwrap_or_else(|_| SPOOL.to_owned());
    let spool = IntakeSpool::open(&root.join(name)).expect("the reader's spool handle opens");
    println!("READY");
    std::io::stdout()
        .flush()
        .expect("the reader's announcement leaves");
    let stop = root.join(STOP_FILE);
    while !stop.exists() {
        for _ in 0..64 {
            let _ = spool.read(&source(), Position::START, 64);
        }
    }
}

fn signal(pid: u32, name: &str) {
    let sent = Command::new("kill")
        .arg(format!("-{name}"))
        .arg(pid.to_string())
        .status();
    assert!(
        sent.is_ok_and(|status| status.success()),
        "the signal {name} reaches the process {pid}"
    );
}

fn stopped(pid: u32) -> bool {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
    let state = stat
        .rsplit(')')
        .next()
        .and_then(|rest| rest.trim().chars().next());
    state == Some('T')
}

fn holds_mark(pid: u32, index: u64) -> bool {
    let locks = fs::read_to_string("/proc/locks").unwrap_or_default();
    locks.lines().any(|line| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let [_, "POSIX", _, "READ", owner, file, start, _] = fields.as_slice() else {
            return false;
        };
        let inode = file.rsplit(':').next().and_then(|text| text.parse().ok());
        let start = start.parse::<u64>().ok();
        owner.parse() == Ok(pid)
            && inode == Some(index)
            && start.is_some_and(|start| READ_MARKS.contains(&start))
    })
}

fn page_size(dir: &Path) -> u64 {
    let file = fs::read(dir.join("spool.db")).expect("the spool's file reads");
    match u16::from_be_bytes([file[16], file[17]]) {
        1 => 65_536,
        size => u64::from(size),
    }
}

pub fn log_frames(dir: &Path) -> u64 {
    let length = fs::metadata(dir.join("spool.db-wal")).map_or(0, |log| log.len());
    length.saturating_sub(32) / (page_size(dir) + 24)
}

pub struct Pin {
    child: Child,
    root: PathBuf,
    pub tries: usize,
}

pub fn hold(root: &Path, shape: Shape, name: &str) -> Pin {
    let dir = root.join(name);
    let mut child = crate::role(root, "pin", shape)
        .env(PIN_SPOOL, name)
        .stdout(Stdio::piped())
        .spawn()
        .expect("the reader starts");
    let out = child.stdout.take().expect("the reader's output is piped");
    let mut line = String::new();
    let read = BufReader::new(out).read_line(&mut line);
    assert!(
        read.is_ok_and(|read| read > 0),
        "the reader announces itself"
    );
    let index = fs::metadata(dir.join("spool.db-shm")).expect("the log's index stands");
    let pid = child.id();
    let mut tries = 0;
    loop {
        tries += 1;
        signal(pid, "STOP");
        let sent = Instant::now();
        while !stopped(pid) && sent.elapsed() < Duration::from_millis(200) {
            std::thread::yield_now();
        }
        if holds_mark(pid, index.ino()) {
            break;
        }
        assert!(
            tries < 20_000,
            "a stop finds the reader holding a read mark"
        );
        signal(pid, "CONT");
        std::thread::sleep(Duration::from_micros(100 + (tries as u64 * 137) % 900));
    }
    Pin {
        child,
        root: root.to_owned(),
        tries,
    }
}

pub fn lengthen(root: &Path, name: &str) -> u64 {
    let dir = root.join(name);
    let long = 32 + (MAX_FRAMES - UNDER) * (page_size(&dir) + 24);
    let log = OpenOptions::new()
        .write(true)
        .open(dir.join("spool.db-wal"));
    let log = log.expect("the log opens for its new length");
    log.set_len(long).expect("the log takes its length");
    long
}

impl Pin {
    pub fn release(mut self) {
        fs::write(self.root.join(STOP_FILE), b"").expect("the stop file is written");
        signal(self.child.id(), "CONT");
        let ended = self.child.wait().expect("the reader is collected");
        assert!(ended.success(), "the reader ends at the stop file");
    }
}

pub fn settled_lines(root: &Path) -> Vec<String> {
    let mut told = Vec::new();
    for entry in fs::read_dir(root).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with("host-") || !name.ends_with(".err") {
            continue;
        }
        let text = fs::read_to_string(entry.path()).unwrap_or_default();
        let settled = text
            .lines()
            .filter_map(|line| line.strip_prefix("host: settled at "));
        told.extend(settled.map(|at| format!("{name} {at}")));
    }
    told.sort();
    told
}

pub fn refused(root: &Path) -> (usize, usize) {
    let (mut hosts, mut feeder) = (0, 0);
    for entry in fs::read_dir(root).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let full = |line: &&str| line.contains(tod_intake_spool::LOG_FULL);
        let count = || {
            let text = fs::read_to_string(entry.path()).unwrap_or_default();
            text.lines().filter(full).count()
        };
        if name.starts_with("host-") && name.ends_with(".err") {
            hosts += count();
        } else if name == "feed.err" {
            feeder += count();
        }
    }
    (hosts, feeder)
}

fn arrival(nth: usize, payload: usize) -> Arrival {
    let key = DeliveryKey::new(&format!("grow-{payload}-{nth}")).expect("a delivery key");
    let kind = EventKind::new("build").expect("a label");
    Arrival::new(key, kind, vec![], vec![7; payload])
}

fn grow(
    dir: &Path,
    count: usize,
    payload: usize,
    held: Option<(&Path, Shape)>,
) -> (u64, u64, Duration) {
    let spool = IntakeSpool::create(dir, system_clock()).expect("the spool is made");
    let source = SourceId::new("grow").expect("a source name");
    spool
        .append(&source, &arrival(0, payload))
        .expect("the first append");
    let pin = held.map(|(root, shape)| {
        let name = dir.file_name().expect("a directory name").to_string_lossy();
        hold(root, shape, &name)
    });
    let before = log_frames(dir);
    let started = Instant::now();
    for nth in 1..=count {
        spool
            .append(&source, &arrival(nth, payload))
            .expect("an append beside the reader");
        let batch = spool.read(&source, Position::START, 8).expect("a read");
        spool
            .ack(&source, batch.position())
            .expect("an acknowledgement");
    }
    let took = started.elapsed();
    let after = log_frames(dir);
    if let Some(pin) = pin {
        pin.release();
    }
    (before, after, took)
}

pub fn log_growth_under_a_stalled_reader() {
    let run = crate::new_run();
    let shape = Shape::of_env();
    let sizes = [(16, 2_000), (4_096, 2_000), (65_536, 500), (1_048_576, 100)];
    for (payload, count) in sizes {
        for held in [false, true] {
            let root = run.join(format!("grow-{payload}-{held}"));
            fs::create_dir_all(&root).expect("the root's directory is made");
            let dir = root.join(SPOOL);
            let pinned = held.then_some((root.as_path(), shape));
            let (before, after, took) = grow(&dir, count, payload, pinned);
            let each = (after - before) as f64 / count as f64;
            let pairs = if each > 0.0 {
                (MAX_FRAMES as f64 / each) as u64
            } else {
                0
            };
            println!(
                "payload {payload} bytes, {count} appends each acknowledged, reader stalled={held}: the log \
                 holds {before} frames before and {after} after, {each:.2} frames a pair, {} us a pair; \
                 {pairs} pairs reach the bound of {MAX_FRAMES} frames",
                took.as_micros() / count as u128
            );
        }
    }
}

pub fn prime(dir: &Path) -> IntakeSpool {
    let spool = IntakeSpool::open(dir).expect("the driver's spool handle opens");
    let held = SourceId::new("whole-held").expect("a source name");
    let at = spool
        .append(&held, &arrival(0, 16))
        .expect("the driver's append");
    spool.ack(&held, at).expect("the driver's acknowledgement");
    spool
}
