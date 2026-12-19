use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::{Connection, OpenFlags};
use tod::burst::{COMPARTMENTS, INVARIANTS, PER_COMPARTMENT, STALE_AFTER_MS};
use tod::mix::{self, Stream};
use tod::stores::{self, BLOBS, RECORDS, Scratch};
use tod_core::ports::clock::Clock;
use tod_core::ports::failure_bundles::{BundleKey, FailureBundle};
use tod_core::ports::intake::{Arrival, COMMIT_BOUND};
use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::{
    CompartmentId, Locator, ScopeId, SourceCursor, SourceId, Timestamp, WorkerId,
};
use tod_kernel::Kernel;

const ORIGIN: u64 = 1_800_000_000_000;
const SCOPE_TAG: u64 = 0x7461_6b65_7363_6f70;
const ARRIVAL_TAG: u64 = 0x7461_6b65_6172_7276;
const SOURCES: usize = PER_COMPARTMENT * COMPARTMENTS;
const WINDOW: usize = 4 * SOURCES;
const LOG_HEADER: u64 = 32;
const FRAME_HEADER: u64 = 24;
const RECORD_PAGE: u64 = 4_096;
const BLOB_PAGE: u64 = 1_024;

struct Ticking(AtomicU64);

impl Clock for Ticking {
    fn now(&self) -> Timestamp {
        Timestamp::from_millis(self.0.fetch_add(1, Ordering::Relaxed))
    }
}

/// `Rising` substitutes `nth` for the first key draw. Both modes consume both draws, so the other bundle fields
/// are identical for the same `seed` and `nth`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Keys {
    Random,
    Rising,
}

fn arrival(seed: u64, nth: u64, keys: Keys) -> Arrival {
    let mut draws = Stream::keyed(seed, ARRIVAL_TAG, nth);
    let (first, second) = (draws.draw(), draws.draw());
    let first = if keys == Keys::Rising { nth } else { first };
    let key = mix::delivery_key(first, second);
    let build = format!(
        "{:016x}{:016x}{:08x}",
        draws.draw(),
        draws.draw(),
        draws.draw() >> 32
    );
    let bundle_seed = draws.draw();
    let invariant = INVARIANTS[(draws.draw() % INVARIANTS.len() as u64) as usize];
    let count = 2 + draws.draw() % 4;
    let artifacts = (0..count).map(|n| {
        let len = (60 + draws.draw() % 61) as usize;
        let mut text = format!("artifacts/take-in/{nth}/{n}/");
        while text.len() < len {
            text.push_str(&format!("{:016x}", draws.draw()));
        }
        text.truncate(len);
        Locator::new(&text).expect("a locator of the workload")
    });
    let artifacts = artifacts.collect();
    let key = BundleKey::new(&key);
    FailureBundle::new(key, build, bundle_seed, invariant.to_owned(), artifacts)
        .arrival()
        .expect("a bundle of the workload gives its arrival")
}

/// `kind` holds the B-tree page-type byte at page offset 100 on page 1 and offset 0 on other B-tree pages.
#[derive(Clone, Copy)]
struct Frame {
    page: u32,
    commit: bool,
    kind: u8,
}

struct Log {
    path: PathBuf,
    page: u64,
    salts: [u8; 8],
    next: u64,
}

impl Log {
    fn new(path: PathBuf, page: u64) -> Self {
        Self {
            path,
            page,
            salts: [0; 8],
            next: 0,
        }
    }

    /// Starting at `next`, `added` returns consecutive frames whose salts match the log header's salts. When the
    /// header's salts differ from the stored ones, `added` stores them and sets `next` to 0 first.
    fn added(&mut self) -> Vec<Frame> {
        let mut frames = Vec::new();
        let Ok(file) = File::open(&self.path) else {
            return frames;
        };
        let mut header = [0_u8; LOG_HEADER as usize];
        if file.read_exact_at(&mut header, 0).is_err() {
            return frames;
        }
        if header[16..24] != self.salts {
            self.salts.copy_from_slice(&header[16..24]);
            self.next = 0;
        }
        loop {
            let at = LOG_HEADER + self.next * (FRAME_HEADER + self.page);
            let mut head = [0_u8; FRAME_HEADER as usize];
            if file.read_exact_at(&mut head, at).is_err() || head[8..16] != self.salts {
                return frames;
            }
            let word = |from: usize| {
                u32::from_be_bytes(head[from..from + 4].try_into().expect("four bytes"))
            };
            let page = word(0);
            let offset = if page == 1 { 100 } else { 0 };
            let mut kind = [0_u8; 1];
            file.read_exact_at(&mut kind, at + FRAME_HEADER + offset)
                .expect("a frame holds its page");
            frames.push(Frame {
                page,
                commit: word(4) != 0,
                kind: kind[0],
            });
            self.next += 1;
        }
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
struct Shape {
    leaves: u64,
    interior: u64,
    overflow: u64,
    depth: usize,
}

struct Trees {
    pages: HashMap<u32, (String, bool)>,
    shapes: BTreeMap<String, Shape>,
    page_count: u32,
}

fn trees(file: &Path) -> Trees {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let connection = Connection::open_with_flags(file, flags).expect("open the file to read");
    let page_count = connection
        .query_row("PRAGMA main.page_count", [], |row| row.get(0))
        .expect("the file's page count");
    let mut statement = connection
        .prepare("SELECT name, path, pageno, pagetype FROM dbstat")
        .expect("prepare the read of dbstat");
    let mut rows = statement.query([]).expect("read dbstat");
    let (mut pages, mut shapes) = (HashMap::new(), BTreeMap::<String, Shape>::new());
    while let Some(row) = rows.next().expect("a row of dbstat") {
        let name: String = row.get(0).expect("a tree's name");
        let path: String = row.get(1).expect("a page's path");
        let page: u32 = row.get(2).expect("a page's number");
        let kind: String = row.get(3).expect("a page's type");
        let shape = shapes.entry(name.clone()).or_default();
        match kind.as_str() {
            "leaf" => {
                shape.leaves += 1;
                shape.depth = shape.depth.max(path.matches('/').count());
            }
            "internal" => shape.interior += 1,
            _ => shape.overflow += 1,
        }
        pages.insert(page, (name, kind == "overflow"));
    }
    Trees {
        pages,
        shapes,
        page_count,
    }
}

#[derive(Default)]
struct Counts {
    frames: BTreeMap<(String, &'static str), u64>,
    total: u64,
    least: u64,
    most: u64,
    shapes: BTreeMap<String, Shape>,
}

impl Counts {
    fn add(&mut self, chunks: &[Vec<Frame>], trees: &Trees) {
        for chunk in chunks {
            let count = chunk.len() as u64;
            self.least = if self.total == 0 {
                count
            } else {
                self.least.min(count)
            };
            self.most = self.most.max(count);
            self.total += count;
            for frame in chunk {
                assert!(
                    frame.page <= trees.page_count,
                    "a frame's page lies in the file"
                );
                let (tree, overflow) = match trees.pages.get(&frame.page) {
                    Some((tree, overflow)) => (tree.clone(), *overflow),
                    None => ("(no tree)".to_owned(), false),
                };
                let kind = match frame.kind {
                    _ if overflow => "overflow",
                    2 | 5 => "interior",
                    10 | 13 => "leaf",
                    _ => "other",
                };
                *self.frames.entry((tree, kind)).or_default() += 1;
            }
        }
        for (tree, shape) in &trees.shapes {
            let sum = self.shapes.entry(tree.clone()).or_default();
            sum.leaves += shape.leaves;
            sum.interior += shape.interior;
            sum.overflow += shape.overflow;
            sum.depth = sum.depth.max(shape.depth);
        }
    }

    fn of(&self, tree: &str, kind: &'static str) -> u64 {
        let key = (tree.to_owned(), kind);
        self.frames.get(&key).copied().unwrap_or(0)
    }
}

struct Window {
    stored: u64,
    records: Counts,
    blobs: Counts,
}

struct Take {
    scratch: Scratch,
    memory: InMemoryPorts,
    kernel: Kernel,
    sources: Vec<SourceId>,
    compartments: [CompartmentId; COMPARTMENTS],
    record_log: Log,
    blob_logs: Vec<Log>,
    seed: u64,
    keys: Keys,
    pushed: u64,
    chunks: u64,
    whole_logs: u64,
    /// The first `turn` sources take the chunks in rotation.
    turn: usize,
}

fn hex(compartment: CompartmentId) -> String {
    let bytes = compartment.scope().to_bytes();
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

impl Take {
    fn new(root: &Path, seed: u64, keys: Keys, turn: usize) -> Self {
        assert!((1..=SOURCES).contains(&turn), "a count of sources");
        let scratch = Scratch::new(root, "take-in-pages").expect("a new scratch directory");
        let dir = scratch.path().join("stores");
        let made = stores::create(&dir).expect("the two stores");
        let mut draws = Stream::keyed(seed, SCOPE_TAG, 0);
        let scopes: [ScopeId; COMPARTMENTS] = std::array::from_fn(|_| {
            let draw = (u128::from(draws.draw()) << 64) | u128::from(draws.draw());
            ScopeId::mint(Timestamp::from_millis(ORIGIN), draw).expect("a scope id")
        });
        let compartments = scopes.map(CompartmentId::of);
        let sources: Vec<SourceId> = (0..SOURCES)
            .map(|source| SourceId::new(&format!("burst-source-{source}")).expect("a source id"))
            .collect();
        let created = made.records.now().expect("the store's clock");
        let mut cursors = Transaction::new();
        for (source, id) in sources.iter().enumerate() {
            let at = source / PER_COMPARTMENT;
            let cursor = SourceCursor::new(
                id.clone(),
                STALE_AFTER_MS,
                scopes[at],
                compartments[at],
                created,
            );
            cursors = cursors.put(Record::SourceCursor(cursor), Expect::Absent);
        }
        made.records.commit(cursors).expect("the cursors land");
        let memory = InMemoryPorts::new(seed);
        let mut ports = memory.ports();
        ports.record_store = Arc::new(made.records);
        ports.blob_store = Arc::new(made.blobs);
        ports.clock = Arc::new(Ticking(AtomicU64::new(1)));
        let worker = WorkerId::mint(Timestamp::from_millis(ORIGIN), 0).expect("a worker id");
        let kernel = Kernel::new(ports, worker);
        let log = |file: PathBuf, page| {
            let mut name = file.into_os_string();
            name.push("-wal");
            Log::new(PathBuf::from(name), page)
        };
        let record_file = dir.join(RECORDS).join(tod_store_sqlite::FILE_NAME);
        let mut record_log = log(record_file, RECORD_PAGE);
        record_log.added();
        let blob_file = |compartment| dir.join(BLOBS).join(hex(compartment) + ".db");
        let blob_logs = compartments.map(|compartment| log(blob_file(compartment), BLOB_PAGE));
        Self {
            scratch,
            memory,
            kernel,
            sources,
            compartments,
            record_log,
            blob_logs: blob_logs.into(),
            seed,
            keys,
            pushed: 0,
            chunks: 0,
            whole_logs: 0,
            turn,
        }
    }

    fn stores(&self) -> PathBuf {
        self.scratch.path().join("stores")
    }

    fn next_source(&self) -> usize {
        (self.chunks % self.turn as u64) as usize
    }

    /// For one chunk from the next source, `chunk` returns new WAL frames as `(record store frames, compartment
    /// blob frames)`.
    fn chunk(&mut self) -> (Vec<Frame>, Vec<Frame>) {
        let source = self.next_source();
        for _ in 0..COMMIT_BOUND {
            let arrival = arrival(self.seed, self.pushed, self.keys);
            self.memory.intake().push(&self.sources[source], arrival);
            self.pushed += 1;
        }
        let outcome = self.kernel.intake(&self.sources[source], COMMIT_BOUND);
        let outcome = outcome.expect("the chunk's take-in");
        assert_eq!(
            (outcome.stored.len(), outcome.duplicates),
            (COMMIT_BOUND, 0),
            "each delivery of the chunk is stored"
        );
        self.chunks += 1;
        let records = self.record_log.added();
        let mut blobs = Vec::new();
        for (at, log) in self.blob_logs.iter_mut().enumerate() {
            let added = log.added();
            if at == source / PER_COMPARTMENT {
                blobs = added;
            } else {
                assert!(added.is_empty(), "another compartment's log stands still");
            }
        }
        let own = [&self.record_log, &self.blob_logs[source / PER_COMPARTMENT]];
        for (log, frames) in own.into_iter().zip([&records, &blobs]) {
            let commits = frames.iter().filter(|frame| frame.commit).count();
            let closed = frames.last().is_some_and(|frame| frame.commit);
            assert!(commits == 1 && closed, "one commit, which ends the frames");
            let pages: HashSet<u32> = frames.iter().map(|frame| frame.page).collect();
            assert_eq!(pages.len(), frames.len(), "a commit writes each page once");
            let length = std::fs::metadata(&log.path)
                .expect("the log's length")
                .len();
            if length == LOG_HEADER + log.next * (FRAME_HEADER + log.page) {
                self.whole_logs += 1;
            }
        }
        (records, blobs)
    }

    fn fill_to(&mut self, stored: u64) {
        while self.pushed < stored {
            self.chunk();
        }
        assert_eq!(
            self.pushed, stored,
            "a window starts at a whole count of chunks"
        );
        assert_eq!(self.next_source(), 0, "a window starts at source 0");
    }

    fn window(&mut self) -> Window {
        let stored = self.pushed;
        let (mut records, mut blobs) = (Vec::new(), vec![Vec::new(); COMPARTMENTS]);
        for _ in 0..WINDOW {
            let at = self.next_source() / PER_COMPARTMENT;
            let (record, blob) = self.chunk();
            records.push(record);
            blobs[at].push(blob);
        }
        let dir = self.stores();
        let mut window = Window {
            stored,
            records: Counts::default(),
            blobs: Counts::default(),
        };
        let file = dir.join(RECORDS).join(tod_store_sqlite::FILE_NAME);
        window.records.add(&records, &trees(&file));
        assert_eq!(engine_frames(&file), self.record_log.next);
        let logs = self.compartments.iter().zip(&self.blob_logs);
        for ((compartment, log), chunks) in logs.zip(&blobs) {
            let file = dir.join(BLOBS).join(hex(*compartment) + ".db");
            window.blobs.add(chunks, &trees(&file));
            assert_eq!(engine_frames(&file), log.next);
        }
        window
    }

    fn remove(self) {
        let Self {
            scratch,
            memory,
            kernel,
            compartments,
            ..
        } = self;
        drop((kernel, memory));
        let run = scratch.path().to_path_buf();
        scratch
            .remove_stores(&run.join("stores"), &compartments)
            .expect("the stores' files are removed by name");
        scratch
            .remove(&[], &[run])
            .expect("the run's directory is removed");
    }
}

fn engine_frames(file: &Path) -> u64 {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let connection = Connection::open_with_flags(file, flags).expect("open the file to read");
    let (busy, frames): (i64, i64) = connection
        .query_row("PRAGMA main.wal_checkpoint(NOOP)", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .expect("the engine's count of the log's frames");
    assert_eq!(busy, 0, "the engine reads its log");
    u64::try_from(frames).expect("a count of frames")
}

fn print(label: &str, window: &Window) {
    let stored = window.stored;
    for (store, counts, page) in [
        ("records", &window.records, RECORD_PAGE),
        ("blobs", &window.blobs, BLOB_PAGE),
    ] {
        for ((tree, kind), frames) in &counts.frames {
            let a_chunk = *frames as f64 / WINDOW as f64;
            println!(
                "take-in {label} stored={stored} store={store} tree={tree} kind={kind} frames={frames} \
                 a_chunk={a_chunk:.2}"
            );
        }
        let (total, least, most) = (counts.total, counts.least, counts.most);
        let bytes = total * (FRAME_HEADER + page);
        println!(
            "take-in {label} stored={stored} store={store} total={total} a_chunk={:.2} least={least} \
             most={most} log_bytes={bytes}",
            total as f64 / WINDOW as f64
        );
        for (tree, shape) in &counts.shapes {
            let Shape {
                leaves,
                interior,
                overflow,
                depth,
            } = shape;
            println!(
                "take-in {label} stored={stored} store={store} shape={tree} leaves={leaves} \
                 interior={interior} overflow={overflow} depth={depth}"
            );
        }
    }
}

#[test]
#[ignore = "prints the frames of a window of chunks behind each count of stored events in TOD_TAKE_IN_WINDOWS; run by name"]
fn a_table_of_the_pages_a_chunk_s_take_in_writes() {
    let var =
        |name: &str, default: &str| std::env::var(name).unwrap_or_else(|_| default.to_owned());
    let keys = match var("TOD_TAKE_IN_KEYS", "random").as_str() {
        "random" => Keys::Random,
        "rising" => Keys::Rising,
        other => panic!("TOD_TAKE_IN_KEYS is random or rising: {other}"),
    };
    let seed: u64 = var("TOD_TAKE_IN_SEED", "0").parse().expect("a seed");
    let windows = var("TOD_TAKE_IN_WINDOWS", "1920,19200");
    let windows = windows.split(',').map(|count| count.trim().parse::<u64>());
    let windows: Vec<u64> = windows.collect::<Result<_, _>>().expect("counts of events");
    let root = var("TOD_TAKE_IN_ROOT", env!("CARGO_TARGET_TMPDIR"));
    let turn: usize = var("TOD_TAKE_IN_SOURCES", "8")
        .parse()
        .expect("a count of sources");
    let label = format!(
        "keys={} seed={seed} sources={turn}",
        if keys == Keys::Rising {
            "rising"
        } else {
            "random"
        }
    );
    let mut take = Take::new(Path::new(&root), seed, keys, turn);
    println!();
    for stored in windows {
        take.fill_to(stored);
        print(&label, &take.window());
    }
    let (chunks, whole) = (take.chunks, take.whole_logs);
    println!("take-in {label} end chunks={chunks} log_lengths_equal_to_the_count={whole}");
    take.remove();
}
