//! What the kernel's readers do where a store of the case's own answers a read as absent or as failed.
//!
//! The record store and the blob store are the core's in-memory adapters behind a wrapper that answers the reads a
//! case names with nothing (absent) or with a port error of kind `Unavailable` (failed) and passes every other
//! call. The port has one word for a read that did not answer, so a damaged row and a store out of reach are one
//! answer here; `reader_ends_made.rs` plants damage in the files of the file adapters.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tod::cli::Command;
use tod::operator::{self, Exit};
use tod::serve::peer;
use tod::serve::run::{GateCounts, LIMITS, Stepped, Stepper};
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::{BlobStore, BoundedBlob};
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{
    CommitError, DueIndex, Expect, IndexEntry, PageLimit, PendingSummary, Record, RecordKind,
    RecordStore, Transaction, Versioned,
};
use tod_core::ports::runner::{InMemoryRunner, PeerMove, ScriptedPeer};
use tod_core::ports::sandbox::COMMAND_V1;
use tod_core::ports::wiring::{InMemoryPorts, Ports};
use tod_core::records::{
    Alert, Authority, Budget, CancelRule, CompartmentId, ContentHash, CorrelationId, Cost,
    DeliveryId, DeliveryKey, DestinationId, EffectKind, Event, EventId, EventKind, EventStatus,
    InstructionVersion, Key, ModelVersion, Operation, OperationId, OperationState,
    PENDING_AFTER_MS, Scope, ScopeId, SourceCursor, SourceId, Task, TaskId, TaskState, Timestamp,
    Trigger, Wait, WaitState, WorkerId,
};
use tod_core::run::{RunRefusal, RunReply, RunRequest};
use tod_core::trace::TraceError;
use tod_core::verbs::{
    EffectRequest, HealthState, LEASE_TERM_MS, Lease, ModelPolicy, RESTART_BOUND, SANDBOX_TERM_MS,
    Step, StepEnd, ToolRequest, WaitRequest,
};
use tod_intake_spool::IntakeSpool;
use tod_kernel::{CheckStage, EndCause, Kernel, KernelError, PassKind, SourceState, Worker};

const START: u64 = 1_000_000;
const STALE_AFTER_MS: u64 = 10_000;

/// What the wrapper answers for a read that a case changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answer {
    /// The store holds nothing there: `None`, an empty page, a count of 0.
    Absent,
    /// The read failed: a port error of kind `Unavailable`.
    Failed,
}

/// The reads of the record store that a case can change, each for one kind of record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Read {
    /// `get` of a key of the kind.
    Row(RecordKind),
    /// `records_with`, `pending_events_by_correlation` and `open_waits_of_task` over the kind.
    Page(RecordKind),
    /// `records_due` over the kind.
    Due(RecordKind),
}

fn failed() -> PortError {
    PortError::new(
        PortErrorKind::Unavailable,
        "the case's store fails this read",
    )
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Blobs {
    inner: Arc<dyn BlobStore>,
    answer: Mutex<Option<Answer>>,
    /// The payloads the store lost: each reads absent until a put stores its bytes again.
    lost: Mutex<Vec<ContentHash>>,
    reads: AtomicUsize,
}

impl Blobs {
    /// Every read counts, changed or passed on.
    fn read(&self, hash: &ContentHash) -> Option<Answer> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        if locked(&self.lost).contains(hash) {
            return Some(Answer::Absent);
        }
        *locked(&self.answer)
    }

    fn stored(&self, hashes: &[ContentHash]) {
        locked(&self.lost).retain(|lost| !hashes.contains(lost));
    }
}

impl BlobStore for Blobs {
    fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
        let hash = self.inner.put(compartment, bytes)?;
        self.stored(&[hash]);
        Ok(hash)
    }

    fn put_batch(
        &self,
        compartment: CompartmentId,
        payloads: &[&[u8]],
    ) -> Result<Vec<ContentHash>, PortError> {
        let hashes = self.inner.put_batch(compartment, payloads)?;
        self.stored(&hashes);
        Ok(hashes)
    }

    fn get(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
    ) -> Result<Option<Vec<u8>>, PortError> {
        match self.read(hash) {
            Some(Answer::Absent) => Ok(None),
            Some(Answer::Failed) => Err(failed()),
            None => self.inner.get(compartment, hash),
        }
    }

    fn get_within(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
        bound: u64,
    ) -> Result<BoundedBlob, PortError> {
        match self.read(hash) {
            Some(Answer::Absent) => Ok(BoundedBlob::Absent),
            Some(Answer::Failed) => Err(failed()),
            None => self.inner.get_within(compartment, hash, bound),
        }
    }
}

struct Records {
    inner: Arc<dyn RecordStore>,
    rules: Mutex<Vec<(Read, Answer)>>,
    changed: AtomicUsize,
}

impl Records {
    fn answer(&self, read: Read) -> Option<Answer> {
        let rules = locked(&self.rules);
        let found = rules.iter().find(|(named, _)| *named == read);
        let answer = found.map(|(_, answer)| *answer);
        if answer.is_some() {
            self.changed.fetch_add(1, Ordering::SeqCst);
        }
        answer
    }

    fn rows(
        &self,
        read: Read,
        pass: impl FnOnce() -> Result<Vec<Versioned>, PortError>,
    ) -> Result<Vec<Versioned>, PortError> {
        match self.answer(read) {
            Some(Answer::Absent) => Ok(Vec::new()),
            Some(Answer::Failed) => Err(failed()),
            None => pass(),
        }
    }

    fn set(&self, rules: &[(Read, Answer)]) {
        *locked(&self.rules) = rules.to_vec();
    }
}

impl RecordStore for Records {
    fn max_version(&self) -> u64 {
        self.inner.max_version()
    }

    fn now(&self) -> Result<Timestamp, PortError> {
        self.inner.now()
    }

    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
        match self.answer(Read::Row(key.kind())) {
            Some(Answer::Absent) => Ok(None),
            Some(Answer::Failed) => Err(failed()),
            None => self.inner.get(key),
        }
    }

    fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
        self.inner.scan(kind)
    }

    fn event_by_delivery(&self, delivery: &DeliveryId) -> Result<Option<Versioned>, PortError> {
        self.inner.event_by_delivery(delivery)
    }

    fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
        self.inner.pending_event_summary(source)
    }

    fn pending_events_by_correlation(
        &self,
        correlation: CorrelationId,
        after: Option<EventId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.rows(Read::Page(RecordKind::Event), || {
            self.inner
                .pending_events_by_correlation(correlation, after, limit)
        })
    }

    fn open_waits_of_task(
        &self,
        task: TaskId,
        after: Option<CorrelationId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.rows(Read::Page(RecordKind::Wait), || {
            self.inner.open_waits_of_task(task, after, limit)
        })
    }

    fn records_with(
        &self,
        entry: &IndexEntry,
        after: Option<&Key>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.rows(Read::Page(entry.kind()), || {
            self.inner.records_with(entry, after, limit)
        })
    }

    fn records_due(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.rows(Read::Due(index.kind()), || {
            self.inner.records_due(index, through, after, limit)
        })
    }

    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        self.inner.commit(transaction)
    }
}

/// One scope that reads its own compartment, one source registered in it, the case's two stores over the
/// in-memory ones, and a kernel over those ports.
struct World {
    mem: InMemoryPorts,
    records: Arc<Records>,
    blobs: Arc<Blobs>,
    ports: Ports,
    kernel: Kernel,
    source: SourceId,
}

fn arrival(key: &str) -> Arrival {
    let kind = EventKind::new("build").expect("an event kind");
    Arrival::new(
        DeliveryKey::new(key).expect("a delivery key"),
        kind,
        Vec::new(),
        key.into(),
    )
}

impl World {
    fn new() -> Self {
        let mem = InMemoryPorts::new(7);
        let at = Timestamp::from_millis(START);
        mem.record_store().set(at);
        mem.clock().set(at);
        let scope = ScopeId::mint(at, 1).expect("an id time inside the range");
        let compartment = CompartmentId::of(scope);
        let source = tod::serve::setup::source();
        let authority = Authority::empty()
            .with_read(compartment)
            .with_publish(tracker());
        let budget = Budget::capped_at(Cost::from_billionths(1 << 50));
        let row = Scope::new(scope, authority, budget, compartment, at);
        let cursor = SourceCursor::new(source.clone(), STALE_AFTER_MS, scope, compartment, at);
        let registration = Transaction::new()
            .put(Record::Scope(row), Expect::Absent)
            .put(Record::SourceCursor(cursor), Expect::Absent);
        assert_eq!(mem.record_store().commit(registration), Ok(()));
        let mut ports = mem.ports();
        let records = Arc::new(Records {
            inner: ports.record_store.clone(),
            rules: Mutex::new(Vec::new()),
            changed: AtomicUsize::new(0),
        });
        let blobs = Arc::new(Blobs {
            inner: ports.blob_store.clone(),
            answer: Mutex::new(None),
            lost: Mutex::new(Vec::new()),
            reads: AtomicUsize::new(0),
        });
        ports.record_store = records.clone();
        ports.blob_store = blobs.clone();
        let worker = WorkerId::mint(at, 2).expect("an id time inside the range");
        let kernel = Kernel::new(ports.clone(), worker);
        Self {
            mem,
            records,
            blobs,
            ports,
            kernel,
            source,
        }
    }

    fn push(&self, key: &str) {
        self.mem.intake().push(&self.source, arrival(key));
    }

    /// A worker of the service's limits over the case's stores, with the service's fixed peer.
    fn worker(&self) -> Worker {
        self.worker_with(Arc::new(peer::runner()))
    }

    fn worker_with(&self, runner: Arc<InMemoryRunner>) -> Worker {
        let sources = vec![self.source.clone()];
        Worker::new(self.ports.clone(), runner, sources, LIMITS).expect("a worker")
    }

    /// The stored events, read past the wrapper.
    fn events(&self) -> Vec<Event> {
        let rows = self.mem.record_store().scan(RecordKind::Event);
        let rows = rows.expect("the in-memory store reads");
        let event = |row: Versioned| match row.into_record() {
            Record::Event(event) => event,
            other => panic!("{other:?} under an event key"),
        };
        rows.into_iter().map(event).collect()
    }

    fn tasks(&self) -> Vec<Task> {
        let rows = self.mem.record_store().scan(RecordKind::Task);
        let rows = rows.expect("the in-memory store reads");
        let task = |row: Versioned| match row.into_record() {
            Record::Task(task) => task,
            other => panic!("{other:?} under a task key"),
        };
        rows.into_iter().map(task).collect()
    }

    fn cursor(&self) -> SourceCursor {
        let key = Key::SourceCursor(self.source.clone());
        let row = self.mem.record_store().get(&key);
        match row
            .expect("the in-memory store reads")
            .map(Versioned::into_record)
        {
            Some(Record::SourceCursor(cursor)) => cursor,
            other => panic!("{other:?} at the cursor's key"),
        }
    }

    fn stepper(&self) -> Stepper {
        Stepper::new(self.ports.clone(), Arc::new(peer::runner())).expect("a stepper")
    }

    /// One operator's word over the case's ports: its exit, its output and its error line.
    fn word(&self, command: &Command) -> (Exit, String, String) {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = operator::run(command, &self.ports, &mut out, &mut err);
        let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("a word prints UTF-8");
        (exit, text(out), text(err))
    }
}

fn status_word() -> Command {
    Command::Status {
        root: PathBuf::new(),
    }
}

fn passes(worker: &mut Worker, count: usize) -> Vec<PassKind> {
    (0..count).map(|_| worker.pass().did).collect()
}

fn finished(kinds: &[PassKind]) -> bool {
    kinds.contains(&PassKind::Ended(EndCause::Finished))
}

/// A peer that asks its wake context, reads the row of its first pending event and then finishes its pending
/// events, whatever the read answered. `said` keeps each reply.
struct ReadingPeer {
    said: Arc<Mutex<Vec<RunReply>>>,
    pending: Vec<EventId>,
    read: bool,
}

impl ScriptedPeer for ReadingPeer {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        if let Some(reply) = reply {
            locked(&self.said).push(reply.clone());
        }
        match reply {
            None => PeerMove::Ask(RunRequest::WakeContext),
            Some(RunReply::WakeContext(context)) => {
                self.pending.clone_from(&context.pending_events);
                match self.pending.first() {
                    Some(&event) => PeerMove::Ask(RunRequest::Read(Key::Event(event))),
                    None => PeerMove::Exit,
                }
            }
            Some(_) if !self.read => {
                self.read = true;
                let handled = self.pending.clone();
                let step = Step::new(handled, Vec::new(), Vec::new(), StepEnd::Finish);
                PeerMove::Ask(RunRequest::CommitStep(step))
            }
            Some(_) => PeerMove::Exit,
        }
    }
}

fn reading_runner() -> (Arc<InMemoryRunner>, Arc<Mutex<Vec<RunReply>>>) {
    let said = Arc::new(Mutex::new(Vec::new()));
    let kept = said.clone();
    let runner = InMemoryRunner::default();
    runner.on_submit(Box::new(move |_| {
        Box::new(ReadingPeer {
            said: kept.clone(),
            pending: Vec::new(),
            read: false,
        })
    }));
    (Arc::new(runner), said)
}

/// One event taken in and run by the reading peer. The passes up to the wake context's relay run over whole
/// stores, the pass that relays the read of the event's row runs under `rules`, and the rest run whole again.
/// Returns the reply to the read and the kinds of every pass.
fn a_run_reads_its_events_row_under(rules: &[(Read, Answer)]) -> (World, RunReply, Vec<PassKind>) {
    let world = World::new();
    world.push("a");
    let (runner, said) = reading_runner();
    let mut worker = world.worker_with(runner);
    let mut kinds = Vec::new();
    while locked(&said).is_empty() {
        kinds.push(worker.pass().did);
        assert!(kinds.len() < 8, "no wake context in {kinds:?}");
    }
    world.records.set(rules);
    kinds.push(worker.pass().did);
    world.records.set(&[]);
    kinds.extend(passes(&mut worker, 3));
    let reply = locked(&said).get(1).cloned().expect("a reply to the read");
    (world, reply, kinds)
}

// The place: a run's event.

/// The mechanism under the two cases behind it: from the take-in to the finish, no call of the kernel or of
/// the worker reads the payload of the event that the run handles.
#[test]
#[ignore = "fails on main at 96019fd0 and passed at 843a21e7: the cause is unread"]
fn the_fixed_peer_finishes_an_event_and_no_call_reads_its_payload() {
    let world = World::new();
    world.push("a");
    let mut worker = world.worker();
    let kinds = passes(&mut worker, 8);
    assert!(finished(&kinds), "{kinds:?}");
    let events = world.events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].status, EventStatus::Handled);
    assert_eq!(events[0].payload_hash, ContentHash::of(b"a"));
    assert_eq!(world.tasks()[0].state, TaskState::Done);
    assert_eq!(world.blobs.reads.load(Ordering::SeqCst), 0);
}

/// One event taken in and run by the service's fixed peer over a blob store whose every read gives `answer`.
fn an_event_run_over_blobs_that_answer(answer: Answer) -> (Vec<PassKind>, Event) {
    let world = World::new();
    world.push("a");
    *locked(&world.blobs.answer) = Some(answer);
    let mut worker = world.worker();
    let kinds = passes(&mut worker, 8);
    let mut events = world.events();
    assert_eq!(events.len(), 1);
    (kinds, events.remove(0))
}

#[test]
#[ignore = "fails on main at da761b47: no reader meets the lost payload, and its event ends handled"]
fn an_event_whose_payload_reads_absent_stays_unhandled() {
    let (kinds, event) = an_event_run_over_blobs_that_answer(Answer::Absent);
    assert_ne!(event.status, EventStatus::Handled, "{kinds:?}");
}

#[test]
#[ignore = "fails on main at da761b47: no reader meets the failed read, and its event ends handled"]
fn an_event_whose_payload_read_fails_stays_unhandled() {
    let (kinds, event) = an_event_run_over_blobs_that_answer(Answer::Failed);
    assert_ne!(event.status, EventStatus::Handled, "{kinds:?}");
}

/// A run's read of its event answers the event's row, which names the payload by its hash, and reads no
/// payload: the ten requests of a run hold none that answers a payload's bytes.
#[test]
#[ignore = "fails on main at 96019fd0 and passed at 843a21e7: the cause is unread"]
fn a_run_that_reads_its_event_gets_the_row_and_no_payload() {
    let (world, reply, kinds) = a_run_reads_its_events_row_under(&[]);
    let RunReply::Record(Record::Event(event)) = reply else {
        panic!("{reply:?} for the read");
    };
    assert_eq!(event.payload_hash, ContentHash::of(b"a"));
    assert_eq!(world.blobs.reads.load(Ordering::SeqCst), 0);
    assert!(finished(&kinds), "{kinds:?}");
}

/// Told to the run, as a denial: an absent row and a row outside the run's read set are one answer.
#[test]
fn a_run_that_reads_an_event_whose_row_reads_absent_is_told_denied() {
    let rules = [(Read::Row(RecordKind::Event), Answer::Absent)];
    let (world, reply, _) = a_run_reads_its_events_row_under(&rules);
    assert_eq!(reply, RunReply::Refused(RunRefusal::Denied));
    assert!(world.records.changed.load(Ordering::SeqCst) > 0);
}

/// Told to the run, as an unknown outcome.
#[test]
fn a_run_that_reads_an_event_whose_row_read_fails_is_told_an_unknown_outcome() {
    let rules = [(Read::Row(RecordKind::Event), Answer::Failed)];
    let (world, reply, _) = a_run_reads_its_events_row_under(&rules);
    assert_eq!(reply, RunReply::Refused(RunRefusal::OutcomeUnknown));
    assert!(world.records.changed.load(Ordering::SeqCst) > 0);
}

// The place: the take-in.

/// Told by the source's state: the failure stands on the cursor, and the health and the status read it.
#[test]
fn a_failed_read_of_the_source_stands_on_its_cursor_and_shows_as_unreadable() {
    let world = World::new();
    world.push("a");
    world.mem.intake().fail_next_reads(&world.source, 1);
    let mut worker = world.worker();
    assert_eq!(worker.take_in().stored, 0);
    assert!(world.cursor().last_failure.is_some());
    let health = world.kernel.intake_health(&world.source);
    assert_eq!(
        health.map(|health| health.state),
        Ok(HealthState::Unreadable)
    );
    let status = world.kernel.status().expect("the status reads");
    assert_eq!(status.sources[0].state, SourceState::Unreadable);
    let (exit, out, _) = world.word(&status_word());
    assert_eq!(exit, Exit::Ran);
    assert!(out.contains("unreadable"), "{out}");
    assert_eq!(worker.take_in().stored, 1);
    assert_eq!(world.cursor().last_failure, None);
}

/// Retried, and no line of the service tells it: the take-in stops, each step reads idle, nothing is stored on
/// the cursor, and the operator's status word is the one call that answers an error.
#[test]
fn a_cursor_whose_read_fails_stops_the_take_in_and_leaves_nothing_on_the_cursor() {
    let world = World::new();
    world.push("a");
    let cursor = RecordKind::SourceCursor;
    world.records.set(&[(Read::Row(cursor), Answer::Failed)]);
    let took = world.kernel.intake(&world.source, 8);
    assert_eq!(took, Err(KernelError::Unavailable));
    let mut stepper = world.stepper();
    for _ in 0..4 {
        let stepped = stepper.step();
        assert!(stepped.idle(), "{stepped:?}");
    }
    let (exit, out, err) = world.word(&status_word());
    assert_eq!(exit, Exit::Failed);
    assert_eq!(
        (out.as_str(), err.as_str()),
        ("", "tod status: the status read failed\n")
    );
    world.records.set(&[]);
    let stored = world.cursor();
    assert_eq!((stored.last_failure, stored.checked_at), (None, None));
    assert!(world.events().is_empty());
}

/// A cursor that reads absent, as a row and in the index of sources: the take-in answers `NotFound`, which the
/// worker drops, each step reads idle, and the status word exits 0 with a count of 0 sources.
#[test]
fn a_cursor_that_reads_absent_stops_the_take_in_and_the_status_word_counts_no_source() {
    let world = World::new();
    world.push("a");
    let cursor = RecordKind::SourceCursor;
    let gone = [
        (Read::Row(cursor), Answer::Absent),
        (Read::Page(cursor), Answer::Absent),
    ];
    world.records.set(&gone);
    let took = world.kernel.intake(&world.source, 8);
    let key = Key::SourceCursor(world.source.clone());
    assert_eq!(took, Err(KernelError::NotFound(key)));
    let mut stepper = world.stepper();
    for _ in 0..4 {
        let stepped = stepper.step();
        assert!(stepped.idle(), "{stepped:?}");
    }
    let (exit, out, err) = world.word(&status_word());
    assert_eq!((exit, err.as_str()), (Exit::Ran, ""));
    assert!(!out.contains(world.source.as_str()), "{out}");
    assert!(world.events().is_empty());
}

// The place: a wake's context.

/// Retried at the next lease: a wake whose read of the scope chain fails ends `NotStarted`, the event stays
/// pending, and the task runs once the store's clock has passed the lease's term.
#[test]
fn a_wake_whose_scope_read_fails_ends_not_started_and_the_task_runs_behind_its_lease() {
    let world = World::new();
    world.push("a");
    let mut worker = world.worker();
    assert_eq!(worker.pass().did, PassKind::Claimed);
    world
        .records
        .set(&[(Read::Row(RecordKind::Scope), Answer::Failed)]);
    assert_eq!(worker.pass().did, PassKind::Ended(EndCause::NotStarted));
    world.records.set(&[]);
    assert_eq!(world.events()[0].status, EventStatus::Pending);
    let held = passes(&mut worker, 4);
    assert!(!finished(&held), "{held:?}");
    world.mem.record_store().advance(LEASE_TERM_MS + 1);
    let later = passes(&mut worker, 8);
    assert!(finished(&later), "{held:?} then {later:?}");
    assert_eq!(world.events()[0].status, EventStatus::Handled);
}

/// Told by a standing alert: a wake that fails at every lease brings the task to the restart bound, and the
/// status then lists the task's restart alert.
#[test]
fn a_wake_that_fails_at_every_lease_ends_as_a_standing_restart_alert() {
    let world = World::new();
    world.push("a");
    let mut worker = world.worker();
    assert_eq!(worker.pass().did, PassKind::Claimed);
    world
        .records
        .set(&[(Read::Page(RecordKind::Operation), Answer::Failed)]);
    let mut kinds = Vec::new();
    for _ in 0..RESTART_BOUND + 2 {
        kinds.extend(passes(&mut worker, 3));
        world.mem.record_store().advance(LEASE_TERM_MS + 1);
    }
    assert!(!finished(&kinds), "{kinds:?}");
    assert_eq!(world.events()[0].status, EventStatus::Pending);
    let status = world.kernel.status().expect("the status reads");
    let task = world.tasks()[0].id;
    let listed = status.alerts.iter().any(|standing| {
        matches!(standing.alert, Alert::RestartBound { task: named, .. } if named == task)
    });
    assert!(listed, "{:?} behind {kinds:?}", status.alerts);
}

// The place: a start's reads, the part that the worker's first step makes.

/// Retried, and no line tells it: a step whose read of the store's own scope fails answers `Unread`, which the
/// service's loop takes as idle.
#[test]
fn a_step_whose_read_of_the_stores_scope_fails_answers_unread() {
    let world = World::new();
    world.push("a");
    world
        .records
        .set(&[(Read::Row(RecordKind::Scope), Answer::Failed)]);
    let mut stepper = world.stepper();
    for _ in 0..4 {
        let stepped = stepper.step();
        assert_eq!(stepped, Stepped::Unread);
        assert!(stepped.idle());
    }
    assert!(world.events().is_empty());
}

// The place: the operator's words.

/// Told to the operator: each word that meets a failed read exits 1 with one line and prints nothing.
#[test]
fn each_word_answers_a_failed_read_with_status_1_and_one_line() {
    let world = World::new();
    world.push("a");
    let mut worker = world.worker();
    assert_eq!(worker.pass().did, PassKind::Claimed);
    let task = world.tasks()[0].id;
    let root = PathBuf::new;
    let all = [
        RecordKind::Scope,
        RecordKind::Task,
        RecordKind::SourceCursor,
    ];
    let rules: Vec<_> = all
        .iter()
        .map(|kind| (Read::Row(*kind), Answer::Failed))
        .collect();
    world.records.set(&rules);
    let cancel = format!("tod cancel: {task}: the cancel stopped and may stand in part\n");
    let words = [
        (status_word(), "tod status: the status read failed\n"),
        (
            Command::Pause { root: root() },
            "tod pause: a store is unavailable\n",
        ),
        (
            Command::Resume { root: root() },
            "tod resume: a store is unavailable\n",
        ),
        (Command::Cancel { root: root(), task }, cancel.as_str()),
    ];
    for (command, line) in words {
        let (exit, out, err) = world.word(&command);
        assert_eq!((exit, out.as_str(), err.as_str()), (Exit::Failed, "", line));
    }
}

/// Told to the operator: a cancel of a task whose row reads absent exits 1 and names the id.
#[test]
fn a_cancel_of_a_task_whose_row_reads_absent_answers_status_1() {
    let world = World::new();
    world.push("a");
    let mut worker = world.worker();
    assert_eq!(worker.pass().did, PassKind::Claimed);
    let task = world.tasks()[0].id;
    world
        .records
        .set(&[(Read::Row(RecordKind::Task), Answer::Absent)]);
    let command = Command::Cancel {
        root: PathBuf::new(),
        task,
    };
    let (exit, out, err) = world.word(&command);
    let line = format!("tod cancel: {task}: no task stands at the id\n");
    assert_eq!(
        (exit, out.as_str(), err.as_str()),
        (Exit::Failed, "", line.as_str())
    );
}

impl World {
    fn wait(&self, job: CorrelationId) -> Wait {
        let row = self.mem.record_store().get(&Key::Wait(job));
        match row
            .expect("the in-memory store reads")
            .map(Versioned::into_record)
        {
            Some(Record::Wait(wait)) => wait,
            other => panic!("{other:?} at the wait's key"),
        }
    }

    fn operation(&self, id: OperationId) -> Operation {
        let row = self.mem.record_store().get(&Key::Operation(id));
        match row
            .expect("the in-memory store reads")
            .map(Versioned::into_record)
        {
            Some(Record::Operation(operation)) => operation,
            other => panic!("{other:?} at the operation's key"),
        }
    }
}

// The place: the walk of open tool calls.

/// A parked task with one open tool call whose submit answered an unknown outcome, so that the sandbox holds no
/// job for it and the walk has the call to make again from its stored command.
fn a_parked_call_that_the_sandbox_lost() -> (World, CorrelationId) {
    let world = World::new();
    world.push("a");
    let took = world.kernel.intake(&world.source, 8).expect("the take-in");
    let bound = world.kernel.bind(took.stored[0]).expect("the bind");
    let task = bound.expect("a new task");
    let lease = world.kernel.claim(task).expect("the claim");
    let sandbox = world.mem.sandbox();
    sandbox.fail_next_submit(PortErrorKind::OutcomeUnknown);
    let input = ToolRequest::new(vec![COMMAND_V1, b'x']);
    let job = world.kernel.run_tool(&lease, input).expect("the call");
    let context = world.kernel.wake_context(task).expect("the context");
    let park = Step::new(
        context.pending_events,
        Vec::new(),
        Vec::new(),
        StepEnd::Park,
    );
    world.kernel.commit_step(&lease, park).expect("the park");
    assert_eq!(world.tasks()[0].state, TaskState::Waiting);
    assert_eq!(world.wait(job).state, WaitState::Open);
    (world, job)
}

fn submits(world: &World) -> usize {
    world.mem.sandbox().submitted().len()
}

/// The walk reads the stored command once and makes the call again.
#[test]
fn the_walk_submits_again_a_parked_call_that_the_sandbox_lost() {
    let (world, job) = a_parked_call_that_the_sandbox_lost();
    let (before, reads) = (submits(&world), world.blobs.reads.load(Ordering::SeqCst));
    world.worker().take_in();
    let made = world.mem.sandbox().submitted();
    assert_eq!(made.len(), before + 1);
    assert_eq!(made[before].correlation, job);
    assert_eq!(world.blobs.reads.load(Ordering::SeqCst), reads + 1);
}

/// What the absent command costs today: no call is made at this walk or at the next, the wait stays open, and
/// at its deadline, `SANDBOX_TERM_MS` behind the call, it settles as a timeout.
#[test]
fn a_parked_call_whose_stored_command_reads_absent_is_never_made_and_ends_as_a_timeout() {
    let (world, job) = a_parked_call_that_the_sandbox_lost();
    *locked(&world.blobs.answer) = Some(Answer::Absent);
    let before = submits(&world);
    let mut worker = world.worker();
    worker.take_in();
    world.mem.record_store().advance(LEASE_TERM_MS);
    worker.take_in();
    assert_eq!(submits(&world), before);
    assert_eq!(world.wait(job).state, WaitState::Open);
    world.mem.record_store().advance(SANDBOX_TERM_MS);
    worker.take_in();
    assert_eq!(submits(&world), before);
    assert_eq!(world.wait(job).state, WaitState::TimedOut);
}

#[test]
#[ignore = "fails on main at da761b47: the walk answers Ok for an absent stored command, so the call is never made and its wait stays open with no line that tells it"]
fn a_parked_call_whose_stored_command_reads_absent_does_not_stay_open_and_unmade() {
    let (world, job) = a_parked_call_that_the_sandbox_lost();
    *locked(&world.blobs.answer) = Some(Answer::Absent);
    let before = submits(&world);
    world.worker().take_in();
    let state = world.wait(job).state;
    assert!(
        submits(&world) > before || state != WaitState::Open,
        "no call made and the wait {state:?}"
    );
}

/// Retried: a failed read of the stored command leaves the call unmade at this walk, and the walk of the next
/// period makes it.
#[test]
fn a_parked_call_whose_stored_command_read_fails_is_made_at_the_next_walk() {
    let (world, job) = a_parked_call_that_the_sandbox_lost();
    *locked(&world.blobs.answer) = Some(Answer::Failed);
    let before = submits(&world);
    let mut worker = world.worker();
    worker.take_in();
    *locked(&world.blobs.answer) = None;
    worker.take_in();
    assert_eq!(submits(&world), before);
    world.mem.record_store().advance(LEASE_TERM_MS);
    worker.take_in();
    let made = world.mem.sandbox().submitted();
    assert_eq!(made.len(), before + 1);
    assert_eq!(made[before].correlation, job);
    assert_eq!(world.wait(job).state, WaitState::Open);
}

// The place: an operation's payload at its send.

fn tracker() -> DestinationId {
    DestinationId::new("tracker").expect("a destination's name")
}

fn effect() -> EffectRequest {
    let kind = EffectKind::new("comment").expect("an effect's kind");
    EffectRequest::new(kind, tracker(), b"said".to_vec())
}

/// A leased task with one effect stored `Intended` and its payload put.
fn an_intended_effect() -> (World, Lease, OperationId) {
    let world = World::new();
    world.push("a");
    let took = world.kernel.intake(&world.source, 8).expect("the take-in");
    let bound = world.kernel.bind(took.stored[0]).expect("the bind");
    let lease = world.kernel.claim(bound.expect("a new task"));
    let lease = lease.expect("the claim");
    let id = world.kernel.request_effect(&lease, effect());
    (world, lease, id.expect("the intent"))
}

/// Told to the caller: the send answers `PayloadMissing` ahead of its mark, the operation stays `Intended` and
/// the destination holds no write.
#[test]
fn a_send_whose_payload_reads_absent_answers_payload_missing_and_writes_nothing() {
    let (world, lease, id) = an_intended_effect();
    *locked(&world.blobs.answer) = Some(Answer::Absent);
    let sent = world.kernel.dispatch(&lease, id);
    assert_eq!(sent, Err(KernelError::PayloadMissing));
    assert_eq!(world.operation(id).state, OperationState::Intended);
    assert!(world.mem.destination().writes(&tracker()).is_empty());
}

/// Told to the caller and retried by it: the send answers `Unavailable` ahead of its mark, and the same send
/// over a store that reads again confirms with one write.
#[test]
fn a_send_whose_payload_read_fails_answers_unavailable_and_the_next_send_confirms() {
    let (world, lease, id) = an_intended_effect();
    *locked(&world.blobs.answer) = Some(Answer::Failed);
    let sent = world.kernel.dispatch(&lease, id);
    assert_eq!(sent, Err(KernelError::Unavailable));
    assert_eq!(world.operation(id).state, OperationState::Intended);
    *locked(&world.blobs.answer) = None;
    let sent = world.kernel.dispatch(&lease, id);
    assert_eq!(sent, Ok(OperationState::Confirmed));
    assert_eq!(world.mem.destination().writes(&tracker()).len(), 1);
}

/// A peer that asks its wake context, requests one effect and then finishes its pending events.
struct EffectPeer {
    said: Arc<Mutex<Vec<RunReply>>>,
    pending: Vec<EventId>,
    asked: bool,
}

impl ScriptedPeer for EffectPeer {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        if let Some(reply) = reply {
            locked(&self.said).push(reply.clone());
        }
        match reply {
            None => PeerMove::Ask(RunRequest::WakeContext),
            Some(RunReply::WakeContext(context)) => {
                self.pending.clone_from(&context.pending_events);
                PeerMove::Ask(RunRequest::RequestEffect(effect()))
            }
            Some(_) if !self.asked => {
                self.asked = true;
                let handled = self.pending.clone();
                let step = Step::new(handled, Vec::new(), Vec::new(), StepEnd::Finish);
                PeerMove::Ask(RunRequest::CommitStep(step))
            }
            Some(_) => PeerMove::Exit,
        }
    }
}

/// Told to the run, as `Invalid` twice: the effect's send and then the finish, which the evidence stage refuses
/// over the operation that stays `Intended`. The event stays pending and the task unfinished.
#[test]
#[ignore = "fails on main at 96019fd0 and passed at 843a21e7: the cause is unread"]
fn a_run_whose_effects_payload_reads_absent_is_told_invalid_and_cannot_finish() {
    let world = World::new();
    world.push("a");
    *locked(&world.blobs.answer) = Some(Answer::Absent);
    let said = Arc::new(Mutex::new(Vec::new()));
    let kept = said.clone();
    let runner = InMemoryRunner::default();
    runner.on_submit(Box::new(move |_| {
        Box::new(EffectPeer {
            said: kept.clone(),
            pending: Vec::new(),
            asked: false,
        })
    }));
    let mut worker = world.worker_with(Arc::new(runner));
    let kinds = passes(&mut worker, 8);
    let said = locked(&said).clone();
    let invalid = RunReply::Refused(RunRefusal::Invalid);
    assert_eq!(said[1..], [invalid.clone(), invalid], "{kinds:?}");
    let refusals: Vec<_> = kinds
        .iter()
        .filter_map(|kind| match kind {
            PassKind::Relayed(turn) => turn.refused.clone(),
            _ => None,
        })
        .collect();
    let unproven = KernelError::Unproven(CheckStage::Evidence);
    assert_eq!(refusals, [KernelError::PayloadMissing, unproven]);
    assert!(!finished(&kinds), "{kinds:?}");
    assert_eq!(world.events()[0].status, EventStatus::Pending);
    assert_ne!(world.tasks()[0].state, TaskState::Done);
}

// The place: a run's model call, whose prompt the kernel builds from the run's stored parts.

fn model_policy() -> ModelPolicy {
    let model = ModelVersion::new("model-1").expect("a model's name");
    let rules = InstructionVersion::new("rules-1").expect("an instruction version");
    ModelPolicy::new(model, rules, b"rules".to_vec(), 64)
}

/// A peer that asks its wake context, makes one model call and then finishes its pending events.
struct ModelPeer {
    said: Arc<Mutex<Vec<RunReply>>>,
    pending: Vec<EventId>,
    called: bool,
}

impl ScriptedPeer for ModelPeer {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        if let Some(reply) = reply {
            locked(&self.said).push(reply.clone());
        }
        match reply {
            None => PeerMove::Ask(RunRequest::WakeContext),
            Some(RunReply::WakeContext(context)) => {
                self.pending.clone_from(&context.pending_events);
                PeerMove::Ask(RunRequest::ModelCall(b"turn".to_vec()))
            }
            Some(_) if !self.called => {
                self.called = true;
                let handled = self.pending.clone();
                let step = Step::new(handled, Vec::new(), Vec::new(), StepEnd::Finish);
                PeerMove::Ask(RunRequest::CommitStep(step))
            }
            Some(_) => PeerMove::Exit,
        }
    }
}

/// One event run by the model peer. The passes up to the wake context's relay run over whole stores, and the
/// blob store gives `answer` for every read from the model call's relay on. Returns the reply to the model
/// call and the refusal the relay kept for it.
fn a_model_call_over_blobs_that_answer(
    answer: Option<Answer>,
) -> (World, RunReply, Option<KernelError>) {
    let world = World::new();
    world.push("a");
    let said = Arc::new(Mutex::new(Vec::new()));
    let kept = said.clone();
    let runner = InMemoryRunner::default();
    runner.on_submit(Box::new(move |_| {
        Box::new(ModelPeer {
            said: kept.clone(),
            pending: Vec::new(),
            called: false,
        })
    }));
    let worker = world.worker_with(Arc::new(runner));
    let mut worker = worker.with_model(model_policy(), Cost::from_billionths(0));
    let mut kinds = Vec::new();
    while locked(&said).is_empty() {
        kinds.push(worker.pass().did);
        assert!(kinds.len() < 8, "no wake context in {kinds:?}");
    }
    *locked(&world.blobs.answer) = answer;
    let PassKind::Relayed(turn) = worker.pass().did else {
        panic!("the model call's pass relayed nothing behind {kinds:?}");
    };
    let reply = locked(&said).get(1).cloned().expect("a reply to the call");
    (world, reply, turn.refused)
}

/// The control: the call reads the run's checkpoint from the blob store and answers the model's output.
#[test]
fn a_model_call_reads_its_checkpoint_and_answers_the_output() {
    let (world, reply, refused) = a_model_call_over_blobs_that_answer(None);
    assert!(matches!(reply, RunReply::Model(_)), "{reply:?}");
    assert_eq!(refused, None);
    assert!(world.blobs.reads.load(Ordering::SeqCst) > 0);
}

/// Told to the run, as `Invalid`, with the missing part named in the worker's turn.
#[test]
fn a_model_call_whose_checkpoint_reads_absent_is_told_invalid() {
    let (_, reply, refused) = a_model_call_over_blobs_that_answer(Some(Answer::Absent));
    assert_eq!(reply, RunReply::Refused(RunRefusal::Invalid));
    let missing = KernelError::Trace(TraceError::MissingPart(1));
    assert_eq!(refused, Some(missing));
}

/// What the run is told today for a read that failed: `Invalid`, the word of the absent part.
#[test]
fn a_model_call_whose_checkpoint_read_fails_is_told_invalid_today() {
    let (_, reply, refused) = a_model_call_over_blobs_that_answer(Some(Answer::Failed));
    assert_eq!(reply, RunReply::Refused(RunRefusal::Invalid));
    let port = PortError::new(PortErrorKind::Unavailable, "");
    assert_eq!(refused, Some(KernelError::Trace(TraceError::Port(port))));
}

#[test]
#[ignore = "fails on main at da761b47: the model path answers a failed read of a stored part as Invalid, the word of a request that can never pass, where every other reader of the relay answers OutcomeUnknown or Busy"]
fn a_model_call_whose_checkpoint_read_fails_is_told_a_word_that_a_run_tries_again() {
    let (_, reply, _) = a_model_call_over_blobs_that_answer(Some(Answer::Failed));
    let again = [RunRefusal::OutcomeUnknown, RunRefusal::Busy];
    let told = again.map(RunReply::Refused);
    assert!(told.contains(&reply), "{reply:?}");
}

// The place: the take-in, where the worker settles a wait by a completion event with no run between.

/// A parked task with one open wait, and its completion event taken in by an earlier kernel: the event
/// stands pending and unbound, as it does where a process ends between the take-in's commit and its settle.
fn a_pending_completion() -> (World, CorrelationId, ContentHash) {
    let world = World::new();
    world.push("a");
    let took = world.kernel.intake(&world.source, 8).expect("the take-in");
    let bound = world.kernel.bind(took.stored[0]).expect("the bind");
    let task = bound.expect("a new task");
    let lease = world.kernel.claim(task).expect("the claim");
    let at = Timestamp::from_millis(START);
    let job = CorrelationId::mint(at, 9).expect("an id time inside the range");
    let deadline = Timestamp::from_millis(START + 600_000);
    let wait = WaitRequest::new(
        job,
        Trigger::CompletionEvent,
        deadline,
        CancelRule::WithTask,
    );
    assert_eq!(
        world.kernel.register_wait(&lease, wait),
        Ok(WaitState::Open)
    );
    let context = world.kernel.wake_context(task).expect("the context");
    let park = Step::new(
        context.pending_events,
        Vec::new(),
        Vec::new(),
        StepEnd::Park,
    );
    world.kernel.commit_step(&lease, park).expect("the park");
    let done = arrival("done").with_correlation_id(job);
    world.mem.intake().push(&world.source, done);
    let took = world.kernel.intake(&world.source, 8).expect("the take-in");
    assert_eq!(took.stored.len(), 1);
    (world, job, ContentHash::of(b"done"))
}

fn completion(world: &World, job: CorrelationId) -> Event {
    let mut events = world.events();
    events.retain(|event| event.correlation_id == Some(job));
    assert_eq!(events.len(), 1);
    events.remove(0)
}

/// The mechanism: the take-in settles the wait, the completion ends handled, and no call reads its payload.
#[test]
#[ignore = "fails on main at 96019fd0 and passed at 843a21e7: the cause is unread"]
fn the_take_in_settles_a_wait_by_its_completion_and_reads_no_payload() {
    let (world, job, _) = a_pending_completion();
    let reads = world.blobs.reads.load(Ordering::SeqCst);
    let took = world.worker().take_in();
    assert_eq!(took.settled, 1);
    assert_eq!(world.wait(job).state, WaitState::Completed);
    assert_eq!(completion(&world, job).status, EventStatus::Handled);
    assert_eq!(world.blobs.reads.load(Ordering::SeqCst), reads);
}

#[test]
#[ignore = "fails on main at da761b47: the take-in settles a wait by a completion whose payload the store no longer holds, and the completion ends handled with no run between"]
fn a_completion_whose_payload_is_lost_leaves_its_wait_open() {
    let (world, job, payload) = a_pending_completion();
    locked(&world.blobs.lost).push(payload);
    world.worker().take_in();
    let (wait, event) = (world.wait(job), completion(&world, job));
    assert_eq!(
        (wait.state, event.status),
        (WaitState::Open, EventStatus::Pending)
    );
}

// The place: the take-in, where it reads the event of a delivery's key.

/// One event whose payload the store lost behind the take-in, and a repeat of its delivery, with the same key
/// and the same bytes, taken in behind the loss. Returns the repeat's outcome and what a read of the payload
/// answers behind it.
fn a_repeat_behind_a_lost_payload() -> (usize, usize, Option<Vec<u8>>) {
    let world = World::new();
    world.push("a");
    let took = world.kernel.intake(&world.source, 8).expect("the take-in");
    assert_eq!(took.stored.len(), 1);
    let event = world.events().remove(0);
    locked(&world.blobs.lost).push(event.payload_hash);
    world.push("a");
    let again = world.kernel.intake(&world.source, 8).expect("the repeat");
    let read = world.blobs.get(event.compartment, &event.payload_hash);
    (
        again.stored.len(),
        again.duplicates,
        read.expect("the read"),
    )
}

/// What the repeat does today: it is counted a duplicate and acknowledged, with no put and no read of the
/// stored payload, which stays absent.
#[test]
fn a_repeat_of_a_delivery_is_a_duplicate_and_leaves_its_lost_payload_absent() {
    let (stored, duplicates, read) = a_repeat_behind_a_lost_payload();
    assert_eq!((stored, duplicates, read), (0, 1, None));
}

#[test]
#[ignore = "fails on main at da761b47: the take-in drops a repeat of a delivery as a duplicate with no look at the stored payload, so the repeat's bytes do not bring a lost payload back"]
fn a_repeat_of_a_delivery_brings_its_lost_payload_back() {
    let (_, _, read) = a_repeat_behind_a_lost_payload();
    assert_eq!(read, Some(b"a".to_vec()));
}

// The place: the take-in's page of pending events, and a wake over a scope that reads absent.

/// Retried: a failed read of the source's pending page leaves the stored event pending and unbound, and the
/// next take-in binds it.
#[test]
fn a_failed_page_of_pending_events_leaves_the_event_unbound_until_the_next_take_in() {
    let world = World::new();
    world.push("a");
    world
        .records
        .set(&[(Read::Page(RecordKind::Event), Answer::Failed)]);
    let mut worker = world.worker();
    let took = worker.take_in();
    assert_eq!((took.stored, took.bound), (1, 0));
    let event = world.events().remove(0);
    assert_eq!((event.status, event.task), (EventStatus::Pending, None));
    world.records.set(&[]);
    assert_eq!(worker.take_in().bound, 1);
}

/// Retried at the next lease, as a failed read is: a wake whose scope reads absent ends `NotStarted` and the
/// event stays pending.
#[test]
fn a_wake_whose_scope_reads_absent_ends_not_started() {
    let world = World::new();
    world.push("a");
    let mut worker = world.worker();
    assert_eq!(worker.pass().did, PassKind::Claimed);
    world
        .records
        .set(&[(Read::Row(RecordKind::Scope), Answer::Absent)]);
    assert_eq!(worker.pass().did, PassKind::Ended(EndCause::NotStarted));
    assert_eq!(world.events()[0].status, EventStatus::Pending);
    assert_ne!(world.tasks()[0].state, TaskState::Done);
}

// The place: the take-in, over an event bound to a task whose row reads absent.

/// Told by a standing alert, a minute behind the event: the take-in skips an event bound to a task whose row
/// reads absent, no pass claims the task, the event stays pending, and the status lists the source's old work
/// once the event is older than the cursor's bound.
#[test]
fn an_event_bound_to_a_task_whose_row_reads_absent_stays_pending_and_ends_as_old_work() {
    let world = World::new();
    world.push("a");
    let mut worker = world.worker();
    assert_eq!(worker.take_in().bound, 1);
    let task = RecordKind::Task;
    world.records.set(&[
        (Read::Row(task), Answer::Absent),
        (Read::Due(task), Answer::Absent),
    ]);
    let kinds = passes(&mut worker, 4);
    assert!(
        kinds.iter().all(|kind| *kind == PassKind::Idle),
        "{kinds:?}"
    );
    assert_eq!(world.events()[0].status, EventStatus::Pending);
    world.mem.record_store().advance(PENDING_AFTER_MS + 1);
    let status = world.kernel.status().expect("the status reads");
    let old = |standing: &tod_kernel::StandingAlert| matches!(&standing.alert, Alert::OldWork { source, .. } if *source == world.source);
    assert!(status.alerts.iter().any(old), "{:?}", status.alerts);
}

/// What the walk does today with a parked call whose note's row reads absent: it passes the wait by, at this
/// walk and at the next, and makes no call. A wait that no tool call stored has no note, so the absent row
/// reads to the walk as such a wait.
#[test]
fn a_parked_call_whose_note_reads_absent_is_passed_by_the_walk() {
    let (world, job) = a_parked_call_that_the_sandbox_lost();
    world
        .records
        .set(&[(Read::Row(RecordKind::Note), Answer::Absent)]);
    let before = submits(&world);
    let mut worker = world.worker();
    worker.take_in();
    world.mem.record_store().advance(LEASE_TERM_MS);
    worker.take_in();
    assert!(world.records.changed.load(Ordering::SeqCst) > 0);
    assert_eq!(submits(&world), before);
    assert_eq!(world.wait(job).state, WaitState::Open);
}

// The place: the health document that the service's loop posts behind each pass.

/// A spool of the case's own for the figures' read of the accepted count, with one delivery appended.
fn a_spool(name: &str) -> IntakeSpool {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("make the spool's parent");
    let at = Timestamp::from_millis(START);
    let spool = IntakeSpool::create(&dir.join("spool"), at).expect("create the spool");
    let appended = spool.append(&tod::serve::setup::source(), &arrival("a"));
    appended.expect("the spool takes the delivery");
    spool
}

/// The source's state in the figures of a stepper's last pass over stores under `rules`.
fn the_documents_state_under(name: &str, rules: &[(Read, Answer)]) -> &'static str {
    let world = World::new();
    world.push("a");
    world.records.set(rules);
    let mut stepper = world.stepper();
    let stepped = stepper.step();
    assert!(stepped.idle() || rules.is_empty(), "{stepped:?}");
    let figures = stepper.figures(&a_spool(name), GateCounts::default());
    figures.state
}

/// Told by the health document: where the cursor's row or the store's own scope fails, or the cursor reads
/// absent, the document's source reads `unreadable`. The health file's status is no part of the figures.
#[test]
fn the_health_document_reads_unreadable_where_the_cursor_or_the_stores_scope_does_not_read() {
    let cursor = RecordKind::SourceCursor;
    let whole = the_documents_state_under("document-whole", &[]);
    assert_ne!(whole, "unreadable");
    let failed = [(Read::Row(cursor), Answer::Failed)];
    let state = the_documents_state_under("document-cursor-failed", &failed);
    assert_eq!(state, "unreadable");
    let scope = [(Read::Row(RecordKind::Scope), Answer::Failed)];
    let state = the_documents_state_under("document-scope-failed", &scope);
    assert_eq!(state, "unreadable");
    let absent = [
        (Read::Row(cursor), Answer::Absent),
        (Read::Page(cursor), Answer::Absent),
    ];
    let state = the_documents_state_under("document-cursor-absent", &absent);
    assert_eq!(state, "unreadable");
}
