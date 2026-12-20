use std::fs::{File, OpenOptions};
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

const FRAME: u64 = 24 + 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Grow,
    Over,
    Hole,
    SetAside,
    KeptAside,
    OverWhole,
    GrowWhole,
}

const STATES: [State; 7] = [
    State::Grow,
    State::Over,
    State::Hole,
    State::SetAside,
    State::KeptAside,
    State::OverWhole,
    State::GrowWhole,
];

impl State {
    fn name(self) -> &'static str {
        match self {
            State::Grow => "a write that lengthens the file, fdatasync",
            State::Over => "a write over blocks already written, fdatasync",
            State::Hole => "a write into a hole inside the length, fdatasync",
            State::SetAside => "a write into space set aside inside the length, fdatasync",
            State::KeptAside => "a write that lengthens the file into space set aside, fdatasync",
            State::OverWhole => "a write over blocks already written, fsync",
            State::GrowWhole => "a write that lengthens the file, fsync",
        }
    }

    fn whole(self) -> bool {
        matches!(self, State::OverWhole | State::GrowWhole)
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct Device {
    writes: u64,
    sectors: u64,
    flushes: u64,
}

fn device(name: &str) -> Device {
    let text = std::fs::read_to_string(format!("/sys/block/{name}/stat")).unwrap_or_default();
    let cells: Vec<u64> = text
        .split_whitespace()
        .filter_map(|cell| cell.parse().ok())
        .collect();
    let at = |index: usize| cells.get(index).copied().unwrap_or(0);
    Device {
        writes: at(4),
        sectors: at(6),
        flushes: at(15),
    }
}

fn aside(path: &Path, bytes: u64, keep: bool) {
    let mut command = Command::new("fallocate");
    if keep {
        command.arg("-n");
    }
    let status = command.arg("-l").arg(bytes.to_string()).arg(path).status();
    assert!(
        status.is_ok_and(|status| status.success()),
        "fallocate runs"
    );
}

fn prepared(path: &Path, state: State, count: u64) -> File {
    let _ = std::fs::remove_file(path);
    let open = |path: &Path| {
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        options.open(path).expect("the directory takes the file")
    };
    let file = open(path);
    let bytes = count * FRAME;
    match state {
        State::Grow | State::GrowWhole => {}
        State::Over | State::OverWhole => {
            let block = vec![0x5a_u8; 1 << 16];
            let mut at = 0;
            while at < bytes {
                let take = usize::try_from((bytes - at).min(1 << 16)).unwrap_or(1 << 16);
                file.write_all_at(&block[..take], at)
                    .expect("the file takes the bytes");
                at += take as u64;
            }
        }
        State::Hole => file.set_len(bytes).expect("the file takes its length"),
        State::SetAside => aside(path, bytes, false),
        State::KeptAside => aside(path, bytes, true),
    }
    file.sync_all().expect("the file syncs");
    file
}

struct Sync {
    nanos: u64,
    writes: u64,
    sectors: u64,
    flushes: u64,
}

fn run(dir: &Path, state: State, count: u64, name: &str) -> Vec<Sync> {
    let path = dir.join("synced.bin");
    let file = prepared(&path, state, count);
    let frame = vec![0xa5_u8; FRAME as usize];
    let mut syncs = Vec::new();
    for at in 0..count {
        file.write_all_at(&frame, at * FRAME)
            .expect("the file takes a frame");
        let before = device(name);
        let began = Instant::now();
        let done = if state.whole() {
            file.sync_all()
        } else {
            file.sync_data()
        };
        let nanos = u64::try_from(began.elapsed().as_nanos()).unwrap_or(u64::MAX);
        done.expect("the file syncs");
        let after = device(name);
        syncs.push(Sync {
            nanos,
            writes: after.writes - before.writes,
            sectors: after.sectors - before.sectors,
            flushes: after.flushes - before.flushes,
        });
    }
    drop(file);
    let _ = std::fs::remove_file(&path);
    syncs
}

fn at(sorted: &[u64], share: usize) -> u64 {
    sorted.get(sorted.len() * share / 100).copied().unwrap_or(0)
}

fn shares(values: impl Iterator<Item = u64>) -> String {
    let mut counts = std::collections::BTreeMap::new();
    for value in values {
        *counts.entry(value.min(6)).or_insert(0_u64) += 1;
    }
    let each: Vec<String> = counts
        .iter()
        .map(|(value, n)| format!("{value}: {n}"))
        .collect();
    each.join(", ")
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mode = args.next().unwrap_or_default();
    let dir = PathBuf::from(args.next().unwrap_or_default());
    let count = args
        .next()
        .and_then(|text| text.parse().ok())
        .unwrap_or(1000);
    let name = args.next().unwrap_or_else(|| "none".to_owned());
    if !dir.is_dir() || !["file", "log"].contains(&mode.as_str()) {
        eprintln!(
            "synced file|log <directory> <syncs a state or commits> <block device name> [a further open every so many commits]"
        );
        return;
    }
    if mode == "log" {
        let opens = args.next().and_then(|text| text.parse().ok()).unwrap_or(0);
        return logged(&dir, count, &name, opens);
    }
    println!(
        "synced\tstate\tsyncs\tmicroseconds: tenth\tmedian\tninetieth\tgreatest\tsyncs under 1.4 ms\tsyncs of 1.4 ms and more\tthe device's writes a sync, 6 for 6 and more: count\tthe device's sectors a sync: median\tthe device's flushes in all"
    );
    for state in STATES {
        let syncs = run(&dir, state, count, &name);
        let mut nanos: Vec<u64> = syncs.iter().map(|sync| sync.nanos).collect();
        nanos.sort_unstable();
        let mut sectors: Vec<u64> = syncs.iter().map(|sync| sync.sectors).collect();
        sectors.sort_unstable();
        let under = nanos.iter().filter(|nanos| **nanos < 1_400_000).count();
        println!(
            "synced\t{}\t{}\t{}\t{}\t{}\t{}\t{under}\t{}\t{}\t{}\t{}",
            state.name(),
            syncs.len(),
            at(&nanos, 10) / 1_000,
            at(&nanos, 50) / 1_000,
            at(&nanos, 90) / 1_000,
            nanos.last().copied().unwrap_or(0) / 1_000,
            syncs.len() - under,
            shares(syncs.iter().map(|sync| sync.writes)),
            at(&sectors, 50),
            syncs.iter().map(|sync| sync.flushes).sum::<u64>(),
        );
    }
}

fn length(path: &Path) -> u64 {
    std::fs::metadata(path).map_or(0, |found| found.len())
}

fn logged(root: &Path, count: u64, name: &str, opens: u64) {
    use retrieval_wire::gate::kernel::at;
    use retrieval_wire::gate::shelf::{Shelf, Store};
    use tod_core::ports::record_store::{Expect, Record, Transaction};
    use tod_core::records::{CompartmentId, ScopeId, Serves, Task, TaskId};

    let mut shelf = Shelf::of(&Store::Sqlite(root.to_path_buf()), at());
    let store = shelf.handle();
    let dir = shelf.dir().expect("a store on disk").to_path_buf();
    let log = dir.join(format!("{}-wal", tod_store_sqlite::FILE_NAME));
    let scope = ScopeId::mint(at(), 1).expect("the start lies inside the id range");
    println!(
        "logged\tcommit\tmicroseconds\tthe log's length ahead\tthe log's length behind\tthe commit\tthe device's writes\tthe device's sectors\tanswer"
    );
    for n in 0..count {
        if opens > 0 && n > 0 && n % opens == 0 {
            drop(shelf.open());
        }
        let task = TaskId::mint(at(), 0x1000 + u128::from(n));
        let task = task.expect("the start lies inside the id range");
        let row = Task::new(task, Serves::Goal, scope, CompartmentId::of(scope), at());
        let put = Transaction::new().put(Record::Task(row), Expect::Absent);
        let (ahead, before) = (length(&log), device(name));
        let began = Instant::now();
        let done = store.commit(put);
        let micros = began.elapsed().as_micros();
        let (behind, after) = (length(&log), device(name));
        let kind = match behind.cmp(&ahead) {
            std::cmp::Ordering::Greater => "lengthens the log",
            std::cmp::Ordering::Equal => "writes inside the log's length",
            std::cmp::Ordering::Less => "shortens the log",
        };
        println!(
            "logged\t{n}\t{micros}\t{ahead}\t{behind}\t{kind}\t{}\t{}\t{done:?}",
            after.writes - before.writes,
            after.sectors - before.sectors
        );
    }
}
