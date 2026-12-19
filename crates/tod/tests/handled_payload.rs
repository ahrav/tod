//! The cases measure payload reads and engine work for a single-event step across both on-disk stores.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use rusqlite::Connection;
use tod::stores::{self, BLOBS, RECORDS, Scratch};
use tod_blob_fs::FsBlobStore;
use tod_core::port_error::PortError;
use tod_core::ports::blob_store::{BlobStore, BoundedBlob};
use tod_core::ports::clock::Clock;
use tod_core::ports::intake::{Arrival, COMMIT_BOUND};
use tod_core::ports::record_store::{
    CommitError, DueIndex, Expect, IndexEntry, PageLimit, PendingSummary, Record, RecordKind,
    RecordStore, Transaction, Versioned,
};
use tod_core::ports::wiring::{InMemoryPorts, Ports};
use tod_core::records::{
    Authority, Budget, CancelRule, CompartmentId, ContentHash, CorrelationId, Cost, DeliveryId,
    DeliveryKey, EventId, EventKind, EventStatus, Key, Scope, ScopeId, SourceCursor, SourceId,
    TaskId, Timestamp, Trigger, WaitState, WorkerId,
};
use tod_core::verbs::{Lease, SettleOutcome, Settlement, Step, StepEnd, WaitRequest};
use tod_kernel::{Kernel, KernelError};
use tod_store_sqlite::{HostClock, SqliteStore};

const ORIGIN: u64 = 1_800_000_000_000;
const STALE_AFTER_MS: u64 = 60_000;
const WAIT_MS: u64 = 86_400_000;
/// Each step in a row handles one event with a unique payload.
const STEPS: usize = 24;

struct Ticking(AtomicU64);

impl Clock for Ticking {
    fn now(&self) -> Timestamp {
        Timestamp::from_millis(self.0.fetch_add(1, Ordering::Relaxed))
    }
}

/// `conflicts` counts the remaining commit conflicts `Calls` will inject.
#[derive(Default)]
struct Meter {
    gets: AtomicU64,
    bounded: AtomicU64,
    handed: AtomicU64,
    blob_steps: AtomicU64,
    blob_nanos: AtomicU64,
    record_calls: AtomicU64,
    record_steps: AtomicU64,
    conflicts: AtomicU64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Counts {
    gets: u64,
    bounded: u64,
    handed: u64,
    blob_steps: u64,
    blob_nanos: u64,
    record_calls: u64,
    record_steps: u64,
}

impl Meter {
    fn take(&self) -> Counts {
        let read = |count: &AtomicU64| count.swap(0, Ordering::Relaxed);
        Counts {
            gets: read(&self.gets),
            bounded: read(&self.bounded),
            handed: read(&self.handed),
            blob_steps: read(&self.blob_steps),
            blob_nanos: read(&self.blob_nanos),
            record_calls: read(&self.record_calls),
            record_steps: read(&self.record_steps),
        }
    }
}

struct Reads {
    inner: FsBlobStore,
    meter: Arc<Meter>,
}

impl BlobStore for Reads {
    fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
        self.inner.put(compartment, bytes)
    }
    fn put_batch(
        &self,
        compartment: CompartmentId,
        payloads: &[&[u8]],
    ) -> Result<Vec<ContentHash>, PortError> {
        self.inner.put_batch(compartment, payloads)
    }
    fn get(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
    ) -> Result<Option<Vec<u8>>, PortError> {
        self.meter.gets.fetch_add(1, Ordering::Relaxed);
        let began = Instant::now();
        let read = self.inner.get(compartment, hash);
        let nanos = began.elapsed().as_nanos() as u64;
        self.meter.blob_nanos.fetch_add(nanos, Ordering::Relaxed);
        if let Ok(Some(bytes)) = &read {
            let len = bytes.len() as u64;
            self.meter.handed.fetch_add(len, Ordering::Relaxed);
        }
        read
    }
    fn get_within(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
        bound: u64,
    ) -> Result<BoundedBlob, PortError> {
        self.meter.bounded.fetch_add(1, Ordering::Relaxed);
        let began = Instant::now();
        let read = self.inner.get_within(compartment, hash, bound);
        let nanos = began.elapsed().as_nanos() as u64;
        self.meter.blob_nanos.fetch_add(nanos, Ordering::Relaxed);
        if let Ok(BoundedBlob::Within(bytes)) = &read {
            let len = bytes.len() as u64;
            self.meter.handed.fetch_add(len, Ordering::Relaxed);
        }
        read
    }
}

struct Watched {
    inner: Arc<dyn BlobStore>,
    absent: bool,
    reads: AtomicU64,
}

impl BlobStore for Watched {
    fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
        self.inner.put(compartment, bytes)
    }
    fn get(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
    ) -> Result<Option<Vec<u8>>, PortError> {
        self.reads.fetch_add(1, Ordering::Relaxed);
        if self.absent {
            return Ok(None);
        }
        self.inner.get(compartment, hash)
    }
    fn get_within(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
        bound: u64,
    ) -> Result<BoundedBlob, PortError> {
        self.reads.fetch_add(1, Ordering::Relaxed);
        if self.absent {
            return Ok(BoundedBlob::Absent);
        }
        self.inner.get_within(compartment, hash, bound)
    }
}

struct Calls {
    inner: SqliteStore,
    meter: Arc<Meter>,
    key: Key,
}

type Row = Result<Option<Versioned>, PortError>;
type Page = Result<Vec<Versioned>, PortError>;

impl Calls {
    fn call(&self) -> &SqliteStore {
        self.meter.record_calls.fetch_add(1, Ordering::Relaxed);
        &self.inner
    }
}

impl RecordStore for Calls {
    fn max_version(&self) -> u64 {
        self.inner.max_version()
    }
    fn now(&self) -> Result<Timestamp, PortError> {
        self.call().now()
    }
    fn get(&self, key: &Key) -> Row {
        self.call().get(key)
    }
    fn scan(&self, kind: RecordKind) -> Page {
        self.call().scan(kind)
    }
    fn event_by_delivery(&self, delivery: &DeliveryId) -> Row {
        self.call().event_by_delivery(delivery)
    }
    fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
        self.call().pending_event_summary(source)
    }
    fn pending_events_by_correlation(
        &self,
        correlation: CorrelationId,
        after: Option<EventId>,
        limit: PageLimit,
    ) -> Page {
        self.call()
            .pending_events_by_correlation(correlation, after, limit)
    }
    fn open_waits_of_task(
        &self,
        task: TaskId,
        after: Option<CorrelationId>,
        limit: PageLimit,
    ) -> Page {
        self.call().open_waits_of_task(task, after, limit)
    }
    fn records_with(&self, entry: &IndexEntry, after: Option<&Key>, limit: PageLimit) -> Page {
        self.call().records_with(entry, after, limit)
    }
    fn records_due(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        limit: PageLimit,
    ) -> Page {
        self.call().records_due(index, through, after, limit)
    }
    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        let left = &self.meter.conflicts;
        if left.load(Ordering::Relaxed) > 0 {
            left.fetch_sub(1, Ordering::Relaxed);
            self.meter.record_calls.fetch_add(1, Ordering::Relaxed);
            return Err(CommitError::Conflict(self.key.clone()));
        }
        self.call().commit(transaction)
    }
}

fn io() -> [u64; 3] {
    let text = std::fs::read_to_string("/proc/thread-self/io").expect("the thread's counts read");
    ["rchar:", "syscr:", "read_bytes:"].map(|name| {
        let value = text.lines().find_map(|line| line.strip_prefix(name));
        let value = value.and_then(|value| value.trim().parse().ok());
        value.expect("a count under its name")
    })
}

fn hex(compartment: CompartmentId) -> String {
    let bytes = compartment.scope().to_bytes();
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn payload(size: usize, n: usize) -> Vec<u8> {
    let mut bytes = vec![0x5a_u8; size];
    for (byte, digit) in bytes.iter_mut().zip((n as u64).to_le_bytes()) {
        *byte = digit;
    }
    bytes
}

fn host_clock() -> HostClock {
    Arc::new(|| Timestamp::from_millis(ORIGIN))
}

fn scope(ports: &Ports) -> (SourceId, CompartmentId) {
    let source = SourceId::new("handled").expect("a source id");
    let at = ports.record_store.now().expect("the store's clock");
    let draw = ports.entropy.next_u128();
    let id = ScopeId::mint(ports.clock.now(), draw).expect("a scope id");
    let compartment = CompartmentId::of(id);
    let authority = Authority::empty().with_read(compartment);
    let budget = Budget::capped_at(Cost::from_billionths(1));
    let scope = Scope::new(id, authority, budget, compartment, at);
    let cursor = SourceCursor::new(source.clone(), STALE_AFTER_MS, id, compartment, at);
    let put = Transaction::new()
        .put(Record::Scope(scope), Expect::Absent)
        .put(Record::SourceCursor(cursor), Expect::Absent);
    ports
        .record_store
        .commit(put)
        .expect("the scope and the cursor land");
    (source, compartment)
}

fn worker(ports: &Ports) -> WorkerId {
    let draw = ports.entropy.next_u128();
    WorkerId::mint(ports.clock.now(), draw).expect("a worker id")
}

fn wait(ports: &Ports, lease: &Lease, draw: u128) -> (CorrelationId, WaitRequest) {
    let id = CorrelationId::mint(ports.clock.now(), draw).expect("a correlation id");
    let deadline = Timestamp::from_millis(lease.expires_at.as_millis() + WAIT_MS);
    let rule = CancelRule::WithTask;
    let request = WaitRequest::new(id, Trigger::CompletionEvent, deadline, rule);
    (id, request)
}

fn push(memory: &InMemoryPorts, source: &SourceId, size: usize, count: usize) {
    let kind = EventKind::new("handled.item").expect("a valid label");
    for n in 0..count {
        let key = DeliveryKey::new(&format!("item-{n}")).expect("a valid key");
        let arrival = Arrival::new(key, kind.clone(), Vec::new(), payload(size, n));
        memory.intake().push(source, arrival);
    }
}

struct World {
    scratch: Scratch,
    dir: PathBuf,
    memory: InMemoryPorts,
    source: SourceId,
    compartment: CompartmentId,
    size: usize,
    work: Vec<(TaskId, EventId)>,
}

impl World {
    fn filled(root: &Path, size: usize, count: usize) -> Self {
        let scratch = Scratch::new(root, "handled-payload").expect("a new scratch directory");
        let dir = scratch.path().join("stores");
        let made = stores::create_on(&dir, host_clock()).expect("the two stores");
        let memory = InMemoryPorts::new(27);
        let mut ports = memory.ports();
        ports.record_store = Arc::new(made.records);
        ports.blob_store = Arc::new(made.blobs);
        ports.clock = Arc::new(Ticking(AtomicU64::new(ORIGIN)));
        let (source, compartment) = scope(&ports);
        let kernel = Kernel::new(ports.clone(), worker(&ports));
        push(&memory, &source, size, count);
        let taken = kernel.intake(&source, count).expect("the take-in");
        assert_eq!(taken.stored.len(), count, "each delivery is stored");
        let bind = |&event: &EventId| {
            let task = kernel.bind(event).expect("the bind");
            (task.expect("a task for the event"), event)
        };
        let work = taken.stored.iter().map(bind).collect();
        drop(kernel);
        drop(ports);
        Self {
            scratch,
            dir,
            memory,
            source,
            compartment,
            size,
            work,
        }
    }

    fn blob_files(&self) -> Vec<PathBuf> {
        let entries = std::fs::read_dir(self.dir.join(BLOBS)).expect("the blob store's directory");
        let paths = entries.map(|entry| entry.expect("an entry").path());
        paths.filter(|path| path.is_file()).collect()
    }

    /// `dd` with `iflag=nocache` and `count=0` advises the system to drop the file's cached pages.
    fn drop_cached_pages(&self) {
        for path in self.blob_files() {
            let file = std::fs::File::open(&path).expect("a blob file opens");
            file.sync_all().expect("a blob file syncs");
            let dd = Command::new("dd")
                .arg(format!("if={}", path.display()))
                .args(["iflag=nocache", "count=0", "status=none"])
                .status();
            assert!(dd.expect("dd runs").success(), "dd advised the drop");
        }
    }

    fn read_whole(&self) {
        for path in self.blob_files() {
            std::fs::read(&path).expect("a blob file reads");
        }
    }

    fn counted(path: &Path, meter: &Arc<Meter>, blob: bool) -> Connection {
        let mut connection = Connection::open(path).expect("a store's file opens");
        let meter = Arc::clone(meter);
        let count = move || {
            let steps = if blob {
                &meter.blob_steps
            } else {
                &meter.record_steps
            };
            steps.fetch_add(1, Ordering::Relaxed);
            false
        };
        connection
            .progress_handler(1, Some(count))
            .expect("install the progress handler");
        connection
    }

    fn opened(&self, cold: bool, memory: &InMemoryPorts) -> (Arc<Meter>, Ports) {
        let meter = Arc::new(Meter::default());
        let blobs = FsBlobStore::open(&self.dir.join(BLOBS)).expect("the blob store opens");
        let file = self.dir.join(BLOBS).join(hex(self.compartment) + ".db");
        let own = Self::counted(&file, &meter, true);
        blobs
            .adopt(self.compartment, own)
            .expect("the adopted connection");
        let file = self.dir.join(RECORDS).join(tod_store_sqlite::FILE_NAME);
        let own = Self::counted(&file, &meter, false);
        let records = SqliteStore::from_connection(own, host_clock()).expect("the record store");
        if cold {
            self.drop_cached_pages();
        } else {
            self.read_whole();
        }
        let mut ports = memory.ports();
        ports.record_store = Arc::new(Calls {
            inner: records,
            meter: Arc::clone(&meter),
            key: Key::Task(self.work[0].0),
        });
        ports.blob_store = Arc::new(Reads {
            inner: blobs,
            meter: Arc::clone(&meter),
        });
        ports.clock = Arc::new(Ticking(AtomicU64::new(ORIGIN + 1_000_000)));
        (meter, ports)
    }

    fn stepped(&self, cold: bool, conflicts: u64) -> Vec<(Result<(), KernelError>, Sample)> {
        let memory = InMemoryPorts::new(28);
        let (meter, ports) = self.opened(cold, &memory);
        let kernel = Kernel::new(ports.clone(), worker(&ports));
        let mut rows = Vec::new();
        for (n, &(task, event)) in self.work.iter().enumerate() {
            let lease = kernel.claim(task).expect("the claim");
            let (_, request) = wait(&ports, &lease, n as u128);
            let step = Step::new(vec![event], vec![request], Vec::new(), StepEnd::Park);
            meter.take();
            meter.conflicts.store(conflicts, Ordering::Relaxed);
            let (before, began) = (io(), Instant::now());
            let answer = kernel.commit_step(&lease, step);
            let micros = began.elapsed().as_micros() as u64;
            let after = io();
            let read = [0, 1, 2].map(|at| after[at] - before[at]);
            let counts = meter.take();
            rows.push((
                answer,
                Sample {
                    counts,
                    read,
                    micros,
                },
            ));
        }
        rows
    }

    fn repeated(&self, cold: bool, chunks: usize) -> Vec<(Result<(), KernelError>, Sample)> {
        let (meter, ports) = self.opened(cold, &self.memory);
        let kernel = Kernel::new(ports.clone(), worker(&ports));
        let count = self.work.len();
        let mut rows = Vec::new();
        for _ in 0..chunks {
            push(&self.memory, &self.source, self.size, count);
            meter.take();
            let (before, began) = (io(), Instant::now());
            let taken = kernel.intake(&self.source, count);
            let micros = began.elapsed().as_micros() as u64;
            let after = io();
            let read = [0, 1, 2].map(|at| after[at] - before[at]);
            let counts = meter.take();
            let answer = taken.map(|taken| {
                let found = (taken.stored.len(), taken.duplicates);
                assert_eq!(found, (0, count), "each arrival repeats a stored delivery");
            });
            rows.push((
                answer,
                Sample {
                    counts,
                    read,
                    micros,
                },
            ));
        }
        rows
    }

    fn remove(self) {
        let run = self.scratch.path().to_path_buf();
        self.scratch
            .remove_stores(&run.join("stores"), &[self.compartment])
            .expect("the stores' files are removed by name");
        self.scratch
            .remove(&[], &[run])
            .expect("the run's directory is removed");
    }
}

#[derive(Debug, Clone, Copy)]
struct Sample {
    counts: Counts,
    read: [u64; 3],
    micros: u64,
}

impl Sample {
    fn fields(&self) -> [u64; 11] {
        let Counts {
            gets,
            bounded,
            handed,
            blob_steps,
            blob_nanos,
            record_calls,
            record_steps,
        } = self.counts;
        let [rchar, syscr, read_bytes] = self.read;
        [
            gets,
            bounded,
            handed,
            blob_steps,
            blob_nanos,
            record_calls,
            record_steps,
            rchar,
            syscr,
            read_bytes,
            self.micros,
        ]
    }
}

const FIELDS: [&str; 11] = [
    "gets",
    "bounded",
    "handed",
    "blob_steps",
    "blob_nanos",
    "record_calls",
    "record_steps",
    "rchar",
    "syscr",
    "read_bytes",
    "micros",
];

fn line(values: [u64; 11]) -> String {
    let named = FIELDS.iter().zip(values);
    let words: Vec<String> = named
        .map(|(name, value)| format!("{name}={value}"))
        .collect();
    words.join(" ")
}

fn print(label: &str, rows: &[(Result<(), KernelError>, Sample)]) {
    let ok = rows.iter().filter(|(answer, _)| answer.is_ok()).count();
    let refused: Vec<String> = rows
        .iter()
        .filter_map(|(answer, _)| answer.as_ref().err())
        .map(|error| format!("{error:?}"))
        .collect();
    let column = |at: usize| -> Vec<u64> {
        let mut values: Vec<u64> = rows.iter().map(|(_, sample)| sample.fields()[at]).collect();
        values.sort_unstable();
        values
    };
    let columns: Vec<Vec<u64>> = (0..FIELDS.len()).map(column).collect();
    let pick = |at: usize| -> [u64; 11] { std::array::from_fn(|field| columns[field][at]) };
    let mut fetched: Vec<u64> = rows
        .iter()
        .filter(|(_, sample)| sample.read[2] > 0)
        .map(|(_, sample)| sample.micros)
        .collect();
    fetched.sort_unstable();
    let middle = fetched.get(fetched.len() / 2).copied().unwrap_or(0);
    println!(
        "handled {label} steps={} ok={ok} {refused:?} fetched_steps={} fetched_median_micros={middle}",
        rows.len(),
        fetched.len()
    );
    println!("handled {label} first  {}", line(rows[0].1.fields()));
    println!("handled {label} least  {}", line(pick(0)));
    println!("handled {label} median {}", line(pick(rows.len() / 2)));
    println!("handled {label} most   {}", line(pick(rows.len() - 1)));
}

fn status(ports: &Ports, event: EventId) -> EventStatus {
    let row = ports.record_store.get(&Key::Event(event));
    let row = row.expect("the store reads").expect("the event stands");
    let Record::Event(event) = row.record() else {
        panic!("another record under an event's key");
    };
    event.status
}

type Place = (&'static str, Result<(), KernelError>, EventStatus, u64);

fn places(absent: bool) -> Vec<Place> {
    let memory = InMemoryPorts::new(29);
    let mut ports = memory.ports();
    let blobs = Arc::new(Watched {
        inner: Arc::clone(&ports.blob_store),
        absent,
        reads: AtomicU64::new(0),
    });
    ports.blob_store = blobs.clone();
    let reads = || blobs.reads.swap(0, Ordering::Relaxed);
    ports.clock = Arc::new(Ticking(AtomicU64::new(ORIGIN)));
    let (source, _) = scope(&ports);
    let kernel = Kernel::new(ports.clone(), worker(&ports));
    let kind = EventKind::new("handled.item").expect("a valid label");
    let take = |name: &str, completes: Option<CorrelationId>| {
        let key = DeliveryKey::new(name).expect("a valid key");
        let arrival = Arrival::new(key, kind.clone(), Vec::new(), name.as_bytes().to_vec());
        let arrival = match completes {
            Some(id) => arrival.with_correlation_id(id),
            None => arrival,
        };
        memory.intake().push(&source, arrival);
        let taken = kernel.intake(&source, 1).expect("the take-in");
        taken.stored[0]
    };
    let claimed = |name: &str| {
        let event = take(name, None);
        let task = kernel.bind(event).expect("the bind");
        let task = task.expect("a task for the event");
        (kernel.claim(task).expect("the claim"), event)
    };
    let continuing = |request| Step::new(Vec::new(), vec![request], Vec::new(), StepEnd::Continue);

    let (lease, listed) = claimed("listed");
    let (_, request) = wait(&ports, &lease, 1);
    let step = Step::new(vec![listed], vec![request], Vec::new(), StepEnd::Park);
    reads();
    let first = (kernel.commit_step(&lease, step), reads());

    let (lease, _) = claimed("owner-of-the-settled-wait");
    let (id, request) = wait(&ports, &lease, 2);
    let stored = kernel.commit_step(&lease, continuing(request));
    stored.expect("the wait is stored open");
    let settled = take("settled", Some(id));
    reads();
    let second = kernel.settle_wait(id, Settlement::Completion(settled));
    let second = second.map(|outcome| assert_eq!(outcome, SettleOutcome::Settled));
    let second = (second, reads());

    let (lease, _) = claimed("owner-of-the-born-wait");
    let (id, request) = wait(&ports, &lease, 3);
    let born = take("born", Some(id));
    reads();
    let third = (kernel.commit_step(&lease, continuing(request)), reads());

    let (lease, _) = claimed("owner-of-the-registered-wait");
    let (id, request) = wait(&ports, &lease, 4);
    let registered = take("registered", Some(id));
    reads();
    let fourth = kernel.register_wait(&lease, request);
    let fourth = fourth.map(|state| assert_eq!(state, WaitState::Completed));
    let fourth = (fourth, reads());

    let (lease, _) = claimed("owner-of-the-listed-completion");
    let (id, request) = wait(&ports, &lease, 5);
    let both = take("both", Some(id));
    let step = Step::new(vec![both], vec![request], Vec::new(), StepEnd::Continue);
    reads();
    let fifth = (kernel.commit_step(&lease, step), reads());

    let row = |name, (answer, reads): (Result<(), KernelError>, u64), event| -> Place {
        (name, answer, status(&ports, event), reads)
    };
    vec![
        row("a parking step lists the event as handled", first, listed),
        row(
            "a host settles an open wait with the event",
            second,
            settled,
        ),
        row(
            "a continuing step stores a wait that the pending event completes, and lists no event",
            third,
            born,
        ),
        row(
            "a registration stores a wait that the pending event completes",
            fourth,
            registered,
        ),
        row(
            "a continuing step stores a wait and lists the pending event that completes it",
            fifth,
            both,
        ),
    ]
}

#[test]
fn a_step_that_handles_an_event_calls_no_read_of_the_blob_store() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"));
    for size in [1, 16_000] {
        for conflicts in [0, 1] {
            let world = World::filled(root, size, STEPS);
            let rows = world.stepped(false, conflicts);
            world.remove();
            for (answer, sample) in rows {
                assert_eq!(answer, Ok(()), "{size} bytes, {conflicts} conflicts");
                let Counts {
                    gets,
                    bounded,
                    handed,
                    blob_steps,
                    ..
                } = sample.counts;
                assert_eq!([gets, bounded, handed, blob_steps], [0; 4], "{size} bytes");
            }
        }
    }
}

#[test]
fn an_event_is_stored_handled_at_three_places_while_the_blob_store_answers_its_payload_absent() {
    for (place, answer, status, _) in places(true) {
        assert_eq!(answer, Ok(()), "{place}");
        assert_eq!(status, EventStatus::Handled, "{place}");
    }
    for (place, answer, status, reads) in places(false) {
        assert_eq!(answer, Ok(()), "{place}");
        assert_eq!((status, reads), (EventStatus::Handled, 0), "{place}");
    }
}

#[test]
#[ignore = "prints a tree's counts and times; set TOD_HANDLED_ROOT to a directory on the stores' volume"]
fn a_table_of_the_reads_of_a_step_that_handles_one_event() {
    let root = std::env::var_os("TOD_HANDLED_ROOT")
        .map_or_else(|| PathBuf::from(env!("CARGO_TARGET_TMPDIR")), PathBuf::from);
    println!();
    for absent in [true, false] {
        for (place, answer, status, reads) in places(absent) {
            let payload = if absent { "absent" } else { "stored" };
            println!(
                "handled place payload={payload} \"{place}\": {answer:?}, the event {status:?}, blob reads {reads}"
            );
        }
    }
    let rows = [
        ("warm", false, 0),
        ("cold", true, 0),
        ("warm", false, 1),
        ("warm", false, 7),
    ];
    for size in [1, 16_000, 1_048_576] {
        let hash = |n: usize| {
            let bytes = payload(size, n);
            let began = Instant::now();
            std::hint::black_box(ContentHash::of(&bytes));
            began.elapsed().as_nanos()
        };
        let mut hashed: Vec<u128> = (0..STEPS).map(hash).collect();
        hashed.sort_unstable();
        println!(
            "handled size={size} hash median_nanos={}",
            hashed[STEPS / 2]
        );
        for (cache, cold, conflicts) in rows {
            let world = World::filled(&root, size, STEPS);
            let stepped = world.stepped(cold, conflicts);
            world.remove();
            let label = format!("size={size} cache={cache} conflicts={conflicts}");
            print(&label, &stepped);
        }
        for (cache, cold) in [("warm", false), ("cold", true)] {
            let world = World::filled(&root, size, COMMIT_BOUND);
            let chunks = world.repeated(cold, 8);
            world.remove();
            let label = format!("repeats={COMMIT_BOUND} size={size} cache={cache}");
            print(&label, &chunks);
        }
    }
}

#[test]
fn a_chunk_of_repeats_calls_no_read_of_the_blob_store() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"));
    for size in [1, 16_000] {
        let world = World::filled(root, size, COMMIT_BOUND);
        let chunks = world.repeated(false, 2);
        world.remove();
        for (answer, sample) in chunks {
            assert_eq!(answer, Ok(()), "{size} bytes");
            let Counts {
                gets,
                bounded,
                handed,
                blob_steps,
                ..
            } = sample.counts;
            assert_eq!([gets, bounded, handed, blob_steps], [0; 4], "{size} bytes");
        }
    }
}
