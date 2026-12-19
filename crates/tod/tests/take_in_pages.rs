//! The report groups per-chunk frame counts by the number of records or blobs already stored.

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
    CompartmentId, CorrelationId, EventStatus, Key, Locator, ScopeId, SourceCursor, SourceId,
    TaskId, Timestamp, WorkerId,
};
use tod_kernel::Kernel;

const ORIGIN: u64 = 1_800_000_000_000;
const SCOPE_TAG: u64 = 0x7461_6b65_7363_6f70;
const ARRIVAL_TAG: u64 = 0x7461_6b65_6172_7276;
const BOUND_TAG: u64 = 0x7461_6b65_626f_756e;
const TASK_TAG: u64 = 0x7461_6b65_7461_736b;
const TASKS: u64 = mix::TASKS;
const SOURCES: usize = PER_COMPARTMENT * COMPARTMENTS;
const WINDOW: usize = 4 * SOURCES;
const LOG_HEADER: u64 = 32;
const FRAME_HEADER: u64 = 24;
const RECORD_PAGE: u64 = 4_096;
const BLOB_PAGE: u64 = 512;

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

/// `Bound` exercises the `PendingEventTask` index for every pending event and the `PendingCorrelation` index
/// when the second `bound.draw()` is divisible by 8.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Form {
    Bundle,
    Bound,
}

fn arrival(seed: u64, nth: u64, keys: Keys, form: Form) -> Arrival {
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
    let arrival = FailureBundle::new(key, build, bundle_seed, invariant.to_owned(), artifacts)
        .arrival()
        .expect("a bundle of the workload gives its arrival");
    if form == Form::Bundle {
        return arrival;
    }
    let mut bound = Stream::keyed(seed, BOUND_TAG, nth);
    let wide = |high: u64, low: u64| (u128::from(high) << 64) | u128::from(low);
    let task = Stream::keyed(seed, TASK_TAG, bound.draw() % TASKS).draw();
    let task = TaskId::mint(Timestamp::from_millis(ORIGIN), wide(task, mix::mix64(task)));
    let arrival = arrival.with_task(task.expect("a task id"));
    if !bound.draw().is_multiple_of(8) {
        return arrival;
    }
    let at = Timestamp::from_millis(ORIGIN + nth);
    let id = CorrelationId::mint(at, wide(bound.draw(), bound.draw()));
    arrival.with_correlation_id(id.expect("a correlation id"))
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
    leaf_cells: u64,
    leaf_unused: u64,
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
        .prepare("SELECT name, path, pageno, pagetype, ncell, unused FROM dbstat")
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
                shape.leaf_cells += u64::from(row.get::<_, u32>(4).expect("a page's cells"));
                let unused: u32 = row.get(5).expect("a page's unused bytes");
                shape.leaf_unused += u64::from(unused);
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
            sum.leaf_cells += shape.leaf_cells;
            sum.leaf_unused += shape.leaf_unused;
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
    handling: Counts,
}

struct Take {
    scratch: Scratch,
    memory: InMemoryPorts,
    kernel: Kernel,
    records: Arc<dyn RecordStore>,
    handled: bool,
    sources: Vec<SourceId>,
    compartments: [CompartmentId; COMPARTMENTS],
    record_log: Log,
    blob_logs: Vec<Log>,
    seed: u64,
    keys: Keys,
    form: Form,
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
    fn new(root: &Path, seed: u64, keys: Keys, form: Form, turn: usize) -> Self {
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
        let records = Arc::clone(&ports.record_store);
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
            records,
            handled: false,
            sources,
            compartments,
            record_log,
            blob_logs: blob_logs.into(),
            seed,
            keys,
            form,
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

    /// For one chunk from the next source, `chunk` returns new WAL frames as `[record store frames, compartment
    /// blob frames, handling frames]`. When `self.handled` is true, the third vector contains record store frames
    /// from the commit that marks the chunk's events handled; otherwise, the vector is empty.
    fn chunk(&mut self) -> [Vec<Frame>; 3] {
        let source = self.next_source();
        for _ in 0..COMMIT_BOUND {
            let arrival = arrival(self.seed, self.pushed, self.keys, self.form);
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
        let mut handling = Vec::new();
        if self.handled {
            let mut done = Transaction::new();
            for id in &outcome.stored {
                let row = self.records.get(&Key::Event(*id)).expect("the store reads");
                let row = row.expect("the chunk's event stands");
                let version = row.version();
                let Record::Event(mut event) = row.into_record() else {
                    panic!("an event key holds an event");
                };
                event.status = EventStatus::Handled;
                done = done.put(Record::Event(event), Expect::Version(version));
            }
            self.records.commit(done).expect("the events are handled");
            handling = self.record_log.added();
            let commits = handling.iter().filter(|frame| frame.commit).count();
            assert_eq!(commits, 1, "one commit handles the chunk's events");
        }
        [records, blobs, handling]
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
        let mut handling = Vec::new();
        for _ in 0..WINDOW {
            let at = self.next_source() / PER_COMPARTMENT;
            let [record, blob, handled] = self.chunk();
            records.push(record);
            blobs[at].push(blob);
            handling.push(handled);
        }
        let dir = self.stores();
        let mut window = Window {
            stored,
            records: Counts::default(),
            blobs: Counts::default(),
            handling: Counts::default(),
        };
        let file = dir.join(RECORDS).join(tod_store_sqlite::FILE_NAME);
        let record_trees = trees(&file);
        window.records.add(&records, &record_trees);
        window.handling.add(&handling, &record_trees);
        assert_eq!(engine_frames(&file), self.record_log.next);
        let logs = self.compartments.iter().zip(&self.blob_logs);
        for ((compartment, log), chunks) in logs.zip(&blobs) {
            let file = dir.join(BLOBS).join(hex(*compartment) + ".db");
            if chunks.is_empty() && !file.exists() {
                continue;
            }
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
            records,
            compartments,
            ..
        } = self;
        drop((kernel, memory, records));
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
        ("handling", &window.handling, RECORD_PAGE),
    ] {
        if counts.total == 0 {
            continue;
        }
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
                leaf_cells,
                leaf_unused,
            } = shape;
            println!(
                "take-in {label} stored={stored} store={store} shape={tree} leaves={leaves} \
                 interior={interior} overflow={overflow} depth={depth} leaf_cells={leaf_cells} \
                 leaf_unused={leaf_unused}"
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
    let form = match var("TOD_TAKE_IN_FORM", "bundle").as_str() {
        "bundle" => Form::Bundle,
        "bound" => Form::Bound,
        other => panic!("TOD_TAKE_IN_FORM is bundle or bound: {other}"),
    };
    let label = format!(
        "keys={} seed={seed} sources={turn} form={}",
        if keys == Keys::Rising {
            "rising"
        } else {
            "random"
        },
        if form == Form::Bound {
            "bound"
        } else {
            "bundle"
        }
    );
    let mut take = Take::new(Path::new(&root), seed, keys, form, turn);
    take.handled = var("TOD_TAKE_IN_HANDLED", "0") == "1";
    let label = format!("{label} handled={}", u8::from(take.handled));
    println!();
    for stored in windows {
        take.fill_to(stored);
        print(&label, &take.window());
    }
    let (chunks, whole) = (take.chunks, take.whole_logs);
    println!("take-in {label} end chunks={chunks} log_lengths_equal_to_the_count={whole}");
    take.remove();
}

fn both(counts: &Counts, tree: &str) -> u64 {
    counts.of(tree, "leaf") + counts.of(tree, "interior")
}

fn row(window: &Window) -> [u64; 6] {
    [
        both(&window.records, "record"),
        both(&window.records, "record_delivery"),
        both(&window.records, "record_pending_source"),
        both(&window.blobs, "blob"),
        both(&window.blobs, "sqlite_autoindex_blob_1"),
        window.blobs.of("blob", "overflow"),
    ]
}

#[test]
fn the_commit_that_puts_a_chunk_s_events_back_as_handled_writes_their_pages_of_the_delivery_index()
{
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let mut take = Take::new(root, 0, Keys::Random, Form::Bundle, SOURCES);
    take.handled = true;
    let trees = ["record", "record_delivery", "record_pending_source"];
    let rows = [1_920, 19_200].map(|stored| {
        take.fill_to(stored);
        let window = take.window();
        let handling = trees.map(|tree| both(&window.handling, tree));
        assert_eq!(window.handling.total, handling.iter().sum::<u64>());
        (trees.map(|tree| both(&window.records, tree)), handling)
    });
    take.remove();
    assert_eq!(
        rows[0],
        ([235, 281, 32], [128, 229, 32]),
        "the take-in and the handling behind 1,920 events"
    );
    assert_eq!(
        rows[1],
        ([235, 910, 32], [128, 731, 32]),
        "the take-in and the handling behind 19,200 events"
    );
}

#[test]
fn a_window_of_chunks_writes_more_index_pages_behind_ten_times_the_events_where_the_index_s_keys_are_random()
 {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let rows = |keys| {
        let mut take = Take::new(root, 0, keys, Form::Bundle, SOURCES);
        let rows = [1_920, 19_200].map(|stored| {
            take.fill_to(stored);
            let window = take.window();
            let (records, blobs) = (&window.records, &window.blobs);
            assert!(records.of("meta", "leaf") <= WINDOW as u64);
            assert_eq!(records.of("sqlite_schema", "leaf"), WINDOW as u64);
            assert_eq!(blobs.of("sqlite_schema", "leaf"), WINDOW as u64);
            let counted: u64 = row(&window).iter().sum();
            let rest = records.of("meta", "leaf") + 2 * WINDOW as u64;
            assert_eq!(records.total + blobs.total, counted + rest);
            row(&window)
        });
        take.remove();
        rows
    };
    let (rising, random) = (rows(Keys::Rising), rows(Keys::Random));
    assert_eq!(
        rising,
        [
            [243, 151, 141, 793, 1_295, 322],
            [254, 161, 146, 776, 2_066, 335]
        ],
        "delivery keys that rise, behind 1,920 and 19,200 events"
    );
    assert_eq!(
        random,
        [
            [243, 286, 141, 793, 1_295, 322],
            [254, 924, 146, 776, 2_066, 335]
        ],
        "random delivery keys, behind 1,920 and 19,200 events"
    );
    let [few, many] = rising;
    let level = |tree: usize| many[tree] * 10 <= few[tree] * 11;
    assert!(
        [0, 1, 2, 3].into_iter().all(level),
        "under keys that rise each tree but the hash index writes at most a tenth more pages"
    );
    assert!(
        random[1][1] > 3 * random[0][1],
        "under random keys the delivery index writes more than three times the pages"
    );
    assert!(
        many[4] * 2 > few[4] * 3,
        "the hash index, whose key is the payload's hash, writes more than half as many pages again"
    );
}
