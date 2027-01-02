use std::ffi::OsString;
use std::fs::{self, DirBuilder};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::{Command as Process, Output};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use tod::cli::Command;
use tod::operator::{self, Exit, Header};
use tod::stores;
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::{BlobStore, InMemoryBlobStore};
use tod_core::ports::clock::{Clock, InMemoryClock};
use tod_core::ports::compute::InMemoryCompute;
use tod_core::ports::destination::{Destination, InMemoryDestination};
use tod_core::ports::entropy::{Entropy, InMemoryEntropy};
use tod_core::ports::intake::{Batch, InMemoryIntake, Intake};
use tod_core::ports::model_access::InMemoryModelAccess;
use tod_core::ports::record_store::{
    CommitError, DueIndex, Expect, InMemoryRecordStore, IndexEntry, PageLimit, PendingSummary,
    Record, RecordKind, RecordStore, Transaction, Versioned,
};
use tod_core::ports::sandbox::InMemorySandbox;
use tod_core::ports::wiring::Ports;
use tod_core::records::{
    Alert, Authority, Budget, CancelRule, CompartmentId, ContentHash, CorrelationId, Cost,
    DeliveryId, DeliveryKey, DestinationId, EffectKind, Event, EventId, EventKind, FencingToken,
    IntakeFailure, Key, Note, Operation, OperationId, Position, Receipt, Scope, ScopeId, Serves,
    SourceCursor, SourceId, Task, TaskId, TaskState, Timestamp, Trigger, Wait, WaitState, WorkerId,
};
use tod_kernel::{Kernel, KernelError};

fn seed() -> u64 {
    match std::env::var("TOD_SEED") {
        Err(std::env::VarError::NotPresent) => 0,
        Ok(text) if !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()) => text
            .parse()
            .expect("TOD_SEED is a decimal unsigned 64-bit value"),
        other => panic!("TOD_SEED is no decimal unsigned 64-bit value: {other:?}"),
    }
}

struct Stream(u64);

impl Stream {
    fn new(label: &str) -> Self {
        let label = label.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
        });
        Self(seed() ^ label)
    }

    fn draw(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^ (mixed >> 31)
    }

    fn between(&mut self, low: u64, high: u64) -> u64 {
        low + self.draw() % (high - low + 1)
    }

    fn index(&mut self, len: usize) -> usize {
        usize::try_from(self.draw() % len as u64).expect("an index fits usize")
    }
}

type Hook = Box<dyn FnOnce() + Send>;

/// The read faults a `NoScan` handle holds: the count of calls to pass before a `get`, or a read of
/// `IndexEntry::Source`, answers `Unavailable`, and the count of faults that fired.
#[derive(Default)]
struct Faults {
    gets: Option<usize>,
    sources: Option<usize>,
    fired: usize,
    /// The next commit applies and then answers `Unavailable`.
    lose_reply: bool,
    /// `attempts` counts each `commit` call, applied or refused.
    attempts: usize,
    /// `reads` counts each read call, answered or failed, and `read_at_attempt` holds the count at the latest
    /// `commit` call.
    reads: usize,
    read_at_attempt: usize,
}

/// `true` where the armed count has run out, which disarms it; each passed call lowers it by one.
fn due(armed: &mut Option<usize>) -> bool {
    match armed {
        Some(0) => {
            *armed = None;
            true
        }
        Some(left) => {
            *left -= 1;
            false
        }
        None => false,
    }
}

/// `NoScan` runs each hook once, before the next corresponding `commit` or `get`, and can inject `get` failures
/// or simulate a lost `commit` reply.
struct NoScan(
    InMemoryRecordStore,
    std::sync::Mutex<Option<Hook>>,
    std::sync::Mutex<Option<Hook>>,
    std::sync::Mutex<Faults>,
    u64,
);

impl NoScan {
    fn over(handle: InMemoryRecordStore) -> Self {
        let bound = handle.max_version();
        Self::with_max_version(handle, bound)
    }

    fn with_max_version(handle: InMemoryRecordStore, bound: u64) -> Self {
        Self(
            handle,
            std::sync::Mutex::new(None),
            std::sync::Mutex::new(None),
            std::sync::Mutex::new(Faults::default()),
            bound,
        )
    }

    fn fail_get_after(&self, passed: usize) {
        self.3.lock().unwrap().gets = Some(passed);
    }

    fn fail_source_read_after(&self, passed: usize) {
        self.3.lock().unwrap().sources = Some(passed);
    }

    fn faults_fired(&self) -> usize {
        self.3.lock().unwrap().fired
    }

    fn lose_next_reply(&self) {
        self.3.lock().unwrap().lose_reply = true;
    }

    fn commit_attempts(&self) -> usize {
        self.3.lock().unwrap().attempts
    }

    /// Every `commit` call, applied or refused, starts this count of read calls at zero again.
    fn reads_behind_attempt(&self) -> usize {
        let faults = self.3.lock().unwrap();
        faults.reads - faults.read_at_attempt
    }

    fn read(&self) -> &InMemoryRecordStore {
        self.3.lock().unwrap().reads += 1;
        &self.0
    }

    fn fault(&self, pick: fn(&mut Faults) -> &mut Option<usize>) -> Result<(), PortError> {
        let mut faults = self.3.lock().unwrap();
        if due(pick(&mut faults)) {
            faults.fired += 1;
            return Err(PortError::new(PortErrorKind::Unavailable, "an armed fault"));
        }
        Ok(())
    }

    fn before_commit(&self, hook: impl FnOnce() + Send + 'static) {
        *self.1.lock().unwrap() = Some(Box::new(hook));
    }

    fn before_get(&self, hook: impl FnOnce() + Send + 'static) {
        *self.2.lock().unwrap() = Some(Box::new(hook));
    }
}

impl RecordStore for NoScan {
    fn max_version(&self) -> u64 {
        self.4
    }

    fn now(&self) -> Result<Timestamp, PortError> {
        self.read().now()
    }

    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
        let inner = self.read();
        let hook = self.2.lock().unwrap().take();
        if let Some(hook) = hook {
            hook();
        }
        self.fault(|faults| &mut faults.gets)?;
        inner.get(key)
    }

    fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
        panic!("a command scans the {kind:?} records")
    }

    fn event_by_delivery(&self, delivery: &DeliveryId) -> Result<Option<Versioned>, PortError> {
        self.read().event_by_delivery(delivery)
    }

    fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
        self.read().pending_event_summary(source)
    }

    fn pending_events_by_correlation(
        &self,
        correlation: CorrelationId,
        after: Option<EventId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.read()
            .pending_events_by_correlation(correlation, after, limit)
    }

    fn open_waits_of_task(
        &self,
        task: TaskId,
        after: Option<CorrelationId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.read().open_waits_of_task(task, after, limit)
    }

    fn records_with(
        &self,
        entry: &IndexEntry,
        after: Option<&Key>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        let inner = self.read();
        if *entry == IndexEntry::Source {
            self.fault(|faults| &mut faults.sources)?;
        }
        inner.records_with(entry, after, limit)
    }

    fn records_due(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.read().records_due(index, through, after, limit)
    }

    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        {
            let mut faults = self.3.lock().unwrap();
            faults.attempts += 1;
            faults.read_at_attempt = faults.reads;
        }
        let hook = self.1.lock().unwrap().take();
        if let Some(hook) = hook {
            hook();
        }
        let lose = std::mem::take(&mut self.3.lock().unwrap().lose_reply);
        let answer = self.0.commit(transaction);
        if lose && answer.is_ok() {
            return Err(CommitError::Unavailable);
        }
        answer
    }
}

struct Counted<T> {
    inner: T,
    calls: AtomicUsize,
}

impl<T> Counted<T> {
    fn new(inner: T) -> Arc<Self> {
        let calls = AtomicUsize::new(0);
        Arc::new(Self { inner, calls })
    }

    fn count(&self) -> &T {
        self.calls.fetch_add(1, Ordering::SeqCst);
        &self.inner
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl Clock for Counted<InMemoryClock> {
    fn now(&self) -> Timestamp {
        self.count().now()
    }
}

impl Entropy for Counted<InMemoryEntropy> {
    fn next_u128(&self) -> u128 {
        self.count().next_u128()
    }
}

impl Intake for Counted<InMemoryIntake> {
    fn read(&self, source: &SourceId, after: Position, max: usize) -> Result<Batch, PortError> {
        self.count().read(source, after, max)
    }

    fn ack(&self, source: &SourceId, through: Position) -> Result<(), PortError> {
        self.count().ack(source, through)
    }

    fn last(&self, source: &SourceId) -> Result<Position, PortError> {
        self.count().last(source)
    }
}

impl Destination for Counted<InMemoryDestination> {
    fn deliver(&self, operation: &Operation, payload: &[u8]) -> Result<Receipt, PortError> {
        self.count().deliver(operation, payload)
    }

    fn lookup(&self, operation: &Operation) -> Result<Option<Receipt>, PortError> {
        self.count().lookup(operation)
    }
}

const HOUR: u64 = 3_600_000;

fn later(at: Timestamp, millis: u64) -> Timestamp {
    Timestamp::from_millis(at.as_millis() + millis)
}

fn earlier(at: Timestamp, millis: u64) -> Timestamp {
    Timestamp::from_millis(at.as_millis() - millis)
}

fn scope_record(id: ScopeId, at: Timestamp) -> Scope {
    let compartment = CompartmentId::of(id);
    let authority = Authority::empty().with_read(compartment);
    let budget = Budget::capped_at(Cost::from_billionths(1));
    Scope::new(id, authority, budget, compartment, at)
}

/// Standard output that refuses every write, or that takes each write and refuses the flush.
struct Broken {
    flush: bool,
}

impl std::io::Write for Broken {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.flush {
            Ok(bytes.len())
        } else {
            Err(std::io::Error::other("the write is refused"))
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        if self.flush {
            Err(std::io::Error::other("the flush is refused"))
        } else {
            Ok(())
        }
    }
}

/// `contend` makes `handle` lose its next `left` commit attempts to `peer`. Before each attempt `peer` puts the
/// store's scope with its `created_at` at `left` milliseconds, preserving the scope's `paused_at`, so the row keeps
/// the store scope's shape. `met` counts these attempts.
fn contend(handle: &Arc<NoScan>, peer: InMemoryRecordStore, left: usize, met: Arc<AtomicUsize>) {
    if left == 0 {
        return;
    }
    let armed = handle.clone();
    handle.before_commit(move || {
        met.fetch_add(1, Ordering::SeqCst);
        let key = Key::Scope(ScopeId::STORE);
        let mut scope = match peer.get(&key).unwrap() {
            Some(row) => as_scope(row.into_record()).expect("a scope at the store's scope key"),
            None => Scope::store(peer.now().unwrap()),
        };
        scope.created_at = Timestamp::from_millis(left as u64);
        put(&peer, vec![Record::Scope(scope)]);
        contend(&armed, peer, left - 1, met);
    });
}

fn cursor(name: &str, scope: ScopeId, at: Timestamp) -> SourceCursor {
    let source = SourceId::new(name).unwrap();
    let mut cursor = SourceCursor::new(source, HOUR, scope, CompartmentId::of(scope), at);
    cursor.pending_after_ms = HOUR;
    cursor.checked_at = Some(at);
    cursor
}

fn event(source: &SourceCursor, key: &str, at: Timestamp, draw: u128) -> Event {
    let id = EventId::mint(at, draw).unwrap();
    let delivery = DeliveryId::new(source.source.clone(), DeliveryKey::new(key).unwrap());
    let kind = EventKind::new("build").unwrap();
    let hash = ContentHash::of(key.as_bytes());
    Event::new(
        id,
        delivery,
        kind,
        hash,
        source.scope,
        source.compartment,
        at,
    )
}

fn failure(at: Timestamp, kind: PortErrorKind) -> IntakeFailure {
    IntakeFailure::new(at, PortError::new(kind, "the read failed"))
}

fn put(store: &dyn RecordStore, records: Vec<Record>) {
    let transaction = records
        .into_iter()
        .fold(Transaction::new(), |transaction, record| {
            let expect = match store.get(&record.key()).unwrap() {
                Some(row) => Expect::Version(row.version()),
                None => Expect::Absent,
            };
            transaction.put(record, expect)
        });
    assert_eq!(store.commit(transaction), Ok(()), "the test's commit lands");
}

fn every_record(store: &dyn RecordStore) -> Vec<Versioned> {
    let kinds = RecordKind::ALL.iter();
    kinds.flat_map(|kind| store.scan(*kind).unwrap()).collect()
}

fn notes(store: &dyn RecordStore) -> Vec<Note> {
    let rows = store.scan(RecordKind::Note).unwrap().into_iter();
    rows.map(|row| match row.into_record() {
        Record::Note(note) => note,
        other => panic!("{other:?} under a note key"),
    })
    .collect()
}

fn field<'a>(line: &'a str, name: &str) -> &'a str {
    let prefix = format!("{name}=");
    let mut values = line
        .split(' ')
        .filter_map(|word| word.strip_prefix(&prefix));
    values
        .next()
        .unwrap_or_else(|| panic!("{line:?} holds no {name}"))
}

fn millis(line: &str, name: &str) -> u64 {
    field(line, name).parse().unwrap()
}

struct Memory {
    records: InMemoryRecordStore,
    blobs: Arc<InMemoryBlobStore>,
    clock: Arc<Counted<InMemoryClock>>,
    entropy: Arc<Counted<InMemoryEntropy>>,
    intake: Arc<Counted<InMemoryIntake>>,
    destination: Arc<Counted<InMemoryDestination>>,
    sandbox: Arc<InMemorySandbox>,
    compute: Arc<InMemoryCompute>,
}

impl Memory {
    fn new(at: Timestamp) -> Self {
        let records = InMemoryRecordStore::new();
        records.set(at);
        let compute = Arc::new(InMemoryCompute::default());
        Self {
            records,
            blobs: Arc::new(InMemoryBlobStore::new()),
            clock: Counted::new(InMemoryClock::new(Timestamp::from_millis(0))),
            entropy: Counted::new(InMemoryEntropy::new(0)),
            intake: Counted::new(InMemoryIntake::new()),
            destination: Counted::new(InMemoryDestination::new()),
            sandbox: Arc::new(InMemorySandbox::new(compute.clone())),
            compute,
        }
    }

    fn ports(&self, handle: InMemoryRecordStore) -> Ports {
        self.over(&Arc::new(NoScan::over(handle)))
    }

    /// The ports of the case with `handle` as the record store.
    fn over(&self, handle: &Arc<NoScan>) -> Ports {
        Ports {
            record_store: handle.clone(),
            blob_store: self.blobs.clone(),
            clock: self.clock.clone(),
            entropy: self.entropy.clone(),
            intake: self.intake.clone(),
            destination: self.destination.clone(),
            sandbox: self.sandbox.clone(),
            compute: self.compute.clone(),
            model_access: Arc::new(InMemoryModelAccess::default()),
        }
    }

    fn unused(&self) -> [usize; 4] {
        let (clock, entropy) = (self.clock.calls(), self.entropy.calls());
        [
            clock,
            entropy,
            self.intake.calls(),
            self.destination.calls(),
        ]
    }
}

fn run(ports: &Ports, command: &Command) -> (Exit, String, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = operator::run(command, ports, &mut out, &mut err);
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).unwrap();
    (exit, text(out), text(err))
}

fn host_millis() -> u64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    u64::try_from(since.unwrap().as_millis()).unwrap()
}

fn unused_root() -> PathBuf {
    PathBuf::from("no-root")
}

fn task_with_wait(scope: ScopeId, at: Timestamp, draw: u128) -> (Task, Wait) {
    let compartment = CompartmentId::of(scope);
    let mut task = Task::new(
        TaskId::mint(at, draw).unwrap(),
        Serves::Goal,
        scope,
        compartment,
        at,
    );
    task.state = TaskState::Waiting;
    let correlation = CorrelationId::mint(at, draw).unwrap();
    let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
    let deadline = later(at, HOUR);
    let wait = Wait::new(
        correlation,
        task.id,
        trigger,
        deadline,
        rule,
        scope,
        compartment,
        at,
    );
    (task, wait)
}

fn operation_of(task: &Task, at: Timestamp) -> Operation {
    let kind = EffectKind::new("comment").unwrap();
    let destination = DestinationId::new("tracker").unwrap();
    let id = OperationId::derive(task.compartment, task.id, task.serves, &kind, &destination);
    let hash = ContentHash::of(b"a comment");
    Operation::new(
        id,
        task.id,
        hash,
        destination,
        task.scope,
        task.compartment,
        at,
    )
}

fn record<T>(store: &dyn RecordStore, key: Key, take: fn(Record) -> Option<T>) -> (T, u64) {
    let row = store.get(&key).unwrap().expect("a stored record");
    let version = row.version();
    (
        take(row.into_record()).expect("a record of the key's kind"),
        version,
    )
}

fn as_scope(record: Record) -> Option<Scope> {
    match record {
        Record::Scope(scope) => Some(scope),
        _ => None,
    }
}

fn as_cursor(record: Record) -> Option<SourceCursor> {
    match record {
        Record::SourceCursor(cursor) => Some(cursor),
        _ => None,
    }
}

fn as_task(record: Record) -> Option<Task> {
    match record {
        Record::Task(task) => Some(task),
        _ => None,
    }
}

fn as_wait(record: Record) -> Option<Wait> {
    match record {
        Record::Wait(wait) => Some(wait),
        _ => None,
    }
}

fn tod(args: Vec<OsString>) -> (i32, String, String) {
    let output: Output = Process::new(env!("CARGO_BIN_EXE_tod"))
        .args(args)
        .output()
        .expect("the binary runs");
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).unwrap();
    let code = output.status.code().expect("the binary exits");
    (code, text(output.stdout), text(output.stderr))
}

fn words(words: &[&str]) -> Vec<OsString> {
    words.iter().map(OsString::from).collect()
}

struct Case {
    scratch: stores::Scratch,
    roots: Vec<PathBuf>,
    empty: Vec<PathBuf>,
}

impl Case {
    fn new(name: &str) -> Self {
        let tmp = Path::new(env!("CARGO_TARGET_TMPDIR"));
        let scratch = stores::Scratch::new(tmp, &format!("p8-{name}"));
        let scratch = scratch.expect("a new case directory");
        let (roots, empty) = (Vec::new(), Vec::new());
        Self {
            scratch,
            roots,
            empty,
        }
    }

    fn stores(&mut self, name: &str) -> (PathBuf, stores::Stores) {
        let root = self.scratch.path().join(name);
        let stores = stores::create(&root).expect("the two stores");
        self.roots.push(root.clone());
        (root, stores)
    }

    fn empty(&mut self, name: &str) -> PathBuf {
        let root = self.scratch.path().join(name);
        let made = DirBuilder::new().mode(0o700).create(&root);
        made.expect("an empty root");
        self.empty.push(root.clone());
        root
    }

    fn run(root: &Path, word: &str, id: Option<&str>) -> (i32, String, String) {
        let mut args = vec![OsString::from(word), root.as_os_str().to_owned()];
        args.extend(id.map(OsString::from));
        tod(args)
    }

    fn closed(
        root: &Path,
        stores: stores::Stores,
        word: &str,
        id: Option<&str>,
    ) -> (stores::Stores, (i32, String, String)) {
        drop(stores);
        let ran = Self::run(root, word, id);
        (stores::open(root).expect("the two stores open again"), ran)
    }

    fn remove(self, scopes: &[ScopeId]) {
        let mut compartments: Vec<CompartmentId> = scopes
            .iter()
            .map(|scope| CompartmentId::of(*scope))
            .collect();
        compartments.push(CompartmentId::of(ScopeId::STORE));
        for root in &self.roots {
            let removed = self.scratch.remove_stores(root, &compartments);
            removed.expect("the store files are removed by name");
        }
        let mut dirs = self.empty.clone();
        dirs.push(self.scratch.path().to_path_buf());
        let removed = self.scratch.remove(&[], &dirs);
        removed.expect("the case's directories are removed by name");
    }
}

/// A commit through the returned handle raises the store's clock mark to the handle's last reading.
fn records_at(root: &Path, at: Timestamp) -> tod_store_sqlite::SqliteStore {
    let clock: tod_store_sqlite::HostClock = Arc::new(move || at);
    let dir = root.join(stores::RECORDS);
    tod_store_sqlite::SqliteStore::open(&dir, clock).expect("the record store opens")
}

fn fleet(
    records: &dyn RecordStore,
    scope: ScopeId,
    names: &[&str],
) -> (Timestamp, Vec<SourceCursor>) {
    let at = records.now().unwrap();
    let cursors: Vec<SourceCursor> = names.iter().map(|name| cursor(name, scope, at)).collect();
    let mut held = vec![Record::Scope(scope_record(scope, at))];
    held.extend(cursors.iter().cloned().map(Record::SourceCursor));
    put(records, held);
    (at, cursors)
}

#[test]
fn the_counting_intake_counts_each_call_of_last() {
    let memory = Memory::new(Timestamp::from_millis(HOUR));
    let intake = memory.ports(memory.records.worker()).intake;
    for calls in 1..=2 {
        intake.last(&SourceId::new("counted").unwrap()).unwrap();
        assert_eq!(memory.unused(), [0, 0, calls, 0]);
    }
}

mod acceptance {
    mod p8 {
        use super::super::*;

        #[test]
        fn status_prints_what_holds_when_the_record_fails() {
            let mut stream = Stream::new("status_prints_what_holds_when_the_record_fails");
            let back = stream.between(2 * HOUR, 12 * HOUR);
            let (late, over) = (stream.between(1, HOUR), stream.between(1, HOUR));
            let failed = stream.between(0, HOUR / 2);
            let kinds = [
                (PortErrorKind::Unavailable, "unavailable"),
                (PortErrorKind::Refused, "refused"),
                (PortErrorKind::OutcomeUnknown, "outcome_unknown"),
            ];
            let (kind, word) = kinds[stream.index(kinds.len())];
            let at = Timestamp::from_millis(host_millis() - back);
            let memory = Memory::new(at);
            let scope = ScopeId::mint(at, 1).unwrap();
            let mut odd = cursor("a b\nc\\d\u{e9}", scope, at);
            odd.checked_at = Some(earlier(at, HOUR + late));
            let mut busy = cursor("busy", scope, at);
            busy.last_failure = Some(failure(earlier(at, failed), kind));
            let created = earlier(at, HOUR + over);
            let held = event(&busy, "held", created, 2);
            let mut both = cursor("t\tu", scope, at);
            both.checked_at = Some(earlier(at, HOUR + late));
            let stuck = event(&both, "stuck", created, 3);
            let records = vec![
                Record::Scope(scope_record(scope, at)),
                Record::SourceCursor(odd),
                Record::SourceCursor(busy),
                Record::Event(held),
                Record::SourceCursor(both),
                Record::Event(stuck),
            ];
            put(&memory.records, records);
            let handle = memory.records.worker();
            handle.kill_after(0);
            let command = Command::Status {
                root: unused_root(),
            };
            let (exit, out, err) = run(&memory.ports(handle), &command);
            assert_eq!(exit, Exit::Failed, "a refused alert record fails the run");
            let rule = "one line on standard error, which names the command and the fixed reason";
            assert_eq!(err, "tod status: an alert's record failed\n", "{rule}");
            let lines: Vec<&str> = out.lines().collect();
            assert_eq!(
                lines.len(),
                8,
                "the header, three sources and four alerts: {out}"
            );
            let now = memory.records.now().unwrap().as_millis();
            assert_eq!(
                millis(lines[0], "at_ms"),
                now,
                "the header takes the store's time"
            );
            let rule = "sources= counts the source lines, whatever the count of alerts";
            assert_eq!(field(lines[0], "sources"), "3", "{rule}");
            let name = r"a\x20b\x0ac\x5cd\xc3\xa9";
            assert_eq!(field(lines[1], "source"), name, "the name prints escaped");
            assert_eq!(field(lines[1], "state"), "stale");
            assert_eq!(millis(lines[1], "last_good_check_age_ms"), HOUR + late);
            assert_eq!(field(lines[1], "oldest_pending_age_ms"), "-");
            assert_eq!(field(lines[2], "state"), "unreadable");
            assert_eq!(millis(lines[2], "pending"), 1);
            assert_eq!(millis(lines[2], "oldest_pending_age_ms"), HOUR + over);
            assert_eq!(millis(lines[2], "last_failure_age_ms"), failed);
            assert_eq!(field(lines[2], "last_failure_kind"), word);
            let tabbed = r"t\x09u";
            assert_eq!(field(lines[3], "source"), tabbed, "the name prints escaped");
            assert_eq!(field(lines[3], "state"), "stale");
            assert_eq!(millis(lines[3], "pending"), 1);
            assert_eq!(field(lines[4], "kind"), "stale");
            assert_eq!(
                field(lines[4], "subject"),
                name,
                "the subject prints escaped"
            );
            assert_eq!(field(lines[5], "kind"), "pending");
            assert_eq!(field(lines[5], "subject"), "busy");
            assert_eq!(millis(lines[5], "onset_ms"), created.as_millis() + HOUR);
            let rule = "each alert of a source prints the name escaped, stale before old work";
            let pair: Vec<(&str, &str)> = lines[6..]
                .iter()
                .map(|line| (field(line, "kind"), field(line, "subject")))
                .collect();
            assert_eq!(pair, [("stale", tabbed), ("pending", tabbed)], "{rule}");
            for line in &lines[4..] {
                assert_eq!(field(line, "recorded"), "no", "no alert's record stands");
            }

            let far = Timestamp::from_millis((1 << 48) + 2 * HOUR);
            let mixed = Memory::new(far);
            let scope = ScopeId::mint(at, 1).unwrap();
            let mut first = cursor("a-far", scope, at);
            first.checked_at = Some(Timestamp::from_millis(1 << 48));
            let mut second = cursor("b-near", scope, at);
            second.checked_at = Some(Timestamp::from_millis((1 << 48) - 2 * HOUR));
            let records = vec![
                Record::Scope(scope_record(scope, at)),
                Record::SourceCursor(first),
                Record::SourceCursor(second),
            ];
            put(&mixed.records, records);
            let (exit, out, _) = run(&mixed.ports(mixed.records.worker()), &command);
            let rule = "a raise that fails for one source stops no later one";
            assert_eq!(exit, Exit::Failed, "{rule}");
            let lines: Vec<&str> = out.lines().collect();
            assert_eq!(lines.len(), 5, "{rule}: {out}");
            let alerts: Vec<(&str, &str)> = lines[3..]
                .iter()
                .map(|line| (field(line, "subject"), field(line, "recorded")))
                .collect();
            assert_eq!(alerts, [("a-far", "no"), ("b-near", "yes")], "{rule}");
            assert_eq!(
                notes(&mixed.records).len(),
                1,
                "{rule}: the later note stands"
            );

            for passed in [0, 1] {
                let failing = Memory::new(at);
                let mut stale = cursor("stale", scope, at);
                stale.checked_at = Some(earlier(at, HOUR + late));
                let records = vec![
                    Record::Scope(scope_record(scope, at)),
                    Record::SourceCursor(stale),
                ];
                put(&failing.records, records);
                let reading = Arc::new(NoScan::over(failing.records.worker()));
                reading.fail_source_read_after(passed);
                let mut ports = failing.ports(failing.records.worker());
                ports.record_store = reading.clone();
                let (exit, out, err) = run(&ports, &command);
                let rule = format!("a status read that fails after {passed} reads prints no line");
                assert_eq!(reading.faults_fired(), 1, "{rule}");
                assert_eq!(exit, Exit::Failed, "{rule}");
                assert_eq!(out, "", "{rule}");
                assert_eq!(err, "tod status: the status read failed\n", "{rule}");
                let rule = format!("{rule}, and a note the run committed first stands");
                assert_eq!(notes(&failing.records).len(), passed, "{rule}");
            }

            let lost = Memory::new(at);
            let mut stale = cursor("stale", scope, at);
            stale.checked_at = Some(earlier(at, HOUR + late));
            let records = vec![
                Record::Scope(scope_record(scope, at)),
                Record::SourceCursor(stale),
            ];
            put(&lost.records, records);
            let losing = Arc::new(NoScan::over(lost.records.worker()));
            losing.lose_next_reply();
            let (exit, out, err) = run(&lost.over(&losing), &command);
            let rule = "a raise whose commit applies and whose reply is lost fails the run, and its alert \
                        prints as the stored note has it";
            assert_eq!(exit, Exit::Failed, "{rule}");
            assert_eq!(err, "tod status: an alert's record failed\n", "{rule}");
            let tried = (losing.commit_attempts(), losing.0.commits());
            assert_eq!(tried, (1, 1), "{rule}: one attempt, which applied");
            let onset = earlier(at, late);
            let source = SourceId::new("stale").unwrap();
            let standing = Alert::StaleIntake { source, onset };
            let ids: Vec<_> = notes(&lost.records).iter().map(|note| note.id).collect();
            assert_eq!(ids, vec![standing.id().unwrap()], "{rule}: the note stands");
            let lines: Vec<&str> = out.lines().collect();
            assert_eq!(lines.len(), 3, "{rule}: {out}");
            let line = format!(
                "alert kind=stale subject=stale onset_ms={} recorded=yes",
                onset.as_millis()
            );
            assert_eq!(lines[2], line, "{rule}");

            for flush in [false, true] {
                let quiet = Memory::new(at);
                let mut broken = Broken { flush };
                let mut err = Vec::new();
                let ports = quiet.ports(quiet.records.worker());
                let exit = operator::run(&command, &ports, &mut broken, &mut err);
                let rule = format!("a failed write to standard output, at the flush: {flush}");
                assert_eq!(exit, Exit::Failed, "{rule}");
                let err = String::from_utf8(err).unwrap();
                assert_eq!(err, "tod status: standard output failed\n", "{rule}");
            }

            let (task, wait) = task_with_wait(scope, at, 7);
            for flush in [false, true] {
                let written = Memory::new(at);
                let records = vec![Record::Task(task.clone()), Record::Wait(wait.clone())];
                put(&written.records, records);
                let ports = written.ports(written.records.worker());
                let root = unused_root;
                let commands = [
                    Command::Pause { root: root() },
                    Command::Resume { root: root() },
                    Command::Cancel {
                        root: root(),
                        task: task.id,
                    },
                ];
                for command in commands {
                    let mut broken = Broken { flush };
                    let mut err = Vec::new();
                    let exit = operator::run(&command, &ports, &mut broken, &mut err);
                    let word = command.word();
                    let rule = format!(
                        "a failed write to standard output after {word} committed, at the flush: {flush}"
                    );
                    assert_eq!(exit, Exit::Failed, "{rule}");
                    let err = String::from_utf8(err).unwrap();
                    assert_eq!(
                        err,
                        format!("tod {word}: standard output failed\n"),
                        "{rule}"
                    );
                    let stored = &written.records;
                    let (store, _) = record(stored, Key::Scope(ScopeId::STORE), as_scope);
                    let (task, _) = record(stored, Key::Task(task.id), as_task);
                    let (wait, _) = record(stored, Key::Wait(wait.correlation_id), as_wait);
                    let held = match command {
                        Command::Pause { .. } => (Some(at), TaskState::Waiting, WaitState::Open),
                        Command::Resume { .. } => (None, TaskState::Waiting, WaitState::Open),
                        _ => (None, TaskState::Cancelled, WaitState::Cancelled),
                    };
                    assert_eq!((store.paused_at, task.state, wait.state), held, "{rule}");
                }
                assert_eq!(notes(&written.records).len(), 1, "the pause's note stands");
            }
        }

        #[test]
        fn no_command_calls_an_unused_port() {
            let mut stream = Stream::new("no_command_calls_an_unused_port");
            let at = Timestamp::from_millis(stream.between(10 * HOUR, 1 << 44));
            let late = stream.between(1, HOUR);
            let memory = Memory::new(at);
            let scope = ScopeId::mint(at, 1).unwrap();
            let mut stale = cursor("stale", scope, at);
            stale.checked_at = Some(earlier(at, HOUR + late));
            let (task, wait) = task_with_wait(scope, at, 3);
            let records = vec![
                Record::Scope(scope_record(scope, at)),
                Record::SourceCursor(stale),
                Record::Task(task.clone()),
                Record::Wait(wait.clone()),
            ];
            put(&memory.records, records);
            let root = unused_root();
            let commands = [
                Command::Status { root: root.clone() },
                Command::Pause { root: root.clone() },
                Command::Resume { root: root.clone() },
                Command::Cancel {
                    root,
                    task: task.id,
                },
            ];
            let source = SourceId::new("stale").unwrap();
            let onset = earlier(at, late);
            let stale_note = Alert::StaleIntake { source, onset }.id().unwrap();
            let pause_note = Alert::Pause {
                scope: ScopeId::STORE,
                onset: at,
                expected: 0,
            };
            let mut both = vec![stale_note, pause_note.id().unwrap()];
            both.sort();
            let (waiting, open) = (TaskState::Waiting, WaitState::Open);
            let held = [
                (None, vec![stale_note], waiting, open),
                (Some((Some(at), 1)), both.clone(), waiting, open),
                (Some((None, 2)), both.clone(), waiting, open),
                (
                    Some((None, 2)),
                    both,
                    TaskState::Cancelled,
                    WaitState::Cancelled,
                ),
            ];
            for (command, after) in commands.iter().zip(held) {
                let (exit, _, err) = run(&memory.ports(memory.records.worker()), command);
                assert_eq!(exit, Exit::Ran, "{command:?}: {err}");
                let store = memory.records.get(&Key::Scope(ScopeId::STORE)).unwrap();
                let store = store.map(|row| {
                    let version = row.version();
                    let scope =
                        as_scope(row.into_record()).expect("a scope at the store's scope key");
                    (scope.paused_at, version)
                });
                let mut ids: Vec<_> = notes(&memory.records).iter().map(|note| note.id).collect();
                ids.sort();
                let (owner, _) = record(&memory.records, Key::Task(task.id), as_task);
                let key = Key::Wait(wait.correlation_id);
                let (waited, _) = record(&memory.records, key, as_wait);
                let rule = format!(
                    "{} leaves the store's pause with its version, the notes, the task and its wait as its \
                     own work makes them",
                    command.word()
                );
                assert_eq!((store, ids, owner.state, waited.state), after, "{rule}");
            }
            assert_eq!(
                notes(&memory.records).len(),
                2,
                "the stale note and the pause's note"
            );
            let key = Key::Scope(ScopeId::STORE);
            let (store, _) = record(&memory.records, key, as_scope);
            assert_eq!(store.paused_at, None, "paused and resumed");
            let (cancelled, _) = record(&memory.records, Key::Task(task.id), as_task);
            assert_eq!(cancelled.state, TaskState::Cancelled);
            let key = Key::Wait(wait.correlation_id);
            let (settled, _) = record(&memory.records, key, as_wait);
            assert_eq!(settled.state, WaitState::Cancelled);
            assert_eq!(
                memory.unused(),
                [0; 4],
                "clock, entropy, intake and destination"
            );

            let id = task.id.to_string();
            let mut lines = Vec::new();
            for passed in 0.. {
                let failing = Arc::new(NoScan::over(memory.records.worker()));
                failing.fail_get_after(passed);
                let mut ports = memory.ports(memory.records.worker());
                ports.record_store = failing.clone();
                let (exit, out, err) = run(&ports, &commands[3]);
                if failing.faults_fired() == 0 {
                    assert_eq!(exit, Exit::Ran, "a cancel whose reads all pass: {err}");
                    break;
                }
                let rule = format!("a cancel whose read fails after {passed} reads prints no line");
                assert_eq!((exit, out.as_str()), (Exit::Failed, ""), "{rule}");
                lines.push(err);
            }
            let (after, walk) = lines.split_last().expect("a cancel reads the store");
            let stopped = format!("tod cancel: {id}: the cancel stopped and may stand in part\n");
            let rule = "a walk that stops on an unavailable store says that it may stand in part";
            assert!(!walk.is_empty(), "{rule}");
            for line in walk {
                assert_eq!(*line, stopped, "{rule}");
            }
            let rule = "a failed read of the task after the walk names the store";
            let unread = format!("tod cancel: {id}: a store is unavailable\n");
            assert_eq!(*after, unread, "{rule}");
            let (mut last, _) = task_with_wait(scope, at, 4);
            last.fencing_token = FencingToken::new(u64::MAX).unwrap();
            put(&memory.records, vec![Record::Task(last.clone())]);
            let before = every_record(&memory.records);
            let command = Command::Cancel {
                root: unused_root(),
                task: last.id,
            };
            let (exit, out, err) = run(&memory.ports(memory.records.worker()), &command);
            let rule = "a cancel the kernel refuses for a live task at the last token";
            assert_eq!((exit, out.as_str()), (Exit::Failed, ""), "{rule}");
            let line = format!("tod cancel: {}: the cancel failed\n", last.id);
            assert_eq!(err, line, "{rule}");
            assert_eq!(every_record(&memory.records), before, "{rule}");
            assert_eq!(
                memory.unused(),
                [0; 4],
                "a failed cancel calls no unused port"
            );
        }

        #[test]
        fn status_prints_the_hosts_clock_and_the_span_of_a_store_ahead() {
            let at = Timestamp::from_millis(10 * HOUR);
            let memory = Memory::new(at);
            let scope = ScopeId::mint(at, 1).unwrap();
            let records = vec![
                Record::Scope(scope_record(scope, at)),
                Record::SourceCursor(cursor("one", scope, at)),
            ];
            put(&memory.records, records);
            let command = Command::Status {
                root: unused_root(),
            };
            let header = |at: Timestamp| {
                format!(
                    "status at_ms={} paused=no paused_at_ms=- sources=1",
                    at.as_millis()
                )
            };
            let printed = |host: Box<dyn Fn() -> Timestamp>| {
                let ports = memory.ports(memory.records.worker());
                let beside = operator::Beside {
                    host: Some(host),
                    service: None,
                    spooled: None,
                };
                let (mut out, mut err) = (Vec::new(), Vec::new());
                let exit = operator::run_with(&command, &ports, &beside, &mut out, &mut err);
                let (out, err) = (
                    String::from_utf8(out).unwrap(),
                    String::from_utf8(err).unwrap(),
                );
                assert_eq!((exit, err.as_str()), (Exit::Ran, ""), "{out}");
                let lines: Vec<String> = out.lines().map(str::to_owned).collect();
                assert_eq!(lines.len(), 2, "the header and one source: {out}");
                lines[0].clone()
            };
            let behind = at.as_millis() - 60_000;
            assert_eq!(
                printed(Box::new(move || Timestamp::from_millis(behind))),
                format!("{} host_ms={behind} store_ahead_ms=60000", header(at)),
                "a host 60,000 ms under the store"
            );
            assert_eq!(
                printed(Box::new(move || later(at, 5))),
                format!(
                    "{} host_ms={} store_ahead_ms=0",
                    header(at),
                    at.as_millis() + 5
                ),
                "a host 5 ms above the store"
            );
            let ports = memory.ports(memory.records.worker());
            let word = operator::LastWord {
                status: Some("healthy".to_owned()),
                reason: None,
                pid: Some(4242),
                process: operator::Process::Gone,
                at_ms: Some(behind - 1_000),
            };
            let calls = std::rc::Rc::new(std::cell::Cell::new(0_u64));
            let counted = std::rc::Rc::clone(&calls);
            let beside = operator::Beside {
                host: Some(Box::new(move || {
                    counted.set(counted.get() + 1);
                    Timestamp::from_millis(behind + 7_000 * (counted.get() - 1))
                })),
                service: Some(word),
                spooled: None,
            };
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let exit = operator::run_with(&command, &ports, &beside, &mut out, &mut err);
            let out = String::from_utf8(out).unwrap();
            assert_eq!((exit, err.len()), (Exit::Ran, 0), "{out}");
            let lines: Vec<&str> = out.lines().collect();
            assert_eq!(
                lines.len(),
                3,
                "the header, one source and the service: {out}"
            );
            assert_eq!(
                lines[0],
                format!("{} host_ms={behind} store_ahead_ms=60000", header(at))
            );
            assert_eq!(
                lines[2], "service status=healthy reason=- pid=4242 process=gone at_age_ms=1000",
                "the last line, its age counted from the host's reading"
            );
            assert_eq!(
                calls.get(),
                1,
                "one reading serves the header and the service line"
            );
            for passed in [0, 1] {
                let reading = Arc::new(NoScan::over(memory.records.worker()));
                reading.fail_source_read_after(passed);
                let mut ports = memory.ports(memory.records.worker());
                ports.record_store = reading.clone();
                let (mut out, mut err) = (Vec::new(), Vec::new());
                let exit = operator::run_with(&command, &ports, &beside, &mut out, &mut err);
                let rule = format!("a status read that fails after {passed} reads prints no line");
                assert_eq!(reading.faults_fired(), 1, "{rule}");
                assert_eq!(exit, Exit::Failed, "{rule}");
                assert_eq!(String::from_utf8(out).unwrap(), "", "{rule}");
                assert_eq!(
                    String::from_utf8(err).unwrap(),
                    "tod status: the status read failed\n",
                    "{rule}"
                );
                assert_eq!(calls.get(), 1, "{rule} and takes no reading");
            }
            let alone = operator::Beside {
                host: None,
                service: beside.service.clone(),
                spooled: None,
            };
            let ports = memory.ports(memory.records.worker());
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let exit = operator::run_with(&command, &ports, &alone, &mut out, &mut err);
            let out = String::from_utf8(out).unwrap();
            assert_eq!((exit, err.len()), (Exit::Ran, 0), "{out}");
            let lines: Vec<&str> = out.lines().collect();
            assert_eq!(lines.len(), 3, "a word with no reading: {out}");
            assert_eq!(lines[0], header(at), "the header of the base");
            assert_eq!(
                lines[2], "service status=healthy reason=- pid=4242 process=gone at_age_ms=-",
                "a word with no reading prints its line with no age"
            );
            let store = memory.records.worker();
            let moving = Box::new(move || {
                let read = store.now().unwrap();
                store.advance(1_000);
                read
            });
            assert_eq!(
                printed(moving),
                format!("{} host_ms={} store_ahead_ms=0", header(at), at.as_millis()),
                "the reading stands behind the fleet read that the header prints"
            );
            let after = memory.records.now().unwrap();
            assert_eq!(after, later(at, 1_000), "the function ran once");
            let (exit, out, _) = run(&memory.ports(memory.records.worker()), &command);
            assert_eq!(exit, Exit::Ran);
            assert_eq!(
                out.lines().next(),
                Some(header(after).as_str()),
                "run's header"
            );
        }

        #[test]
        fn pause_and_its_alert_share_a_commit() {
            let mut stream = Stream::new("pause_and_its_alert_share_a_commit");
            let at = Timestamp::from_millis(stream.between(1, 1 << 47));
            let step = stream.between(1, HOUR);
            let memory = Memory::new(at);
            let handle = Arc::new(NoScan::over(memory.records.worker()));
            let ports = memory.over(&handle);
            let paused = Header {
                at,
                paused_at: Some(at),
            };
            let pause = |ports: &Ports| operator::pause(ports);
            let alert = |expected| Alert::Pause {
                scope: ScopeId::STORE,
                onset: at,
                expected,
            };
            let text = alert(0).text().as_bytes();
            let compartment = CompartmentId::of(ScopeId::STORE);
            let hash = ContentHash::of(text);
            let (blobs, seen) = (memory.blobs.clone(), Arc::new(AtomicUsize::new(0)));
            let saw = seen.clone();
            handle.before_commit(move || {
                let stored = blobs.get(compartment, &ContentHash::of(text)).unwrap();
                assert_eq!(
                    stored,
                    Some(text.to_vec()),
                    "the text stands before the commit"
                );
                saw.fetch_add(1, Ordering::SeqCst);
            });
            assert_eq!(pause(&ports), Ok(paused));
            assert_eq!(seen.load(Ordering::SeqCst), 1, "the commit's hook ran");
            assert_eq!(
                handle.0.commits(),
                1,
                "the pause and its alert are one commit"
            );
            let (store, version) = record(&memory.records, Key::Scope(ScopeId::STORE), as_scope);
            assert_eq!((store.paused_at, version), (Some(at), 1));
            let stored = notes(&memory.records);
            let ids: Vec<_> = stored.iter().map(|note| note.id).collect();
            let rule = "the alert's note under the expected version 0";
            assert_eq!(ids, vec![alert(0).id().unwrap()], "{rule}");
            let rule = "the note names the text's compartment and hash";
            assert_eq!(
                (stored[0].compartment, stored[0].body),
                (compartment, hash),
                "{rule}"
            );

            let rule = "a pause while paused prints the stored time";
            assert_eq!(pause(&ports), Ok(paused), "{rule}");
            assert_eq!(
                handle.0.commits(),
                1,
                "a pause while paused makes no commit"
            );
            let resumed = Header {
                at,
                paused_at: None,
            };
            assert_eq!(operator::resume(&ports), Ok(resumed));
            let rule = "a resume of a store that was paused and resumed makes no commit";
            assert_eq!(operator::resume(&ports), Ok(resumed), "{rule}");
            assert_eq!(handle.0.commits(), 2, "{rule}");
            assert_eq!(pause(&ports), Ok(paused), "a pause after a resume");
            assert_eq!(handle.0.commits(), 3);
            let mut ids: Vec<_> = notes(&memory.records).iter().map(|note| note.id).collect();
            let mut expected = vec![alert(0).id().unwrap(), alert(2).id().unwrap()];
            ids.sort();
            expected.sort();
            let rule = "two notes, under the expected versions 0 and 2";
            assert_eq!(ids, expected, "{rule}");
            memory.records.advance(step);
            let rule = "a pause while paused prints the stored time beside the store's time";
            let stored = Header {
                at: later(at, step),
                paused_at: Some(at),
            };
            assert_eq!(pause(&ports), Ok(stored), "{rule}");
            assert_eq!(handle.0.commits(), 3, "{rule}");
            let command = Command::Pause {
                root: unused_root(),
            };
            let (exit, out, _) = run(&memory.ports(memory.records.worker()), &command);
            let line = format!(
                "status at_ms={} paused=yes paused_at_ms={} sources=-\n",
                later(at, step).as_millis(),
                at.as_millis()
            );
            assert_eq!((exit, out), (Exit::Ran, line), "{rule}, each in its field");
            handle.0.kill_after(0);
            let attempts = handle.commit_attempts();
            let rule = "a resume whose commit the store refuses takes the unknown outcome's reason, and the \
                        pause stands";
            let refused = operator::resume(&ports).expect_err(rule);
            let named =
                "the commit's outcome is unknown; tod status shows whether the store is paused";
            assert_eq!(refused.to_string(), named, "{rule}");
            let tried = handle.commit_attempts() - attempts;
            assert_eq!(tried, 1, "{rule}: one commit attempt");
            let behind = handle.reads_behind_attempt();
            assert_eq!(behind, 0, "{rule}: no read behind the attempt");
            let (store, _) = record(&memory.records, Key::Scope(ScopeId::STORE), as_scope);
            assert_eq!(store.paused_at, Some(at), "{rule}");

            for advance in [0, step] {
                let raced = Memory::new(at);
                let racing = Arc::new(NoScan::over(raced.records.worker()));
                let peer = raced.over(&Arc::new(NoScan::over(raced.records.worker())));
                let clock = raced.records.worker();
                racing.before_commit(move || {
                    clock.advance(advance);
                    assert!(operator::pause(&peer).is_ok(), "the other pause lands");
                });
                let won = Header {
                    at: later(at, advance),
                    paused_at: Some(later(at, advance)),
                };
                let rule = format!(
                    "a pause that loses to another {advance} ms later reads again and prints the stored time"
                );
                assert_eq!(operator::pause(&raced.over(&racing)), Ok(won), "{rule}");
                assert_eq!(racing.0.commits(), 0, "{rule}");
                assert_eq!(notes(&raced.records).len(), 1, "{rule}");
                let (store, version) = record(&raced.records, Key::Scope(ScopeId::STORE), as_scope);
                assert_eq!((store.paused_at, version), (won.paused_at, 1), "{rule}");
            }

            for resumes in [true, false] {
                let skewed = Memory::new(at);
                let reading = Arc::new(NoScan::over(skewed.records.worker()));
                let peer = skewed.over(&Arc::new(NoScan::over(skewed.records.worker())));
                let clock = skewed.records.worker();
                reading.before_get(move || {
                    clock.advance(step);
                    assert!(operator::pause(&peer).is_ok(), "the peer pauses");
                    if resumes {
                        assert!(operator::resume(&peer).is_ok(), "the peer resumes");
                    }
                });
                let now = later(at, step);
                let rule = format!(
                    "a pause reads the store's time after the scope it updates, the peer resumed: {resumes}"
                );
                let header = operator::pause(&skewed.over(&reading)).unwrap();
                assert_eq!(
                    header,
                    Header {
                        at: now,
                        paused_at: Some(now)
                    },
                    "{rule}"
                );
                let (store, version) =
                    record(&skewed.records, Key::Scope(ScopeId::STORE), as_scope);
                let (versions, commits) = if resumes { (3, 1) } else { (1, 0) };
                assert_eq!((store.paused_at, version), (Some(now), versions), "{rule}");
                assert_eq!(reading.0.commits(), commits, "{rule}");
                let onsets: Vec<_> = notes(&skewed.records)
                    .iter()
                    .map(|note| note.created_at)
                    .collect();
                assert!(
                    onsets.iter().all(|onset| *onset >= now),
                    "{rule}: {onsets:?}"
                );
                let id = |expected| {
                    let onset = now;
                    let scope = ScopeId::STORE;
                    Alert::Pause {
                        scope,
                        onset,
                        expected,
                    }
                    .id()
                    .unwrap()
                };
                let mut expected = vec![id(0)];
                if resumes {
                    expected.push(id(2));
                }
                let mut ids: Vec<_> = notes(&skewed.records).iter().map(|note| note.id).collect();
                ids.sort();
                expected.sort();
                assert_eq!(
                    ids, expected,
                    "{rule}: each note's id takes the time the pause read"
                );
            }

            let raced = Memory::new(at);
            let racing = Arc::new(NoScan::over(raced.records.worker()));
            assert!(operator::pause(&raced.over(&racing)).is_ok());
            let peer = raced.over(&Arc::new(NoScan::over(raced.records.worker())));
            racing.before_commit(move || {
                assert!(operator::resume(&peer).is_ok(), "the peer resumes");
                assert!(operator::pause(&peer).is_ok(), "the peer pauses again");
                let store = &*peer.record_store;
                let (mut newer, _) = record(store, Key::Scope(ScopeId::STORE), as_scope);
                newer.created_at = later(at, step);
                put(store, vec![Record::Scope(newer)]);
            });
            let rule = "a resume that loses to another writer reads again, lifts the newer pause and keeps \
                        the newer record's other fields";
            assert_eq!(
                operator::resume(&raced.over(&racing)),
                Ok(resumed),
                "{rule}"
            );
            let (store, version) = record(&raced.records, Key::Scope(ScopeId::STORE), as_scope);
            assert_eq!(
                (store.paused_at, store.created_at, version),
                (None, later(at, step), 5),
                "{rule}"
            );

            let kept = Memory::new(at);
            let mut scope = Scope::store(later(at, step));
            put(&kept.records, vec![Record::Scope(scope.clone())]);
            let handle = Arc::new(NoScan::over(kept.records.worker()));
            let rule = "a pause of a stored scope keeps every other field as stored";
            let outcome = operator::pause(&kept.over(&handle));
            assert_eq!(outcome, Ok(paused), "{rule}");
            let (held, version) = record(&kept.records, Key::Scope(ScopeId::STORE), as_scope);
            scope.paused_at = Some(at);
            assert_eq!((held, version), (scope, 2), "{rule}");

            for conflicts in [7, 8] {
                let busy = Memory::new(at);
                let racing = Arc::new(NoScan::over(busy.records.worker()));
                let met = Arc::new(AtomicUsize::new(0));
                contend(&racing, busy.records.worker(), conflicts, met.clone());
                let outcome = operator::pause(&busy.over(&racing));
                let rule = format!("a pause makes at most 8 attempts, {conflicts} of them lost");
                assert_eq!(met.load(Ordering::SeqCst), conflicts, "{rule}");
                let (store, _) = record(&busy.records, Key::Scope(ScopeId::STORE), as_scope);
                if conflicts < 8 {
                    assert_eq!(outcome, Ok(paused), "{rule}");
                    assert_eq!(store.paused_at, Some(at), "{rule}");
                    assert_eq!(notes(&busy.records).len(), 1, "{rule}");
                } else {
                    let reason = "other writers changed the store's scope on each attempt";
                    assert_eq!(outcome.unwrap_err().to_string(), reason, "{rule}");
                    assert_eq!(racing.0.commits(), 0, "{rule}");
                    assert_eq!(store.paused_at, None, "{rule}");
                    assert_eq!(notes(&busy.records), Vec::new(), "{rule}");
                }

                let busy = Memory::new(at);
                let peer = Arc::new(NoScan::over(busy.records.worker()));
                assert_eq!(operator::pause(&busy.over(&peer)), Ok(paused));
                let racing = Arc::new(NoScan::over(busy.records.worker()));
                let met = Arc::new(AtomicUsize::new(0));
                contend(&racing, busy.records.worker(), conflicts, met.clone());
                let outcome = operator::resume(&busy.over(&racing));
                let rule = format!("a resume makes at most 8 attempts, {conflicts} of them lost");
                assert_eq!(met.load(Ordering::SeqCst), conflicts, "{rule}");
                let (store, _) = record(&busy.records, Key::Scope(ScopeId::STORE), as_scope);
                if conflicts < 8 {
                    assert_eq!(outcome, Ok(resumed), "{rule}");
                    assert_eq!(store.paused_at, None, "{rule}");
                } else {
                    let reason = "other writers changed the store's scope on each attempt";
                    assert_eq!(outcome.unwrap_err().to_string(), reason, "{rule}");
                    assert_eq!(racing.0.commits(), 0, "{rule}");
                    assert_eq!(store.paused_at, Some(at), "{rule}");
                }
            }

            let taken = Memory::new(at);
            let first = alert(0).note(ScopeId::STORE, CompartmentId::of(ScopeId::STORE), at);
            put(&taken.records, vec![Record::Note(first.unwrap())]);
            let before = every_record(&taken.records);
            let handle = Arc::new(NoScan::over(taken.records.worker()));
            let refused = operator::pause(&taken.over(&handle)).unwrap_err();
            let rule = "a note at the alert's id ends the pause at once";
            assert_eq!(
                refused.to_string(),
                "a note stands at the alert's id",
                "{rule}"
            );
            assert_eq!(every_record(&taken.records), before, "{rule}");
            assert_eq!(handle.commit_attempts(), 1, "{rule}: one commit attempt");
            let behind = handle.reads_behind_attempt();
            assert_eq!(behind, 0, "{rule}: no read behind the attempt");

            let other = ScopeId::mint(at, 9).unwrap();
            for shape in ["parent", "scope", "compartment", "authority", "budget"] {
                let odd = Memory::new(at);
                let mut scope = Scope::store(at);
                match shape {
                    "parent" => scope.parent = Some(other),
                    "scope" => scope.scope = other,
                    "compartment" => scope.compartment = CompartmentId::of(other),
                    "authority" => {
                        scope.authority = Authority::empty().with_read(CompartmentId::of(other));
                    }
                    _ => scope.budget = Budget::capped_at(Cost::from_billionths(7)),
                }
                let handle = odd.over(&Arc::new(NoScan::over(odd.records.worker())));
                let worker = WorkerId::mint(at, 1).unwrap();
                let kernel = Kernel::new(handle.clone(), worker);
                for paused_at in [None, Some(at)] {
                    scope.paused_at = paused_at;
                    put(&odd.records, vec![Record::Scope(scope.clone())]);
                    let before = every_record(&odd.records);
                    let rule = format!(
                        "the kernel honours no pause on a store scope row whose {shape} is another's, \
                         paused at {paused_at:?}, so a resume that lifts every pause the kernel honours \
                         refuses it as pause and status do, with nothing written"
                    );
                    let unavailable = "a store is unavailable";
                    let refused = operator::pause(&handle).unwrap_err();
                    assert_eq!(refused.to_string(), unavailable, "{rule}: pause");
                    assert_eq!(every_record(&odd.records), before, "{rule}: pause");
                    let refused = operator::resume(&handle).unwrap_err();
                    assert_eq!(refused.to_string(), unavailable, "{rule}: resume");
                    assert_eq!(every_record(&odd.records), before, "{rule}: resume");
                    let status = kernel.status();
                    assert_eq!(status, Err(KernelError::Unavailable), "{rule}: status");
                    assert_eq!(every_record(&odd.records), before, "{rule}: status");
                    let root = unused_root;
                    let commands = [
                        (Command::Pause { root: root() }, unavailable),
                        (Command::Resume { root: root() }, unavailable),
                        (Command::Status { root: root() }, "the status read failed"),
                    ];
                    for (command, reason) in commands {
                        let line = format!("tod {}: {reason}\n", command.word());
                        let (exit, out, err) = run(&handle, &command);
                        assert_eq!(
                            (exit, out, err),
                            (Exit::Failed, String::new(), line),
                            "{rule}"
                        );
                        assert_eq!(every_record(&odd.records), before, "{rule}");
                    }
                    for compartment in [scope.compartment, CompartmentId::of(ScopeId::STORE)] {
                        for expected in 0..3 {
                            let text = alert(expected).text();
                            let hash = ContentHash::of(text.as_bytes());
                            let blob = odd.blobs.get(compartment, &hash).unwrap();
                            assert_eq!(blob, None, "{rule}: no alert's text is put");
                        }
                    }
                }
            }

            for bound in [0, 1] {
                let fresh = Memory::new(at);
                let handle = Arc::new(NoScan::with_max_version(fresh.records.worker(), bound));
                let rule = format!("a first pause needs two guaranteed versions, bound {bound}");
                let refused = operator::pause(&fresh.over(&handle)).expect_err(&rule);
                assert_eq!(
                    refused.to_string(),
                    "the store's scope has no version left for its resume",
                    "{rule}"
                );
                assert_eq!(handle.0.commits(), 0, "{rule}");
                assert!(every_record(&fresh.records).is_empty(), "{rule}");
                assert_eq!(fresh.blobs.get(compartment, &hash).unwrap(), None, "{rule}");
            }

            for (shown, room) in [(u64::MAX - 2, true), (u64::MAX - 1, false)] {
                let top = Memory::new(at);
                put(&top.records, vec![Record::Scope(Scope::store(at))]);
                assert!(top.records.set_version(&Key::Scope(ScopeId::STORE), shown));
                let handle = Arc::new(NoScan::over(top.records.worker()));
                let ports = top.over(&handle);
                let (before, commits) = (every_record(&top.records), handle.0.commits());
                let key = Key::Scope(ScopeId::STORE);
                let hash = ContentHash::of(alert(shown).text().as_bytes());
                let rule = format!("a pause of the store's scope at version {shown}");
                if room {
                    assert_eq!(operator::pause(&ports), Ok(paused), "{rule}");
                    let (store, version) = record(&*handle, key.clone(), as_scope);
                    assert_eq!(
                        (store.paused_at, version),
                        (Some(at), u64::MAX - 1),
                        "{rule}"
                    );
                    let ids: Vec<_> = notes(&top.records).iter().map(|note| note.id).collect();
                    assert_eq!(ids, vec![alert(shown).id().unwrap()], "{rule}");
                    let rule = format!("{rule}: the resume takes the last version");
                    assert_eq!(operator::resume(&ports), Ok(resumed), "{rule}");
                    let (store, version) = record(&*handle, key, as_scope);
                    assert_eq!((store.paused_at, version), (None, u64::MAX), "{rule}");
                } else {
                    let rule = format!("{rule} leaves the resume no version, so it writes nothing");
                    let refused = operator::pause(&ports).unwrap_err();
                    let reason = "the store's scope has no version left for its resume";
                    assert_eq!(refused.to_string(), reason, "{rule}");
                    assert_eq!(handle.0.commits(), commits, "{rule}");
                    assert_eq!(every_record(&top.records), before, "{rule}");
                    let blob = top.blobs.get(compartment, &hash).unwrap();
                    assert_eq!(blob, None, "{rule}: no alert's text is put");
                    let (_, version) = record(&*handle, key, as_scope);
                    assert_eq!(version, shown, "{rule}");
                }
            }

            let far = Timestamp::from_millis(1 << 48);
            let beyond = Memory::new(far);
            let handle = beyond.over(&Arc::new(NoScan::over(beyond.records.worker())));
            let rule = "a pause at a store time past the range of an id writes nothing";
            let refused = operator::pause(&handle).unwrap_err();
            let reason = "the store's time is past the range of an id";
            assert_eq!(refused.to_string(), reason, "{rule}");
            assert_eq!(every_record(&beyond.records), Vec::new(), "{rule}");
            let text = Alert::Pause {
                scope: ScopeId::STORE,
                onset: far,
                expected: 0,
            }
            .text();
            let blob = beyond
                .blobs
                .get(compartment, &ContentHash::of(text.as_bytes()));
            assert_eq!(blob.unwrap(), None, "{rule}");

            let lost = Memory::new(at);
            let losing = Arc::new(NoScan::over(lost.records.worker()));
            let ports = lost.over(&losing);
            let key = Key::Scope(ScopeId::STORE);
            let named =
                "the commit's outcome is unknown; tod status shows whether the store is paused";
            losing.lose_next_reply();
            let rule = "a pause whose commit applies and whose reply is lost takes the unknown outcome's \
                        reason, with no second attempt";
            let refused = operator::pause(&ports).expect_err(rule);
            assert_eq!(refused.to_string(), named, "{rule}");
            assert_eq!(losing.0.commits(), 1, "{rule}");
            assert_eq!(losing.commit_attempts(), 1, "{rule}: one commit attempt");
            let behind = losing.reads_behind_attempt();
            assert_eq!(behind, 0, "{rule}: no read behind the attempt");
            let (store, version) = record(&lost.records, key.clone(), as_scope);
            assert_eq!(
                (store.paused_at, version),
                (Some(at), 1),
                "{rule}: the pause applied"
            );
            let ids: Vec<_> = notes(&lost.records).iter().map(|note| note.id).collect();
            assert_eq!(
                ids,
                vec![alert(0).id().unwrap()],
                "{rule}: its note applied"
            );
            let rule = "a second pause prints the stored time and writes nothing";
            assert_eq!(operator::pause(&ports), Ok(paused), "{rule}");
            assert_eq!(losing.0.commits(), 1, "{rule}");
            assert_eq!(losing.commit_attempts(), 1, "{rule}: no commit attempt");
            losing.lose_next_reply();
            let rule = "a resume whose commit applies and whose reply is lost takes the unknown outcome's \
                        reason, with no second attempt";
            let refused = operator::resume(&ports).expect_err(rule);
            assert_eq!(refused.to_string(), named, "{rule}");
            assert_eq!(losing.0.commits(), 2, "{rule}");
            assert_eq!(losing.commit_attempts(), 2, "{rule}: one commit attempt");
            let behind = losing.reads_behind_attempt();
            assert_eq!(behind, 0, "{rule}: no read behind the attempt");
            let (store, version) = record(&lost.records, key, as_scope);
            assert_eq!(
                (store.paused_at, version),
                (None, 2),
                "{rule}: the resume applied"
            );
            let rule = "a second resume writes nothing";
            assert_eq!(operator::resume(&ports), Ok(resumed), "{rule}");
            assert_eq!(losing.0.commits(), 2, "{rule}");
            assert_eq!(losing.commit_attempts(), 2, "{rule}: no commit attempt");

            let fresh = Memory::new(at);
            let other = Arc::new(NoScan::over(fresh.records.worker()));
            let rule = "a resume with no pause makes no commit";
            assert_eq!(operator::resume(&fresh.over(&other)), Ok(resumed), "{rule}");
            assert_eq!(other.0.commits(), 0, "{rule}");
            assert_eq!(other.commit_attempts(), 0, "{rule}");
            other.0.kill_after(0);
            let refused = operator::pause(&fresh.over(&other));
            let unknown = refused
                .expect_err("the killed store refuses the commit")
                .to_string();
            let rule = "a pause whose commit the killed store refuses makes one commit attempt";
            assert_eq!(other.commit_attempts(), 1, "{rule}");
            let behind = other.reads_behind_attempt();
            assert_eq!(behind, 0, "{rule}, and no read behind it");
            let rule = "neither record stands";
            assert_eq!(every_record(&fresh.records), Vec::new(), "{rule}");
            let rule = "a commit whose outcome is unknown takes its own reason";
            let named =
                "the commit's outcome is unknown; tod status shows whether the store is paused";
            assert_eq!(unknown, named, "{rule}");
            let unread = Arc::new(NoScan::over(fresh.records.worker()));
            unread.fail_get_after(0);
            let before = every_record(&fresh.records);
            let failed = operator::pause(&fresh.over(&unread))
                .unwrap_err()
                .to_string();
            assert_eq!(unread.faults_fired(), 1, "{rule}");
            assert_eq!(
                failed, "a store is unavailable",
                "{rule}: a read before any commit"
            );
            let rule = "a pause whose first read fails writes no row and attempts no commit";
            assert_eq!(every_record(&fresh.records), before, "{rule}");
            assert_eq!(unread.commit_attempts(), 0, "{rule}");
        }

        #[test]
        fn status_tells_five_states() {
            let mut stream = Stream::new("status_tells_five_states");
            let back = stream.between(2 * HOUR, 12 * HOUR);
            let pending = stream.between(1, 3);
            let kinds = [
                PortErrorKind::Unavailable,
                PortErrorKind::Refused,
                PortErrorKind::OutcomeUnknown,
            ];
            let kind = kinds[stream.index(kinds.len())];
            let scope =
                ScopeId::mint(Timestamp::from_millis(1), u128::from(stream.draw())).unwrap();
            let mut case = Case::new("five-states");
            let variants = [
                "quiet",
                "busy",
                "stale",
                "unreadable",
                "paused",
                "paused-busy",
            ];
            let mut lines = Vec::new();
            for (place, variant) in variants.iter().enumerate() {
                let (root, stores) = case.stores(variant);
                let records = &stores.records;
                let (at, cursors) = fleet(records, scope, &["ci"]);
                let mut source = cursors[0].clone();
                let mut held = Vec::new();
                if place == 1 || place == 5 {
                    for n in 0..pending {
                        held.push(Record::Event(event(
                            &source,
                            &format!("e{n}"),
                            at,
                            n.into(),
                        )));
                    }
                }
                if place == 2 {
                    source.checked_at = Some(earlier(at, back));
                }
                if place == 3 {
                    source.last_failure = Some(failure(at, kind));
                }
                if place >= 4 {
                    let mut store = Scope::store(at);
                    store.paused_at = Some(at);
                    held.push(Record::Scope(store));
                }
                held.push(Record::SourceCursor(source));
                put(records, held);
                drop(stores);
                let (code, out, err) = Case::run(&root, "status", None);
                assert_eq!(code, 0, "{variant}: {err}");
                let source = out.lines().nth(1).expect("a source line").to_owned();
                lines.push(source);
            }
            let words: Vec<&str> = lines.iter().map(|line| field(line, "state")).collect();
            let expected = ["quiet", "busy", "stale", "unreadable", "paused", "paused"];
            assert_eq!(words, expected, "each store prints its state");
            let distinct: std::collections::BTreeSet<&String> = lines[..5].iter().collect();
            assert_eq!(distinct.len(), 5, "the five source lines are distinct");
            let nameless = |line: &str| line.split(' ').skip(1).collect::<Vec<_>>().join(" ");
            let rule = "a source whose reads fail never prints as an idle one";
            assert_ne!(nameless(&lines[3]), nameless(&lines[0]), "{rule}");

            let empty = case.empty("empty");
            let (code, out, err) = Case::run(&empty, "status", None);
            assert_eq!(
                (code, out.as_str()),
                (1, ""),
                "a root with no store prints no fleet"
            );
            assert_eq!(err.lines().count(), 1, "one line on standard error");
            let rule = "the line names the command and holds no path";
            assert!(err.starts_with("tod status: "), "{rule}: {err}");
            let rule = "the line holds the fixed reason and its cause, and no path";
            assert_eq!(
                err,
                "tod status: the stores did not open: the blob store's adapter refused the store: NotDirectory\n",
                "{rule}"
            );
            assert!(!err.contains(empty.to_str().unwrap()), "{rule}: {err}");
            assert!(!err.contains("empty"), "{rule}: {err}");
            let stands = fs::symlink_metadata(&empty).map(|found| found.is_dir());
            assert_eq!(stands.ok(), Some(true), "the empty root stands");
            let entries = fs::read_dir(&empty).expect("the empty root is read");
            let names: Vec<OsString> = entries
                .map(|entry| entry.expect("an entry of the empty root").file_name())
                .collect();
            let rule = "a status of a root with no store leaves the root with no entry";
            assert_eq!(names, Vec::<OsString>::new(), "{rule}");
            let (bare, stores) = case.stores("no-source");
            drop(stores);
            let (code, out, _) = Case::run(&bare, "status", None);
            let rule = "a store with no cursor prints its header alone and exits 0";
            assert_eq!((code, out.lines().count()), (0, 1), "{rule}: {out}");
            assert_eq!(field(out.trim_end(), "sources"), "0", "{rule}");
            case.remove(&[scope]);
        }

        fn sqlite_pause_leaves_a_version_for_resume() -> Case {
            let mut case = Case::new("pause-version");
            for remaining in [1, 0, 2] {
                let (root, stores) = case.stores(&format!("remaining-{remaining}"));
                let scope = Scope::store(stores.records.now().unwrap());
                put(&stores.records, vec![Record::Scope(scope.clone())]);
                let version = i64::MAX - remaining;
                let db = root.join(stores::RECORDS).join(tod_store_sqlite::FILE_NAME);
                let db = rusqlite::Connection::open(db).unwrap();
                assert_eq!(
                    db.execute("UPDATE record SET version = ?1", [version])
                        .unwrap(),
                    1
                );
                drop(db);

                let key = Key::Scope(ScopeId::STORE);
                let (stores, (exit, out, err)) = Case::closed(&root, stores, "pause", None);
                if remaining < 2 {
                    assert_eq!(exit, 1, "pause with {remaining} versions left: {out}{err}");
                    assert!(out.is_empty());
                    assert_eq!(
                        err,
                        "tod pause: the store's scope has no version left for its resume\n"
                    );
                    let hash =
                        ContentHash::of(tod_core::records::AlertKind::Pause.text().as_bytes());
                    assert_eq!(stores.blobs.get(scope.compartment, &hash).unwrap(), None);
                    assert!(notes(&stores.records).is_empty());
                    assert_eq!(
                        record(&stores.records, key, as_scope),
                        (scope, version as u64)
                    );
                } else {
                    assert_eq!(exit, 0, "{err}");
                    let (paused, version) = record(&stores.records, key.clone(), as_scope);
                    assert!(paused.paused_at.is_some());
                    assert_eq!(version, i64::MAX as u64 - 1);
                    assert_eq!(notes(&stores.records).len(), 1);
                    let (stores, (exit, _, err)) = Case::closed(&root, stores, "resume", None);
                    assert_eq!(exit, 0, "{err}");
                    assert_eq!(
                        record(&stores.records, key, as_scope),
                        (scope, i64::MAX as u64)
                    );
                }
            }
            case
        }

        #[test]
        fn pause_status_and_resume() {
            let versions = sqlite_pause_leaves_a_version_for_resume();
            let mut stream = Stream::new("pause_status_and_resume");
            let pending = stream.between(1, 3);
            let back = stream.between(2 * HOUR, 12 * HOUR);
            let scope =
                ScopeId::mint(Timestamp::from_millis(1), u128::from(stream.draw())).unwrap();
            let ahead = stream.between(2 * HOUR, 12 * HOUR);
            let step = stream.between(1, HOUR / 2);
            let mut case = Case::new("pause");
            let (root, stores) = case.stores("store");
            drop(stores);
            let set = Timestamp::from_millis(host_millis() + ahead);
            let records = records_at(&root, set);
            let (at, cursors) = fleet(&records, scope, &["idle", "working"]);
            let rule = "the fixture sets the store's time hours ahead of the host's";
            assert_eq!(at, set, "{rule}");
            let created = earlier(at, back);
            let held = (0..pending)
                .map(|n| Record::Event(event(&cursors[1], &format!("e{n}"), created, n.into())));
            put(&records, held.collect());
            drop(records);
            let header = |out: &str| out.lines().next().expect("a header").to_owned();
            let onset = created.as_millis() + HOUR;
            let old = format!("alert kind=pending subject=working onset_ms={onset} recorded=yes");

            let (code, out, err) = Case::run(&root, "pause", None);
            assert_eq!((code, out.lines().count()), (0, 1), "{err}");
            let line = header(&out);
            let paused = millis(&line, "paused_at_ms");
            assert_eq!(
                millis(&line, "at_ms"),
                paused,
                "the pause takes the store's time"
            );
            let rule = "the pause's time is the store's, which the fixture set ahead of the host's";
            assert_eq!(paused, at.as_millis(), "{rule} by {ahead} ms");
            assert_eq!(
                (field(&line, "paused"), field(&line, "sources")),
                ("yes", "-")
            );

            let (code, out, err) = Case::run(&root, "status", None);
            assert_eq!(code, 0, "{err}");
            let lines: Vec<&str> = out.lines().collect();
            assert_eq!(
                lines.len(),
                5,
                "the header, two sources, the pause and the old work: {out}"
            );
            assert_eq!(field(lines[0], "paused"), "yes");
            assert_eq!(millis(lines[0], "paused_at_ms"), paused);
            for line in &lines[1..3] {
                assert_eq!(field(line, "state"), "paused");
            }
            let alert = format!("alert kind=pause subject=store onset_ms={paused} recorded=yes");
            assert_eq!(lines[3], alert);
            let rule =
                "a status run under a pause records the old work of a source that reads paused";
            assert_eq!(lines[4], old, "{rule}");

            let (code, out, err) = Case::run(&root, "resume", None);
            assert_eq!((code, out.lines().count()), (0, 1), "{err}");
            let line = header(&out);
            assert!(millis(&line, "at_ms") >= paused);
            let lifted = (
                field(&line, "paused"),
                field(&line, "paused_at_ms"),
                field(&line, "sources"),
            );
            assert_eq!(lifted, ("no", "-", "-"));
            let (code, out, err) = Case::run(&root, "status", None);
            assert_eq!(code, 0, "{err}");
            let lines: Vec<&str> = out.lines().collect();
            assert_eq!(
                lines.len(),
                4,
                "the header, two sources and the old work: {out}"
            );
            assert_eq!(field(lines[0], "paused"), "no");
            let states: Vec<&str> = lines[1..3]
                .iter()
                .map(|line| field(line, "state"))
                .collect();
            assert_eq!(states, ["quiet", "busy"]);
            assert_eq!(lines[3], old, "the old work's alert stays recorded");

            let (code, out, _) = Case::run(&root, "pause", None);
            assert_eq!(code, 0);
            let again = millis(&header(&out), "paused_at_ms");
            assert_eq!(
                again,
                at.as_millis(),
                "the pause after the resume takes the store's time"
            );
            let moved = later(at, step);
            let records = records_at(&root, moved);
            assert_eq!(
                records.now(),
                Ok(moved),
                "the fixture moves the store's time on"
            );
            assert_eq!(
                records.commit(Transaction::new()),
                Ok(()),
                "the clock mark rises"
            );
            drop(records);
            let (code, out, err) = Case::run(&root, "pause", None);
            assert_eq!(code, 0, "a second pause exits 0: {err}");
            let line = header(&out);
            assert_eq!(
                millis(&line, "paused_at_ms"),
                again,
                "it prints the stored time"
            );
            assert!(millis(&line, "at_ms") >= again);
            let rule = "a pause while paused prints the stored time beside the store's time";
            assert_eq!(
                millis(&line, "at_ms"),
                moved.as_millis(),
                "{rule}, {step} ms later"
            );
            let (code, out, err) = Case::run(&root, "status", None);
            assert_eq!(code, 0, "{err}");
            let alert = format!("alert kind=pause subject=store onset_ms={again} recorded=yes");
            let rule = "the second pause's alert reads as recorded";
            assert_eq!(out.lines().nth(3), Some(alert.as_str()), "{rule}");
            assert_eq!(out.lines().last(), Some(old.as_str()), "{rule}");
            case.remove(&[scope]);
            versions.remove(&[]);
        }

        #[test]
        fn status_twice_records_once() {
            let mut stream = Stream::new("status_twice_records_once");
            let back = stream.between(2 * HOUR, 12 * HOUR);
            let scope =
                ScopeId::mint(Timestamp::from_millis(1), u128::from(stream.draw())).unwrap();
            let mut case = Case::new("twice");
            let (root, stores) = case.stores("store");
            let (at, mut cursors) = fleet(&stores.records, scope, &["drained", "held", "late"]);
            let checked = earlier(at, back);
            cursors[0].pending_alert_at = Some(checked);
            cursors[2].checked_at = Some(checked);
            let held = vec![
                Record::SourceCursor(cursors[0].clone()),
                Record::SourceCursor(cursors[2].clone()),
                Record::Event(event(&cursors[1], "old", checked, 1)),
            ];
            put(&stores.records, held);
            drop(stores);
            let onset = checked.as_millis() + HOUR;
            let alert = format!("alert kind=stale subject=late onset_ms={onset} recorded=yes");
            let old = format!("alert kind=pending subject=held onset_ms={onset} recorded=yes");
            let mut noted = Vec::new();
            for run in 0..2 {
                let (code, out, err) = Case::run(&root, "status", None);
                assert_eq!(code, 0, "run {run}: {err}");
                assert_eq!(out.lines().last(), Some(alert.as_str()), "run {run}");
                let lines: Vec<&str> = out.lines().collect();
                let rule = "the old work of a source that is not stale is recorded as well";
                assert_eq!(lines.len(), 6, "run {run}, {rule}: {out}");
                assert_eq!(field(lines[2], "state"), "busy", "run {run}, {rule}");
                assert_eq!(lines[4], old, "run {run}, {rule}");
                let stores = stores::open(&root).expect("the stores open");
                noted.push(stores.records.scan(RecordKind::Note).unwrap());
                drop(stores);
            }
            let rule = "the second status puts no note again: each note keeps its row at its first version";
            let versions: Vec<u64> = noted[0].iter().map(Versioned::version).collect();
            assert_eq!(versions, [1, 1], "{rule}");
            assert_eq!(noted[1], noted[0], "{rule}");
            let stores = stores::open(&root).expect("the stores open");
            let rule = "one note for the episode of each of the two alerts";
            assert_eq!(notes(&stores.records).len(), 2, "{rule}");
            let key = Key::SourceCursor(cursors[0].source.clone());
            let (drained, _) = record(&stores.records, key, as_cursor);
            let rule = "a status run raises for every source, so a stored onset with no backlog is emptied";
            assert_eq!(drained.pending_alert_at, None, "{rule}");
            drop(stores);
            case.remove(&[scope]);
        }

        #[test]
        fn cancel_cancels_what_the_task_owns() {
            let mut stream = Stream::new("cancel_cancels_what_the_task_owns");
            let draws: Vec<u128> = (0..7).map(|_| u128::from(stream.draw())).collect();
            let scope = ScopeId::mint(Timestamp::from_millis(1), draws[0]).unwrap();
            let mut case = Case::new("cancel");
            let (root, stores) = case.stores("store");
            let records = &stores.records;
            let (at, cursors) = fleet(records, scope, &["ci"]);
            let (task, wait) = task_with_wait(scope, at, draws[1]);
            let operation = operation_of(&task, at);
            let (mut child, _) = task_with_wait(scope, at, draws[2]);
            (child.parent_task, child.state) = (Some(task.id), TaskState::Pending);
            let (mut done, _) = task_with_wait(scope, at, draws[3]);
            done.state = TaskState::Done;
            let (mut cancelled, left_open) = task_with_wait(scope, at, draws[4]);
            cancelled.state = TaskState::Cancelled;
            let mut bound = event(&cursors[0], "held", at, draws[5]);
            (bound.task, bound.correlation_id) = (Some(task.id), Some(wait.correlation_id));
            let beside = ScopeId::mint(Timestamp::from_millis(1), draws[0] ^ 1).unwrap();
            let (bystander, standing) = task_with_wait(beside, at, draws[6]);
            let held = vec![
                Record::Task(task.clone()),
                Record::Wait(wait.clone()),
                Record::Operation(operation.clone()),
                Record::Task(child.clone()),
                Record::Task(done.clone()),
                Record::Task(cancelled.clone()),
                Record::Wait(left_open.clone()),
                Record::Event(bound),
                Record::Scope(scope_record(beside, at)),
                Record::Task(bystander),
                Record::Wait(standing),
            ];
            put(records, held);
            let before = every_record(records);
            let id = task.id.to_string();
            let (mut stores, (code, out, err)) = Case::closed(&root, stores, "cancel", Some(&id));
            let records = &stores.records;
            assert_eq!(code, 0, "{err}");
            assert_eq!(out, format!("task id={id} state=cancelled\n"));
            let (stored, _) = record(records, Key::Task(task.id), as_task);
            assert_eq!(stored.state, TaskState::Cancelled);
            let raised = task.fencing_token.successor();
            assert_eq!(Some(stored.fencing_token), raised, "the token is raised");
            let (settled, _) = record(records, Key::Wait(wait.correlation_id), as_wait);
            assert_eq!(
                settled.state,
                WaitState::Cancelled,
                "the open wait is cancelled"
            );
            let row = records.get(&Key::Operation(operation.id)).unwrap();
            assert_eq!(
                row,
                Some(Versioned::new(Record::Operation(operation), 1)),
                "the operation stands"
            );
            let (below, _) = record(records, Key::Task(child.id), as_task);
            assert_eq!(
                below.state,
                TaskState::Cancelled,
                "the child task is cancelled"
            );

            let after = every_record(records);
            let owned = [
                Key::Task(task.id),
                Key::Wait(wait.correlation_id),
                Key::Task(child.id),
            ];
            let traced = |row: &Versioned| match row.record() {
                Record::TraceEntry(entry) if entry.kind.as_str() == "cancel" => {
                    Some((entry.task, entry.inputs.clone(), row.version()))
                }
                _ => None,
            };
            let rest = |rows: &[Versioned]| -> Vec<Versioned> {
                let kept = rows
                    .iter()
                    .filter(|row| !owned.contains(&row.record().key()) && traced(row).is_none());
                kept.cloned().collect()
            };
            let rule = "a cancel leaves every row it does not own as stored, at its version";
            assert_eq!(rest(&after), rest(&before), "{rule}");
            assert_eq!(after.len(), before.len() + 2, "{rule}");
            let mut entries: Vec<_> = after.iter().filter_map(traced).collect();
            entries.sort();
            let mut want = [task.id, child.id].map(|id| (id, vec![Key::Task(id)], 1));
            want.sort();
            assert_eq!(
                entries, want,
                "one entry for each task that the cancel ends"
            );
            let unknown = TaskId::mint(at, draws[1] ^ 1).unwrap().to_string();
            let reasons = [
                (unknown, "no task stands at the id"),
                (done.id.to_string(), "the task is done"),
            ];
            for (refused, reason) in reasons {
                let ran;
                (stores, ran) = Case::closed(&root, stores, "cancel", Some(&refused));
                let (code, out, err) = ran;
                assert_eq!((code, out.as_str()), (1, ""), "{refused}");
                let line = format!("tod cancel: {refused}: {reason}\n");
                assert_eq!(err, line, "the error names the id and the reason");
                assert_eq!(
                    every_record(&stores.records),
                    after,
                    "the store is unchanged"
                );
            }
            assert_ne!(after, before);
            let again = cancelled.id.to_string();
            let (stores, (code, out, err)) = Case::closed(&root, stores, "cancel", Some(&again));
            let records = &stores.records;
            assert_eq!(code, 0, "a cancelled task cancels again: {err}");
            assert_eq!(out, format!("task id={again} state=cancelled\n"));
            let (closed, _) = record(records, Key::Wait(left_open.correlation_id), as_wait);
            assert_eq!(
                closed.state,
                WaitState::Cancelled,
                "the wait a crash left open"
            );
            let (code, out, _) = Case::run(&root, "cancel", Some(&id[..31]));
            assert_eq!((code, out.as_str()), (2, ""), "a prefix of the id is no id");
            drop(stores);
            case.remove(&[scope]);
        }

        #[test]
        fn a_word_over_a_store_at_a_newer_form_level_prints_both_numbers() {
            let mut case = Case::new("newer-level");
            let (root, stores) = case.stores("newer");
            drop(stores);
            let file = root.join(stores::RECORDS).join(tod_store_sqlite::FILE_NAME);
            let set = |statement: &str| {
                let connection = rusqlite::Connection::open(&file).expect("the store file");
                connection
                    .execute_batch(statement)
                    .expect("the planted number");
            };
            let task = "0123456789abcdef0123456789abcdef";
            let rows = [
                (
                    "UPDATE meta SET form_level = 4",
                    "form level",
                    (4, 3),
                    "UPDATE meta SET form_level = 3",
                ),
                (
                    "PRAGMA user_version = 5",
                    "layout",
                    (5, 4),
                    "PRAGMA user_version = 4",
                ),
            ];
            for (plant, number, (new, own), undo) in rows {
                set(plant);
                let clause = format!(
                    "the record store's {number} {new} is newer than this binary's {number} {own}"
                );
                for (word, id) in [
                    ("status", None),
                    ("pause", None),
                    ("resume", None),
                    ("cancel", Some(task)),
                ] {
                    let line = format!("tod {word}: the stores did not open: {clause}\n");
                    assert_eq!(
                        Case::run(&root, word, id),
                        (1, String::new(), line),
                        "{word}"
                    );
                }
                set(undo);
            }
            assert_eq!(Case::run(&root, "status", None).0, 0, "the undone store");
            case.remove(&[]);
        }

        #[test]
        fn tod_version_prints_the_build_and_the_levels() {
            let line = "version build=0.1.0 form_level=3 records_layout=4 spool_layout=1\n";
            assert_eq!(
                tod(words(&["version"])),
                (0, line.to_owned(), String::new())
            );
            let usage = "usage: tod version\n".to_owned();
            assert_eq!(tod(words(&["version", "x"])), (2, String::new(), usage));
        }

        #[test]
        fn tod_version_over_a_standard_output_with_no_reader_prints_one_line_at_status_1() {
            let (read, write) = std::io::pipe().expect("a pipe");
            drop(read);
            let output = Process::new(env!("CARGO_BIN_EXE_tod"))
                .arg("version")
                .stdin(std::process::Stdio::null())
                .stdout(write)
                .output()
                .expect("the binary runs");
            let err = String::from_utf8(output.stderr).unwrap();
            let failed = "tod version: standard output failed\n";
            assert_eq!((output.status.code(), err.as_str()), (Some(1), failed));
        }

        #[test]
        fn status_counts_unread_from_the_greater_of_the_cursor_and_the_acknowledged_position() {
            let at = Timestamp::from_millis(10 * HOUR);
            let memory = Memory::new(at);
            let scope = ScopeId::mint(at, 1).unwrap();
            let mut intake = cursor("intake", scope, at);
            intake.position = Position::new(6).unwrap();
            let mut triage = cursor("triage", scope, at);
            triage.position = Position::new(7).unwrap();
            let records = vec![
                Record::Scope(scope_record(scope, at)),
                Record::SourceCursor(intake),
                Record::SourceCursor(triage),
            ];
            put(&memory.records, records);
            let command = Command::Status {
                root: unused_root(),
            };
            let spooled = operator::Spooled {
                source: "intake".to_owned(),
                layout: 1,
                left: Some(100),
                range: Some("low"),
                last: Some(10),
                acked: Some(5),
                failed: None,
                failing_since_ms: None,
                form_level: 2,
                records_layout: 2,
            };
            let spool = |spooled: &operator::Spooled| {
                let ports = memory.ports(memory.records.worker());
                let beside = operator::Beside {
                    host: None,
                    service: None,
                    spooled: Some(spooled.clone()),
                };
                let (mut out, mut err) = (Vec::new(), Vec::new());
                let exit = operator::run_with(&command, &ports, &beside, &mut out, &mut err);
                let out = String::from_utf8(out).unwrap();
                assert_eq!((exit, err.as_slice()), (Exit::Ran, &b""[..]), "{out}");
                let lines: Vec<&str> = out
                    .lines()
                    .filter(|line| line.starts_with("spool "))
                    .collect();
                assert_eq!(lines.len(), 1, "{out}");
                lines[0].to_owned()
            };
            let line = |source: &str, unread: &str| {
                format!(
                    "spool source={source} layout=1 left=100 unread={unread} range=low \
                     append_failure_kind=- append_failure_age_ms=-"
                )
            };
            assert_eq!(
                spool(&spooled),
                line("intake", "4"),
                "the cursor stands above acked"
            );
            let behind = operator::Spooled {
                acked: Some(8),
                ..spooled.clone()
            };
            assert_eq!(
                spool(&behind),
                line("intake", "2"),
                "acked stands above the cursor"
            );
            let unacked = operator::Spooled {
                acked: None,
                ..spooled.clone()
            };
            assert_eq!(
                spool(&unacked),
                line("intake", "-"),
                "no acknowledged position"
            );
            let mut own = spooled.clone();
            own.source = "triage".to_owned();
            let mut list = Some(operator::Listing::default());
            list.as_mut().unwrap().triage = Some(own);
            let beside = operator::Beside {
                spooled: Some(behind),
                ..Default::default()
            };
            let (ports, mut out) = (memory.ports(memory.records.worker()), Vec::new());
            let exit = operator::run_over(&command, &ports, &beside, &list, &mut out, &mut vec![]);
            let out = String::from_utf8(out).unwrap();
            assert_eq!(exit, Exit::Ran, "{out}");
            assert!(out.contains(&line("triage", "3")), "{out}");
            let elsewhere = operator::Spooled {
                source: "elsewhere".to_owned(),
                ..spooled
            };
            assert_eq!(
                spool(&elsewhere),
                line("elsewhere", "-"),
                "no cursor of the source"
            );
        }

        #[test]
        fn usage_errors_print_nothing() {
            let mut stream = Stream::new("usage_errors_print_nothing");
            let id = TaskId::mint(
                Timestamp::from_millis(stream.between(0, 1 << 47)),
                u128::from(stream.draw()),
            );
            let id = id.unwrap().to_string();
            let place = stream.index(id.len());
            let mut bad = id.clone().into_bytes();
            bad[place] = b'g';
            let bad = String::from_utf8(bad).unwrap();
            let root = "p8-usage-no-root";
            let lines = [
                words(&[]),
                words(&["status"]),
                words(&["stats", root]),
                words(&["status", root, "extra"]),
                words(&["resume", root, &id]),
                words(&["cancel", root]),
                words(&["cancel", root, &bad]),
                words(&["cancel", root, &format!("{}A", &id[..31])]),
                words(&["cancel", root, &format!("{id}0")]),
                words(&["cancel", root, &format!(" {id}")]),
                words(&["cancel", root, &format!("{id}\n")]),
                words(&["STATUS", root]),
                vec![OsString::from_vec(vec![0xff]), OsString::from(root)],
                vec![
                    OsString::from("cancel"),
                    OsString::from(root),
                    OsString::from_vec(vec![0xc3; 32]),
                ],
            ];
            for line in lines {
                let (code, out, err) = tod(line.clone());
                assert_eq!((code, out.as_str()), (2, ""), "{line:?}");
                assert_eq!(err.lines().count(), 1, "{line:?}");
                let usage = format!("{}\n", tod::cli::USAGE);
                assert_eq!(err, usage, "the usage line: {line:?}");
            }
            let text = "usage: tod status|pause|resume <root> | tod cancel <root> <task id of 32 lowercase \
                        hexadecimal digits>";
            assert_eq!(
                tod::cli::USAGE,
                text,
                "the usage line names each command and the id's form"
            );
        }
    }
}
