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
use tod_core::ports::record_store::{
    CommitError, DueIndex, Expect, InMemoryRecordStore, IndexEntry, PageLimit, PendingSummary,
    Record, RecordKind, RecordStore, Transaction, Versioned,
};
use tod_core::ports::sandbox::InMemorySandbox;
use tod_core::ports::wiring::Ports;
use tod_core::records::{
    Alert, Authority, Budget, CancelRule, CompartmentId, ContentHash, CorrelationId, Cost,
    DeliveryId, DeliveryKey, DestinationId, EffectKind, Event, EventId, EventKind, IntakeFailure,
    Key, Note, Operation, OperationId, Position, Receipt, Scope, ScopeId, Serves, SourceCursor,
    SourceId, Task, TaskId, TaskState, Timestamp, Trigger, Wait, WaitState,
};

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

struct NoScan(InMemoryRecordStore, std::sync::Mutex<Option<Hook>>);

impl NoScan {
    fn over(handle: InMemoryRecordStore) -> Self {
        Self(handle, std::sync::Mutex::new(None))
    }

    fn before_commit(&self, hook: impl FnOnce() + Send + 'static) {
        *self.1.lock().unwrap() = Some(Box::new(hook));
    }
}

impl RecordStore for NoScan {
    fn now(&self) -> Result<Timestamp, PortError> {
        self.0.now()
    }

    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
        self.0.get(key)
    }

    fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
        panic!("a command scans the {kind:?} records")
    }

    fn event_by_delivery(&self, delivery: &DeliveryId) -> Result<Option<Versioned>, PortError> {
        self.0.event_by_delivery(delivery)
    }

    fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
        self.0.pending_event_summary(source)
    }

    fn pending_events_by_correlation(
        &self,
        correlation: CorrelationId,
        after: Option<EventId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.0
            .pending_events_by_correlation(correlation, after, limit)
    }

    fn open_waits_of_task(
        &self,
        task: TaskId,
        after: Option<CorrelationId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.0.open_waits_of_task(task, after, limit)
    }

    fn records_with(
        &self,
        entry: &IndexEntry,
        after: Option<&Key>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.0.records_with(entry, after, limit)
    }

    fn records_due(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.0.records_due(index, through, after, limit)
    }

    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        let hook = self.1.lock().unwrap().take();
        if let Some(hook) = hook {
            hook();
        }
        self.0.commit(transaction)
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
        Ports {
            record_store: Arc::new(NoScan::over(handle)),
            blob_store: self.blobs.clone(),
            clock: self.clock.clone(),
            entropy: self.entropy.clone(),
            intake: self.intake.clone(),
            destination: self.destination.clone(),
            sandbox: self.sandbox.clone(),
            compute: self.compute.clone(),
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
    dir: PathBuf,
    roots: Vec<PathBuf>,
}

impl Case {
    fn new(name: &str) -> Self {
        let tmp = Path::new(env!("CARGO_TARGET_TMPDIR"));
        let dir = tmp.join(format!("p8-{name}-{}", std::process::id()));
        DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .expect("a new case directory");
        let roots = Vec::new();
        Self { dir, roots }
    }

    fn stores(&mut self, name: &str) -> (PathBuf, stores::Stores) {
        let root = self.dir.join(name);
        let stores = stores::create(&root).expect("the two stores");
        self.roots.push(root.clone());
        (root, stores)
    }

    fn run(root: &Path, word: &str, id: Option<&str>) -> (i32, String, String) {
        let mut args = vec![OsString::from(word), root.as_os_str().to_owned()];
        args.extend(id.map(OsString::from));
        tod(args)
    }

    fn remove(self, scopes: &[ScopeId]) {
        let mut compartments: Vec<CompartmentId> = scopes
            .iter()
            .map(|scope| CompartmentId::of(*scope))
            .collect();
        compartments.push(CompartmentId::of(ScopeId::STORE));
        for root in &self.roots {
            stores::remove(root, &compartments).expect("the store files are removed by name");
        }
        fs::remove_dir(&self.dir).expect("the case directory is removed");
    }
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
            let records = vec![
                Record::Scope(scope_record(scope, at)),
                Record::SourceCursor(odd),
                Record::SourceCursor(busy),
                Record::Event(held),
            ];
            put(&memory.records, records);
            let handle = memory.records.worker();
            handle.kill_after(0);
            let command = Command::Status {
                root: unused_root(),
            };
            let (exit, out, err) = run(&memory.ports(handle), &command);
            assert_eq!(exit, Exit::Failed, "a refused alert record fails the run");
            assert_eq!(err.lines().count(), 1, "one line on standard error");
            let lines: Vec<&str> = out.lines().collect();
            assert_eq!(
                lines.len(),
                5,
                "the header, two sources and two alerts: {out}"
            );
            let now = memory.records.now().unwrap().as_millis();
            assert_eq!(
                millis(lines[0], "at_ms"),
                now,
                "the header takes the store's time"
            );
            assert_eq!(field(lines[0], "sources"), "2");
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
            assert_eq!(field(lines[3], "kind"), "stale");
            assert_eq!(
                field(lines[3], "subject"),
                name,
                "the subject prints escaped"
            );
            assert_eq!(field(lines[4], "kind"), "pending");
            assert_eq!(millis(lines[4], "onset_ms"), created.as_millis() + HOUR);
            for line in &lines[3..] {
                assert_eq!(field(line, "recorded"), "no", "no alert's record stands");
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
            for command in &commands {
                let (exit, _, err) = run(&memory.ports(memory.records.worker()), command);
                assert_eq!(exit, Exit::Ran, "{command:?}: {err}");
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
        }

        #[test]
        fn pause_and_its_alert_share_a_commit() {
            let mut stream = Stream::new("pause_and_its_alert_share_a_commit");
            let at = Timestamp::from_millis(stream.between(1, 1 << 47));
            let step = stream.between(1, HOUR);
            let memory = Memory::new(at);
            let handle = memory.records.worker();
            let paused = Header {
                at,
                paused_at: Some(at),
            };
            let pause = |handle: &InMemoryRecordStore| operator::pause(handle, &*memory.blobs);
            let alert = |expected| Alert::Pause {
                scope: ScopeId::STORE,
                onset: at,
                expected,
            };
            assert_eq!(pause(&handle), Ok(paused));
            assert_eq!(
                handle.commits(),
                1,
                "the pause and its alert are one commit"
            );
            let (store, version) = record(&memory.records, Key::Scope(ScopeId::STORE), as_scope);
            assert_eq!((store.paused_at, version), (Some(at), 1));
            let ids: Vec<_> = notes(&memory.records).iter().map(|note| note.id).collect();
            let rule = "the alert's note under the expected version 0";
            assert_eq!(ids, vec![alert(0).id().unwrap()], "{rule}");
            let text = alert(0).text().as_bytes();
            let compartment = CompartmentId::of(ScopeId::STORE);
            let stored = memory.blobs.get(compartment, &ContentHash::of(text));
            assert_eq!(
                stored.unwrap(),
                Some(text.to_vec()),
                "the alert's text stands"
            );

            let rule = "a pause while paused prints the stored time";
            assert_eq!(pause(&handle), Ok(paused), "{rule}");
            assert_eq!(handle.commits(), 1, "a pause while paused makes no commit");
            let resumed = Header {
                at,
                paused_at: None,
            };
            assert_eq!(operator::resume(&handle), Ok(resumed));
            assert_eq!(pause(&handle), Ok(paused), "a pause after a resume");
            assert_eq!(handle.commits(), 3);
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
            assert_eq!(pause(&handle), Ok(stored), "{rule}");
            assert_eq!(handle.commits(), 3, "{rule}");

            let raced = Memory::new(at);
            let racing = NoScan::over(raced.records.worker());
            let (peer, blobs) = (raced.records.worker(), raced.blobs.clone());
            let clock = raced.records.worker();
            racing.before_commit(move || {
                clock.advance(step);
                assert!(
                    operator::pause(&peer, &*blobs).is_ok(),
                    "the other pause lands"
                );
            });
            let won = Header {
                at: later(at, step),
                paused_at: Some(later(at, step)),
            };
            let rule = "a pause that loses to another reads again and prints the stored time";
            assert_eq!(operator::pause(&racing, &*raced.blobs), Ok(won), "{rule}");
            assert_eq!(notes(&raced.records).len(), 1, "{rule}");

            let taken = Memory::new(at);
            let first = alert(0).note(ScopeId::STORE, CompartmentId::of(ScopeId::STORE), at);
            put(&taken.records, vec![Record::Note(first.unwrap())]);
            let before = every_record(&taken.records);
            let handle = taken.records.worker();
            let refused = operator::pause(&handle, &*taken.blobs).unwrap_err();
            let rule = "a note at the alert's id ends the pause at once";
            assert_eq!(
                refused.to_string(),
                "a note stands at the alert's id",
                "{rule}"
            );
            assert_eq!(every_record(&taken.records), before, "{rule}");

            for malformed in 0..2 {
                let odd = Memory::new(at);
                let mut scope = Scope::store(at);
                if malformed == 0 {
                    scope.parent = Some(ScopeId::mint(at, 9).unwrap());
                } else {
                    scope.scope = ScopeId::mint(at, 9).unwrap();
                }
                scope.paused_at = Some(at);
                put(&odd.records, vec![Record::Scope(scope)]);
                let before = every_record(&odd.records);
                let handle = odd.records.worker();
                let rule = "a record at the store's scope key that is no store scope is refused";
                assert!(operator::pause(&handle, &*odd.blobs).is_err(), "{rule}");
                assert!(operator::resume(&handle).is_err(), "{rule}");
                assert_eq!(
                    every_record(&odd.records),
                    before,
                    "{rule}: nothing is written"
                );
            }

            let fresh = Memory::new(at);
            let other = fresh.records.worker();
            let rule = "a resume with no pause makes no commit";
            assert_eq!(operator::resume(&other), Ok(resumed), "{rule}");
            assert_eq!(other.commits(), 0, "{rule}");
            other.kill_after(0);
            let refused = operator::pause(&other, &*fresh.blobs);
            assert!(refused.is_err(), "the killed store refuses the commit");
            let rule = "neither record stands";
            assert_eq!(every_record(&fresh.records), Vec::new(), "{rule}");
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

            let empty = case.dir.join("empty");
            DirBuilder::new()
                .mode(0o700)
                .create(&empty)
                .expect("an empty root");
            let (code, out, err) = Case::run(&empty, "status", None);
            assert_eq!(
                (code, out.as_str()),
                (1, ""),
                "a root with no store prints no fleet"
            );
            assert_eq!(err.lines().count(), 1, "one line on standard error");
            let rule = "the line names the command and holds no path";
            assert!(err.starts_with("tod status: "), "{rule}: {err}");
            assert!(!err.contains(empty.to_str().unwrap()), "{rule}: {err}");
            assert!(!err.contains("empty"), "{rule}: {err}");
            fs::remove_dir(&empty).expect("the empty root is removed");
            case.remove(&[scope]);
        }

        #[test]
        fn pause_status_and_resume() {
            let mut stream = Stream::new("pause_status_and_resume");
            let pending = stream.between(1, 3);
            let scope =
                ScopeId::mint(Timestamp::from_millis(1), u128::from(stream.draw())).unwrap();
            let mut case = Case::new("pause");
            let (root, stores) = case.stores("store");
            let (at, cursors) = fleet(&stores.records, scope, &["idle", "working"]);
            let held = (0..pending)
                .map(|n| Record::Event(event(&cursors[1], &format!("e{n}"), at, n.into())));
            put(&stores.records, held.collect());
            drop(stores);
            let header = |out: &str| out.lines().next().expect("a header").to_owned();

            let (code, out, err) = Case::run(&root, "pause", None);
            assert_eq!((code, out.lines().count()), (0, 1), "{err}");
            let line = header(&out);
            let paused = millis(&line, "paused_at_ms");
            assert_eq!(
                millis(&line, "at_ms"),
                paused,
                "the pause takes the store's time"
            );
            assert_eq!(
                (field(&line, "paused"), field(&line, "sources")),
                ("yes", "-")
            );

            let (code, out, err) = Case::run(&root, "status", None);
            assert_eq!(code, 0, "{err}");
            let lines: Vec<&str> = out.lines().collect();
            assert_eq!(
                lines.len(),
                4,
                "the header, two sources and the pause: {out}"
            );
            assert_eq!(field(lines[0], "paused"), "yes");
            assert_eq!(millis(lines[0], "paused_at_ms"), paused);
            for line in &lines[1..3] {
                assert_eq!(field(line, "state"), "paused");
            }
            let alert = format!("alert kind=pause subject=store onset_ms={paused} recorded=yes");
            assert_eq!(lines[3], alert);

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
            assert_eq!(lines.len(), 3, "the header and two sources: {out}");
            assert_eq!(field(lines[0], "paused"), "no");
            let states: Vec<&str> = lines[1..].iter().map(|line| field(line, "state")).collect();
            assert_eq!(states, ["quiet", "busy"]);

            let (code, out, _) = Case::run(&root, "pause", None);
            assert_eq!(code, 0);
            let again = millis(&header(&out), "paused_at_ms");
            let (code, out, err) = Case::run(&root, "pause", None);
            assert_eq!(code, 0, "a second pause exits 0: {err}");
            let line = header(&out);
            assert_eq!(
                millis(&line, "paused_at_ms"),
                again,
                "it prints the stored time"
            );
            assert!(millis(&line, "at_ms") >= again);
            let (code, out, err) = Case::run(&root, "status", None);
            assert_eq!(code, 0, "{err}");
            let alert = format!("alert kind=pause subject=store onset_ms={again} recorded=yes");
            let rule = "the second pause's alert reads as recorded";
            assert_eq!(out.lines().last(), Some(alert.as_str()), "{rule}");
            case.remove(&[scope]);
        }

        #[test]
        fn status_twice_records_once() {
            let mut stream = Stream::new("status_twice_records_once");
            let back = stream.between(2 * HOUR, 12 * HOUR);
            let scope =
                ScopeId::mint(Timestamp::from_millis(1), u128::from(stream.draw())).unwrap();
            let mut case = Case::new("twice");
            let (root, stores) = case.stores("store");
            let (at, mut cursors) = fleet(&stores.records, scope, &["late"]);
            let checked = earlier(at, back);
            cursors[0].checked_at = Some(checked);
            put(
                &stores.records,
                vec![Record::SourceCursor(cursors[0].clone())],
            );
            drop(stores);
            let onset = checked.as_millis() + HOUR;
            let alert = format!("alert kind=stale subject=late onset_ms={onset} recorded=yes");
            for run in 0..2 {
                let (code, out, err) = Case::run(&root, "status", None);
                assert_eq!(code, 0, "run {run}: {err}");
                assert_eq!(out.lines().last(), Some(alert.as_str()), "run {run}");
            }
            let stores = stores::open(&root).expect("the stores open");
            assert_eq!(notes(&stores.records).len(), 1, "one note for the episode");
            drop(stores);
            case.remove(&[scope]);
        }

        #[test]
        fn cancel_cancels_what_the_task_owns() {
            let mut stream = Stream::new("cancel_cancels_what_the_task_owns");
            let draws: Vec<u128> = (0..5).map(|_| u128::from(stream.draw())).collect();
            let scope = ScopeId::mint(Timestamp::from_millis(1), draws[0]).unwrap();
            let mut case = Case::new("cancel");
            let (root, stores) = case.stores("store");
            let records = &stores.records;
            let (at, _) = fleet(records, scope, &[]);
            let (task, wait) = task_with_wait(scope, at, draws[1]);
            let operation = operation_of(&task, at);
            let (mut child, _) = task_with_wait(scope, at, draws[2]);
            (child.parent_task, child.state) = (Some(task.id), TaskState::Pending);
            let (mut done, _) = task_with_wait(scope, at, draws[3]);
            done.state = TaskState::Done;
            let (mut cancelled, left_open) = task_with_wait(scope, at, draws[4]);
            cancelled.state = TaskState::Cancelled;
            let held = vec![
                Record::Task(task.clone()),
                Record::Wait(wait.clone()),
                Record::Operation(operation.clone()),
                Record::Task(child.clone()),
                Record::Task(done.clone()),
                Record::Task(cancelled.clone()),
                Record::Wait(left_open.clone()),
            ];
            put(records, held);
            let before = every_record(records);
            let id = task.id.to_string();
            let (code, out, err) = Case::run(&root, "cancel", Some(&id));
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
            let unknown = TaskId::mint(at, draws[1] ^ 1).unwrap().to_string();
            let reasons = [
                (unknown, "no task stands at the id"),
                (done.id.to_string(), "the task is done"),
            ];
            for (refused, reason) in reasons {
                let (code, out, err) = Case::run(&root, "cancel", Some(&refused));
                assert_eq!((code, out.as_str()), (1, ""), "{refused}");
                let line = format!("tod cancel: {refused}: {reason}\n");
                assert_eq!(err, line, "the error names the id and the reason");
                assert_eq!(every_record(records), after, "the store is unchanged");
            }
            assert_ne!(after, before);
            let again = cancelled.id.to_string();
            let (code, out, err) = Case::run(&root, "cancel", Some(&again));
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
            }
        }
    }
}
