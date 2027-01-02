//! Each case seeds its choice stream with `TOD_SEED` and its label.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::entropy::Entropy;
use tod_core::ports::record_store::{
    CommitError, InMemoryRecordStore, PageLimit, Record, RecordKind, RecordStore,
    TRANSACTION_BOUND, Versioned,
};
use tod_core::records::{
    Alert, Alias, AliasSet, Authority, Budget, CompartmentId, ContentHash, Cost, DeliveryId,
    DeliveryKey, EffectKind, Event, EventId, EventKind, EventStatus, FencingToken, GoalVersion,
    Key, Note, NoteId, OperationId, OperationState, PENDING_AFTER_MS, Purpose, Receipt, RunId,
    Scope, ScopeId, ScopeName, ScopeState, Serves, SourceCursor, SourceId, Task, TaskId, TaskState,
    Timestamp, WaitState, WorkerId,
};
use tod_core::trace::{TraceContext, TraceLabel, TracePayload};
use tod_core::verbs::{
    Denial, EffectRequest, HealthState, IntakeHealth, Lease, Settlement, Step, StepEnd,
};
use tod_kernel::{DenialKind, Kernel, KernelError};

mod support;

use support::*;

const PUBLISH: KernelError = KernelError::Denied(DenialKind::Publish);

struct Counted {
    inner: Arc<dyn Entropy>,
    draws: AtomicUsize,
}

impl Entropy for Counted {
    fn next_u128(&self) -> u128 {
        self.draws.fetch_add(1, Ordering::SeqCst);
        self.inner.next_u128()
    }
}

/// A blob store that counts its puts and fails the put whose count equals `fail_at`, 0 for none.
struct CountedBlobs {
    inner: Arc<dyn BlobStore>,
    puts: AtomicUsize,
    fail_at: AtomicUsize,
    before_get: Mutex<Option<Hook>>,
}

impl BlobStore for CountedBlobs {
    fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
        let nth = self.puts.fetch_add(1, Ordering::SeqCst) + 1;
        if self.fail_at.load(Ordering::SeqCst) == nth {
            return Err(PortError::new(
                PortErrorKind::Unavailable,
                "a queued put failure",
            ));
        }
        self.inner.put(compartment, bytes)
    }

    fn get(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
    ) -> Result<Option<Vec<u8>>, PortError> {
        let hook = locked(&self.before_get).take();
        if let Some(hook) = hook {
            hook();
        }
        self.inner.get(compartment, hash)
    }
}

struct World {
    rig: Rig,
    store: Arc<Hooked>,
    entropy: Arc<Counted>,
    blobs: Arc<CountedBlobs>,
}

impl World {
    fn new() -> Self {
        let (mut rig, store) = Rig::over(Hooked::over);
        let mut ports = rig.ports.ports();
        ports.record_store = store.clone();
        ports.destination = rig.destination.clone();
        let entropy = Arc::new(Counted {
            inner: ports.entropy.clone(),
            draws: AtomicUsize::new(0),
        });
        let blobs = Arc::new(CountedBlobs {
            inner: ports.blob_store.clone(),
            puts: AtomicUsize::new(0),
            fail_at: AtomicUsize::new(0),
            before_get: Mutex::new(None),
        });
        ports.entropy = entropy.clone();
        ports.blob_store = blobs.clone();
        rig.kernel = Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap());
        Self {
            rig,
            store,
            entropy,
            blobs,
        }
    }

    /// The case's kernel: the rig's own, rebuilt over the hooked store and the counting ports.
    fn kernel(&self) -> &Kernel {
        &self.rig.kernel
    }

    fn observer(&self) -> &InMemoryRecordStore {
        self.rig.observer()
    }

    fn caller(&self) -> &InMemoryRecordStore {
        self.store.records()
    }

    fn draws(&self) -> usize {
        self.entropy.draws.load(Ordering::SeqCst)
    }

    fn puts(&self) -> usize {
        self.blobs.puts.load(Ordering::SeqCst)
    }

    fn before_blob_get(&self, hook: impl FnOnce() + Send + 'static) {
        *locked(&self.blobs.before_get) = Some(Box::new(hook));
    }

    fn now(&self) -> Timestamp {
        self.observer().now().unwrap()
    }

    fn advance(&self, millis: u64) {
        self.observer().advance(millis);
    }

    fn scope_id(&self) -> ScopeId {
        ScopeId::mint(self.rig.at(), self.rig.draw()).unwrap()
    }

    fn scope(&self, id: ScopeId) -> Option<(Scope, u64)> {
        let row = self.observer().get(&Key::Scope(id)).unwrap()?;
        let version = row.version();
        match row.into_record() {
            Record::Scope(scope) => Some((scope, version)),
            other => panic!("{other:?} under a scope key"),
        }
    }

    fn put_scope(&self, id: ScopeId, parent: Option<ScopeId>) {
        let reads = [id, self.rig.scope];
        let mut scope = self.rig.scope_record(id, parent, &reads);
        scope.created_at = self.now();
        self.rig.put(Record::Scope(scope));
    }

    /// A chain of `depth` scopes under the rig's root scope, root first; the last is the leaf.
    fn chain(&self, depth: usize) -> Vec<ScopeId> {
        let mut chain = vec![self.rig.scope];
        for _ in 0..depth {
            let id = self.scope_id();
            self.put_scope(id, chain.last().copied());
            chain.push(id);
        }
        chain
    }

    /// Scope `id` as stored with `paused_at` set, the store's scope built where its record is absent.
    fn paused_scope(&self, id: ScopeId, paused_at: Option<Timestamp>) -> Scope {
        let mut scope = match self.scope(id) {
            Some((scope, _)) => scope,
            None if id == ScopeId::STORE => Scope::store(self.now()),
            None => panic!("no scope {id:?} to pause"),
        };
        scope.paused_at = paused_at;
        scope
    }

    fn pause(&self, id: ScopeId) {
        let scope = self.paused_scope(id, Some(self.now()));
        self.rig.put(Record::Scope(scope));
    }

    fn resume(&self, id: ScopeId) {
        self.rig.put(Record::Scope(self.paused_scope(id, None)));
    }

    /// A peer's commit of a pause on scope `id`, through a handle of its own.
    fn pause_hook(&self, id: ScopeId) -> impl FnOnce() + Send + 'static {
        let scope = self.paused_scope(id, Some(self.now()));
        peer_put(&self.rig, Record::Scope(scope))
    }

    /// The count of reads of `chain`'s scope rows through the kernel's store.
    fn chain_reads(&self, chain: &[ScopeId]) -> usize {
        let reads = chain.iter().map(|id| self.store.reads(&Key::Scope(*id)));
        reads.sum()
    }

    /// Queues a hook after the kernel's next read of the store's scope. The hook stores `chain_reads(chain)`
    /// and the entropy draw count as they stand at that read.
    fn seen_at_the_store_read(&self, chain: &[ScopeId]) -> Arc<Mutex<Option<(usize, usize)>>> {
        let seen = Arc::new(Mutex::new(None));
        let (into, store, entropy) = (seen.clone(), self.store.clone(), self.entropy.clone());
        let chain = chain.to_vec();
        self.store.after_get(Key::Scope(ScopeId::STORE), move || {
            let reads = chain.iter().map(|id| store.reads(&Key::Scope(*id)));
            *locked(&into) = Some((reads.sum(), entropy.draws.load(Ordering::SeqCst)));
        });
        seen
    }

    /// A pending, unbound event of `key` in scope `scope`, committed by the fixture.
    fn event_in(&self, scope: ScopeId, key: &str) -> EventId {
        let id = EventId::mint(self.rig.at(), self.rig.draw()).unwrap();
        let delivery = DeliveryId::new(self.rig.source.clone(), DeliveryKey::new(key).unwrap());
        let kind = EventKind::new("build").unwrap();
        let hash = ContentHash::of(key.as_bytes());
        let compartment = CompartmentId::of(scope);
        let event = Event::new(id, delivery, kind, hash, scope, compartment, self.now());
        self.rig.put(Record::Event(event));
        id
    }

    /// A new task in scope `scope`, committed by the fixture.
    fn task_in(&self, scope: ScopeId) -> TaskId {
        let id = TaskId::mint(self.rig.at(), self.rig.draw()).unwrap();
        let compartment = CompartmentId::of(scope);
        let task = Task::new(id, Serves::Goal, scope, compartment, self.now());
        self.rig.put(Record::Task(task));
        id
    }

    fn event_row(&self, id: EventId) -> (Event, u64) {
        let row = self.rig.row(&Key::Event(id));
        let version = row.version();
        match row.into_record() {
            Record::Event(event) => (event, version),
            other => panic!("{other:?} under an event key"),
        }
    }

    fn tasks(&self) -> Vec<Task> {
        let rows = self.observer().scan(RecordKind::Task).unwrap();
        rows.into_iter()
            .map(|row| match row.into_record() {
                Record::Task(task) => task,
                other => panic!("{other:?} under a task key"),
            })
            .collect()
    }

    fn notes(&self) -> Vec<Note> {
        let rows = self.observer().scan(RecordKind::Note).unwrap();
        rows.into_iter()
            .map(|row| match row.into_record() {
                Record::Note(note) => note,
                other => panic!("{other:?} under a note key"),
            })
            .collect()
    }

    fn note_ids(&self) -> Vec<NoteId> {
        self.notes().into_iter().map(|note| note.id).collect()
    }

    fn cursor(&self, source: &SourceId) -> SourceCursor {
        let row = self.rig.row(&Key::SourceCursor(source.clone()));
        match row.into_record() {
            Record::SourceCursor(cursor) => cursor,
            other => panic!("{other:?} under a cursor key"),
        }
    }

    fn set_cursor(&self, edit: impl FnOnce(&mut SourceCursor)) {
        let mut cursor = self.cursor(&self.rig.source);
        edit(&mut cursor);
        self.rig.put(Record::SourceCursor(cursor));
    }

    /// Pushes one arrival of `key` and takes it in through the case's kernel.
    fn take_in(&self, key: &str) -> EventId {
        self.rig.take_in(arrival(key))
    }

    /// A good check: an intake call that finds no new arrival.
    fn good_check(&self) {
        let outcome = self.kernel().intake(&self.rig.source, 8).unwrap();
        assert!(outcome.stored.is_empty());
    }

    fn failed_read(&self) {
        self.rig.ports.intake().fail_next_reads(&self.rig.source, 1);
        let failed = self.kernel().intake(&self.rig.source, 8);
        assert_eq!(failed, Err(KernelError::SourceUnreadable));
    }

    /// A fixture commit that marks event `id` handled.
    fn handle(&self, id: EventId) {
        let (mut event, _) = self.event_row(id);
        event.status = EventStatus::Handled;
        self.rig.put(Record::Event(event));
    }

    fn leased(&self, key: &str) -> Lease {
        self.rig.leased_task(key)
    }

    fn effect(&self, kind: &str, payload: &str) -> EffectRequest {
        let kind = EffectKind::new(kind).unwrap();
        EffectRequest::new(kind, tracker(), payload.as_bytes().to_vec())
    }

    fn operation(&self, id: OperationId) -> (OperationState, u64) {
        let row = self.rig.row(&Key::Operation(id));
        (self.rig.operation(id).state, row.version())
    }

    /// `held_receipt` returns the receipt from the destination's first write for `id`.
    fn held_receipt(&self, id: OperationId) -> Receipt {
        let writes = self.rig.ports.destination().writes(&tracker());
        let write = writes.iter().find(|write| write.operation_id() == id);
        write.expect("the held write").receipt().clone()
    }

    #[track_caller]
    fn confirmed(&self, id: OperationId, label: &str) {
        let stored = self.rig.operation(id);
        assert_eq!(
            (stored.state, stored.receipt),
            (OperationState::Confirmed, Some(self.held_receipt(id))),
            "{label}: the confirmation is stored with the write's receipt"
        );
    }

    /// `refused` asserts that dispatching `id` under `lease` answers `Denied(Publish)` with the store, the
    /// caller's commit count, the destination's log, and the store's commit-attempt count unchanged.
    #[track_caller]
    fn refused(&self, lease: &Lease, id: OperationId) {
        let (observer, caller, destination) =
            (self.observer(), self.caller(), &self.rig.destination);
        let attempts = self.store.commit_attempts().len();
        assert_refused(observer, caller, destination, PUBLISH, || {
            self.kernel().dispatch(lease, id)
        });
        let tried = self.store.commit_attempts().len();
        assert_eq!(tried, attempts, "a denied dispatch tries no commit");
    }

    #[track_caller]
    fn held_unbound(&self, event: EventId, label: &str) {
        let (row, rows) = (self.event_row(event), support::snapshot(self.observer()));
        let (draws, commits) = (self.draws(), self.caller().commits());
        let attempts = self.store.commit_attempts().len();
        assert_eq!(self.kernel().bind(event), Ok(None), "{label}");
        assert_eq!(self.event_row(event), row, "{label}: the event stays");
        assert_eq!(
            support::snapshot(self.observer()),
            rows,
            "{label}: no row moves"
        );
        assert_eq!(self.draws(), draws, "{label}: a paused bind draws nothing");
        assert_eq!(self.caller().commits(), commits, "{label}: no commit");
        let tried = self.store.commit_attempts().len();
        assert_eq!(tried, attempts, "{label}: a paused bind tries no commit");
    }

    /// `unwritten` asserts that `call` preserves the row snapshot, the caller's commits, and the destination
    /// log, and that the results of its commit attempts through the kernel's store equal `tries`, in order.
    #[track_caller]
    fn unwritten<T>(
        &self,
        label: &str,
        tries: &[Result<(), CommitError>],
        call: impl FnOnce() -> T,
    ) -> T {
        let before = (support::snapshot(self.observer()), self.caller().commits());
        let (log, attempts) = (
            self.rig.destination.log(),
            self.store.commit_attempts().len(),
        );
        let answer = call();
        let after = (support::snapshot(self.observer()), self.caller().commits());
        assert_eq!(after, before, "{label}: no row moves and no commit");
        assert_eq!(
            self.rig.destination.log(),
            log,
            "{label}: no destination call"
        );
        assert_eq!(
            self.store.commit_attempts()[attempts..],
            *tries,
            "{label}: the commits the call tries"
        );
        answer
    }

    fn raise(&self) -> Vec<NoteId> {
        self.kernel().raise_alerts(&self.rig.source).unwrap()
    }

    fn stale_id(&self, onset: u64) -> NoteId {
        let source = self.rig.source.clone();
        let onset = Timestamp::from_millis(onset);
        Alert::StaleIntake { source, onset }.id().unwrap()
    }

    fn old_id(&self, onset: u64) -> NoteId {
        let source = self.rig.source.clone();
        let onset = Timestamp::from_millis(onset);
        Alert::OldWork { source, onset }.id().unwrap()
    }

    /// `put_keys` records one list of put keys per subsequent kernel store commit.
    fn put_keys(&self) -> Arc<Mutex<Vec<Vec<Key>>>> {
        let kept = Arc::new(Mutex::new(Vec::new()));
        let into = kept.clone();
        self.store.record_commits(move |transaction| {
            let puts = transaction.puts().iter();
            locked(&into).push(puts.map(|put| put.record().key()).collect());
        });
        kept
    }
}

#[derive(Clone, Copy, Debug)]
enum Placement {
    Store,
    Root,
    Ancestor,
    Leaf,
    LaterRoot,
    Absent,
}

const PLACEMENTS: [Placement; 6] = [
    Placement::Store,
    Placement::Root,
    Placement::Ancestor,
    Placement::Leaf,
    Placement::LaterRoot,
    Placement::Absent,
];

/// The returned `ScopeId` identifies the paused scope. For `Placement::Ancestor`, `pick` counts from the first
/// scope below the root. With `older`, the event's commit precedes the pause by `apart`; otherwise it follows
/// the pause by `apart`.
fn paused_event(
    world: &World,
    placement: Placement,
    (depth, pick): (usize, usize),
    (older, apart): (bool, u64),
) -> (EventId, ScopeId) {
    let chain = world.chain(depth);
    let leaf = *chain.last().unwrap();
    let held = match placement {
        Placement::Store | Placement::LaterRoot | Placement::Absent => ScopeId::STORE,
        Placement::Root => chain[0],
        Placement::Ancestor => chain[1 + pick],
        Placement::Leaf => leaf,
    };
    let scope = match placement {
        Placement::LaterRoot | Placement::Absent => world.scope_id(),
        Placement::Store | Placement::Root | Placement::Ancestor | Placement::Leaf => leaf,
    };
    let early = older.then(|| world.event_in(scope, "held"));
    if older {
        world.advance(apart);
    }
    world.pause(held);
    world.advance(apart);
    if let Placement::LaterRoot = placement {
        world.put_scope(scope, None);
    }
    let event = early.unwrap_or_else(|| world.event_in(scope, "held"));
    (event, held)
}

#[derive(Clone, Copy, Debug)]
enum Race {
    FirstPause,
    AfterResume,
    Root,
    Ancestor,
    Leaf,
    AbsentLeaf,
    AbsentParent,
}

struct Script {
    gap: u64,
    wait_ms: u64,
    payloads: [String; 4],
}

/// Each `reads` entry pairs a verb with its scope-row read counts in `[ScopeId::STORE, world.rig.scope]` order,
/// counted since the preceding answer, or since the initial `pause_reads()` sample for the first. `pinned` holds
/// the paused scope's row and version as the pause wrote them.
struct Told {
    answers: Vec<String>,
    reads: Vec<(String, [usize; 2])>,
    pinned: Option<(Scope, u64)>,
    lifts: u64,
}

/// Runs `script` on tasks that the fixture commits and returns each call's answer in `Debug` form, in call
/// order. One operation is marked by a handle killed after the mark's commit; then `pause` is committed, and
/// every later call runs under it. The later calls hold no creating `bind` and no `dispatch`. Under the store's
/// pause each of the script's three claims runs with the pause lifted: a claim through a second handle answers
/// `Paused`, the pause is resumed, the claim runs, and the row as the pause wrote it is stored again. `lifts`
/// counts those lifts.
fn other_verbs(world: &World, script: &Script, pause: Option<ScopeId>) -> Told {
    let kernel = world.kernel();
    let (scope, source) = (world.rig.scope, world.rig.source.clone());
    let (mut answers, mut reads) = (Vec::new(), Vec::new());
    let second = world.rig.other_worker();
    let task = world.task_in(scope);
    let first = kernel.claim(task).expect("a lease before the pause");
    let effect = world.effect("held", &script.payloads[0]);
    let held = kernel.request_effect(&first, effect).expect("an intent");
    let (mut ports, killed) = world.rig.worker_ports();
    killed.records().kill_after(1);
    ports.destination = world.rig.ports.ports().destination;
    let killer = Kernel::new(
        ports,
        WorkerId::mint(world.rig.at(), world.rig.draw()).unwrap(),
    );
    assert_eq!(killer.dispatch(&first, held), Err(KernelError::Unavailable));
    assert_eq!(world.rig.operation(held).state, OperationState::Dispatched);
    assert_eq!(kernel.cancel_task(task), Ok(()));
    let pinned = pause.and_then(|held| {
        world.pause(held);
        world.scope(held)
    });
    let mut lifts = 0;
    let mut claim = |task: TaskId| match (pause, &pinned) {
        (Some(ScopeId::STORE), Some((row, _))) => {
            let refused = second.claim(task);
            assert_eq!(
                refused,
                Err(KernelError::Paused),
                "a claim ahead of the lift"
            );
            world.resume(ScopeId::STORE);
            let lease = kernel.claim(task);
            world.rig.put(Record::Scope(row.clone()));
            lifts += 1;
            lease
        }
        _ => kernel.claim(task),
    };
    let pause_reads = || [ScopeId::STORE, scope].map(|id| world.store.reads(&Key::Scope(id)));
    let mut last = pause_reads();
    let mut say = |verb: &str, answer: String| {
        let now = pause_reads();
        reads.push((verb.to_owned(), [0, 1].map(|n| now[n] - last[n])));
        last = now;
        answers.push(format!("{verb}: {answer}"));
    };

    let task = world.task_in(scope);
    let work = kernel.next_work(PageLimit::MAX);
    say("next_work", format!("{work:?}"));
    let lease = claim(task);
    say("claim", format!("{lease:?}"));
    let lease = lease.expect("a lease");
    world.advance(script.gap);
    say("renew", format!("{:?}", kernel.renew(&lease)));
    let intake = world.rig.ports.intake();
    intake.push(&source, arrival("named").with_task(task));
    intake.push(&source, arrival("plain"));
    let taken = kernel.intake(&source, 8);
    say("intake", format!("{taken:?}"));
    let named = taken.expect("two events").stored[0];
    say("bind a named event", format!("{:?}", kernel.bind(named)));
    let [first, second, third, fourth] = [(); 4].map(|()| world.rig.correlation());
    let deadline = world.now().as_millis() + script.wait_ms;
    let opened = kernel.register_wait(&lease, wait_on(first, deadline));
    say("register_wait", format!("{opened:?}"));
    let effect = world.effect("comment", &script.payloads[1]);
    let intent = kernel.request_effect(&lease, effect.clone());
    say("request_effect", format!("{intent:?}"));
    let again = kernel.request_effect(&lease, effect);
    say("request_effect again", format!("{again:?}"));
    let effect = world.effect("step", &script.payloads[2]);
    let waits = vec![wait_on(second, deadline)];
    let step = Step::new(vec![named], waits, vec![effect], StepEnd::Continue);
    say(
        "commit_step",
        format!("{:?}", kernel.commit_step(&lease, step)),
    );
    let note = world.rig.note(vec![Key::Event(named)]);
    say("read", format!("{:?}", kernel.read(task, &note)));
    let run = RunId::mint(world.rig.at(), world.rig.draw()).unwrap();
    let cost = Cost::from_billionths(1);
    let context = TraceContext::new(task, run, cost, scope, CompartmentId::of(scope));
    let payload = TracePayload::Bytes(script.payloads[3].clone().into_bytes());
    let traced = kernel.record_trace(&context, TraceLabel::Output.kind(), payload);
    say("record_trace", format!("{traced:?}"));
    intake.push(&source, arrival("done").with_correlation_id(first));
    let taken = kernel.intake(&source, 8);
    say("intake of a completion", format!("{taken:?}"));
    let done = taken.expect("one completion").stored[0];
    say("bind a completion", format!("{:?}", kernel.bind(done)));
    say("bind it again", format!("{:?}", kernel.bind(done)));
    say("wake_context", format!("{:?}", kernel.wake_context(task)));
    let settled = kernel.settle_wait(first, Settlement::Completion(done));
    say("settle_wait by completion", format!("{settled:?}"));
    let waits = vec![wait_on(third, deadline)];
    let park = Step::new(vec![], waits, vec![], StepEnd::Park);
    say(
        "a parking step",
        format!("{:?}", kernel.commit_step(&lease, park)),
    );
    world.advance(script.wait_ms);
    let work = kernel.next_work(PageLimit::MAX);
    say("next_work at the deadline", format!("{work:?}"));
    for wait in [second, third] {
        let settled = kernel.settle_wait(wait, Settlement::Timeout);
        say("settle_wait by timeout", format!("{settled:?}"));
    }
    let lease = claim(task);
    say("claim after the park", format!("{lease:?}"));
    let lease = lease.expect("a second lease");
    let deadline = world.now().as_millis() + script.wait_ms;
    let opened = kernel.register_wait(&lease, wait_on(fourth, deadline));
    say("register_wait before the cancel", format!("{opened:?}"));
    say(
        "intake_health",
        format!("{:?}", kernel.intake_health(&source)),
    );
    world.failed_read();
    let health = kernel.intake_health(&source);
    say("intake_health after a failed read", format!("{health:?}"));
    let swept = world.rig.operation(held).task;
    let reconciled = kernel.reconcile_task(swept);
    say("reconcile_task", format!("{reconciled:?}"));
    let confirmed = world.rig.operation(held).state;
    say("the held write", format!("{confirmed:?}"));
    say("cancel_task", format!("{:?}", kernel.cancel_task(task)));
    let other = claim(world.task_in(scope));
    say("claim of a further task", format!("{other:?}"));
    let finish = Step::new(vec![], vec![], vec![], StepEnd::Finish);
    let finished = kernel.commit_step(&other.expect("a third lease"), finish);
    say("a finishing step", format!("{finished:?}"));
    Told {
        answers,
        reads,
        pinned,
        lifts,
    }
}

#[test]
fn the_end_of_an_old_work_episode_leaves_the_stored_notes_and_their_versions() {
    let world = World::new();
    world.set_cursor(|cursor| cursor.stale_after_ms = u64::MAX);
    let event = world.take_in("old");
    world.advance(PENDING_AFTER_MS + 1);
    assert_eq!(world.raise().len(), 1);
    let stored = world.observer().scan(RecordKind::Note);
    world.handle(event);
    world.take_in("young");
    assert_eq!(world.raise(), vec![]);
    assert_eq!(world.cursor(&world.rig.source).pending_alert_at, None);
    assert_eq!(world.observer().scan(RecordKind::Note), stored);
}

mod acceptance {
    mod p8 {
        use super::super::*;

        #[test]
        fn paused_chain_binds_no_new_task() {
            let mut stream = Stream::new(tod_seed(), "paused_chain_binds_no_new_task");
            let mut placements = PLACEMENTS;
            stream.shuffle(&mut placements);
            let plans: Vec<_> = placements
                .into_iter()
                .flat_map(|placement| [(placement, false), (placement, true)])
                .map(|(placement, older)| {
                    let depth = stream.between(2, 4) as usize;
                    let pick = stream.index(depth - 1);
                    let gap = stream.between(0, 5_000);
                    let apart = stream.between(1, 5_000);
                    (placement, (depth, pick), gap, (older, apart))
                })
                .collect();
            let payload = format!("foreign {}", stream.draw());
            for (placement, chain, gap, order) in plans {
                let placement = &(placement, order.0);
                let world = World::new();
                let lease = world.leased("goal");
                let correlation = world.rig.correlation();
                let deadline = START + 60_000;
                let opened = world
                    .kernel()
                    .register_wait(&lease, wait_on(correlation, deadline));
                assert_eq!(opened, Ok(WaitState::Open));
                let (event, held) = paused_event(&world, placement.0, chain, order);
                world.advance(gap);
                let tasks = world.tasks();
                let before = world.event_row(event);
                let (draws, commits) = (world.draws(), world.caller().commits());
                let attempts = world.store.commit_attempts().len();
                assert_eq!(world.kernel().bind(event), Ok(None), "{placement:?}");
                assert_eq!(
                    world.event_row(event),
                    before,
                    "{placement:?}: the event stays"
                );
                assert_eq!(
                    (before.0.status, before.0.task),
                    (EventStatus::Pending, None)
                );
                assert_eq!(
                    world.draws(),
                    draws,
                    "{placement:?}: a paused bind draws nothing"
                );
                assert_eq!(world.caller().commits(), commits, "{placement:?}");
                assert_eq!(
                    world.store.commit_attempts().len(),
                    attempts,
                    "{placement:?}: a paused bind tries no commit"
                );
                assert_eq!(world.tasks(), tasks, "{placement:?}: no task is stored");

                let done = arrival("done").with_correlation_id(correlation);
                world.rig.ports.intake().push(&world.rig.source, done);
                let outcome = world.kernel().intake(&world.rig.source, 8).unwrap();
                let [completion] = outcome.stored[..] else {
                    panic!("one completion stored: {outcome:?}");
                };
                assert_eq!(world.event_row(completion).0.task, None);
                let bound = world.kernel().bind(completion);
                assert_eq!(
                    bound,
                    Ok(Some(lease.task)),
                    "{placement:?}: a completion binds"
                );
                assert_eq!(
                    world.event_row(completion).0.task,
                    Some(lease.task),
                    "{placement:?}: the completion's binding is stored under the pause"
                );

                world.resume(held);
                let draws = world.draws();
                let task = world.kernel().bind(event).unwrap();
                let task = task.expect("a new task after the resume");
                assert!(
                    world.draws() > draws,
                    "{placement:?}: the bind draws its id"
                );
                assert_eq!(world.event_row(event).0.task, Some(task), "{placement:?}");
                assert_eq!(
                    world.rig.task(task).0.scope,
                    before.0.scope,
                    "{placement:?}"
                );
            }

            // This block stands ahead of the cycle below, so a walk that loads the store's row fails here.
            let world = World::new();
            world.pause(ScopeId::STORE);
            world.resume(ScopeId::STORE);
            let under = world.scope_id();
            world.put_scope(under, Some(ScopeId::STORE));
            world.pause(under);
            for (scope, key) in [(under, "below the store"), (ScopeId::STORE, "in the store")] {
                let event = world.event_in(scope, key);
                let task = world.kernel().bind(event).unwrap();
                assert!(
                    task.is_some(),
                    "{key}: a walk that reaches the store's id is unresolved, so only the store's pause counts"
                );
            }
            world.pause(ScopeId::STORE);
            for (scope, key) in [(under, "below again"), (ScopeId::STORE, "in again")] {
                let event = world.event_in(scope, key);
                world.held_unbound(event, key);
            }

            for shape in ["an absent parent", "a cycle", "an ill-formed scope"] {
                let world = World::new();
                let (leaf, other) = (world.scope_id(), world.scope_id());
                world.put_scope(leaf, Some(other));
                match shape {
                    "a cycle" => world.put_scope(other, Some(leaf)),
                    "an ill-formed scope" => {
                        let mut broken = world.rig.scope_record(other, None, &[other]);
                        broken.scope = leaf;
                        broken.paused_at = Some(world.now());
                        world.rig.put(Record::Scope(broken));
                    }
                    _ => {}
                }
                world.pause(leaf);
                let event = world.event_in(leaf, "unresolved");
                let task = world.kernel().bind(event).unwrap();
                assert!(
                    task.is_some(),
                    "{shape}: a time on an unresolved chain's loaded scope pauses nothing"
                );
                world.pause(ScopeId::STORE);
                let event = world.event_in(leaf, "under the store's pause");
                world.held_unbound(event, shape);
            }

            type Edit = fn(&mut Scope, ScopeId);
            let foreign: [(&str, Edit); 11] = [
                ("parent", |row, root| row.parent = Some(root)),
                ("goal version", |row, _| {
                    row.goal_version = GoalVersion::INITIAL.successor().unwrap();
                }),
                ("publish", |row, _| {
                    row.authority = Authority::empty().with_publish(tracker());
                }),
                ("read", |row, root| {
                    row.authority = Authority::empty().with_read(CompartmentId::of(root));
                }),
                ("budget", |row, _| {
                    row.budget = Budget::capped_at(Cost::from_billionths(1));
                }),
                ("scope", |row, root| row.scope = root),
                ("compartment", |row, root| {
                    row.compartment = CompartmentId::of(root);
                }),
                ("name", |row, _| row.name = ScopeName::new("store").unwrap()),
                ("alias", |row, _| {
                    row.aliases = AliasSet::new([Alias::new("store").unwrap()]).unwrap();
                }),
                ("purpose", |row, _| {
                    row.purpose = Some(Purpose::new("Hold the store's pause.").unwrap());
                }),
                ("state", |row, _| row.state = ScopeState::Archived),
            ];
            for (field, edit) in foreign {
                for paused in [false, true] {
                    let world = World::new();
                    let lease = world.leased("goal");
                    let request = world.effect("comment", &payload);
                    let operation = world.kernel().request_effect(&lease, request).unwrap();
                    let mut row = Scope::store(world.now());
                    row.paused_at = paused.then(|| world.now());
                    edit(&mut row, world.rig.scope);
                    world.rig.put(Record::Scope(row));
                    let event = world.event_in(world.rig.scope, "foreign");
                    let (before, draws) = (support::snapshot(world.observer()), world.draws());
                    let tally = || {
                        (
                            world.caller().commits(),
                            world.store.commit_attempts().len(),
                        )
                    };
                    let commits = tally();
                    let bound = world.kernel().bind(event);
                    assert_eq!(
                        bound,
                        Err(KernelError::Unavailable),
                        "{field}, paused {paused}: a foreign row at the store's key"
                    );
                    assert_eq!(support::snapshot(world.observer()), before, "{field}");
                    assert_eq!(
                        world.draws(),
                        draws,
                        "{field}: the refused bind draws nothing"
                    );
                    assert_eq!(
                        tally(),
                        commits,
                        "{field}: the refused bind applies no commit and tries none"
                    );
                    let (observer, caller) = (world.observer(), world.caller());
                    let sent = || world.kernel().dispatch(&lease, operation);
                    let unavailable = KernelError::Unavailable;
                    assert_refused(observer, caller, &world.rig.destination, unavailable, sent);
                    assert_eq!(
                        tally(),
                        commits,
                        "{field}: the refused dispatch tries no commit"
                    );
                }
            }
        }

        #[test]
        fn bind_propagates_pause_read_failure_before_minting() {
            let mut stream = Stream::new(
                tod_seed(),
                "bind_propagates_pause_read_failure_before_minting",
            );
            let depth = stream.between(1, 4) as usize;
            let pick = stream.index(depth + 1);
            let world = World::new();
            let chain = world.chain(depth);
            let event = world.event_in(chain[depth], "unbound");
            let draws = world.draws();
            let attempts = world.store.commit_attempts().len();
            let kinds = [
                PortErrorKind::Unavailable,
                PortErrorKind::Refused,
                PortErrorKind::OutcomeUnknown,
            ];
            let mut fired = 0;
            for kind in kinds {
                for scope in [ScopeId::STORE, chain[pick]] {
                    world.store.fail_get_of(Key::Scope(scope), kind);
                    assert_refused(
                        world.observer(),
                        world.caller(),
                        &world.rig.destination,
                        KernelError::Unavailable,
                        || world.kernel().bind(event),
                    );
                    fired += 1;
                    assert_eq!(world.store.ran().read_faults, fired, "{kind:?}, {scope:?}");
                    assert_eq!(world.draws(), draws, "{kind:?}: failed read of {scope:?}");
                    let tried = world.store.commit_attempts().len();
                    assert_eq!(tried, attempts, "{kind:?}, {scope:?}: no commit is tried");
                }
            }
            assert!(world.kernel().bind(event).unwrap().is_some());
        }

        #[test]
        fn dispatch_propagates_pause_read_failure_before_mark_or_lookup() {
            let mut stream = Stream::new(
                tod_seed(),
                "dispatch_propagates_pause_read_failure_before_mark_or_lookup",
            );
            let depth = stream.between(1, 4) as usize;
            let picks = [stream.index(depth + 1), stream.index(depth + 1)];
            let world = World::new();
            let chain = world.chain(depth);
            let lease = world.kernel().claim(world.task_in(chain[depth])).unwrap();
            let request = world.effect("comment", "read failure");
            let id = world.kernel().request_effect(&lease, request).unwrap();
            let mut fired = 0;
            let states = [OperationState::Intended, OperationState::Dispatched];
            let kinds = [
                PortErrorKind::Unavailable,
                PortErrorKind::Refused,
                PortErrorKind::OutcomeUnknown,
            ];
            for (state, pick) in states.into_iter().zip(picks) {
                assert_eq!(world.operation(id).0, state);
                for (kind, scope) in kinds
                    .into_iter()
                    .flat_map(|kind| [ScopeId::STORE, chain[pick]].map(|scope| (kind, scope)))
                {
                    world.store.fail_get_of(Key::Scope(scope), kind);
                    let attempts = world.store.commit_attempts().len();
                    assert_refused(
                        world.observer(),
                        world.caller(),
                        &world.rig.destination,
                        KernelError::Unavailable,
                        || world.kernel().dispatch(&lease, id),
                    );
                    fired += 1;
                    let label = format!("{state:?}, {kind:?}, {scope:?}");
                    assert_eq!(world.store.ran().read_faults, fired, "{label}");
                    let tried = world.store.commit_attempts().len();
                    assert_eq!(tried, attempts, "{label}: no commit is tried");
                }
                if state == OperationState::Intended {
                    world.rig.destination.fail_next(PortErrorKind::Unavailable);
                    assert_eq!(
                        world.kernel().dispatch(&lease, id),
                        Err(KernelError::Unavailable)
                    );
                }
            }
            assert_eq!(
                world.kernel().dispatch(&lease, id),
                Ok(OperationState::Confirmed)
            );
        }

        #[test]
        fn pause_racing_a_bind_wins() {
            let mut stream = Stream::new(tod_seed(), "pause_racing_a_bind_wins");
            let mut ways = [
                Race::FirstPause,
                Race::AfterResume,
                Race::Root,
                Race::Ancestor,
                Race::Leaf,
                Race::AbsentLeaf,
                Race::AbsentParent,
            ];
            stream.shuffle(&mut ways);
            let plans: Vec<(usize, usize)> = ways
                .iter()
                .map(|_| {
                    let depth = stream.between(2, 4) as usize;
                    (depth, 1 + stream.index(depth - 1))
                })
                .collect();
            let order = stream.between(2, 4) as usize;
            let later = stream.between(1, 5_000);
            for (way, (depth, middle)) in ways.into_iter().zip(plans) {
                let world = World::new();
                let chain = world.chain(depth);
                let mut scope = *chain.last().unwrap();
                let (held, hook) = match way {
                    Race::FirstPause => (
                        ScopeId::STORE,
                        Box::new(world.pause_hook(ScopeId::STORE)) as Hook,
                    ),
                    Race::AfterResume => {
                        world.pause(ScopeId::STORE);
                        world.resume(ScopeId::STORE);
                        assert!(world.scope(ScopeId::STORE).is_some());
                        (
                            ScopeId::STORE,
                            Box::new(world.pause_hook(ScopeId::STORE)) as Hook,
                        )
                    }
                    Race::Root | Race::Ancestor | Race::Leaf => {
                        let held = match way {
                            Race::Root => chain[0],
                            Race::Leaf => scope,
                            _ => chain[middle],
                        };
                        (held, Box::new(world.pause_hook(held)) as Hook)
                    }
                    Race::AbsentLeaf => {
                        let reads = [world.rig.scope];
                        let absent = world.scope_id();
                        let mut leaf = world.rig.scope_record(absent, Some(scope), &reads);
                        leaf.paused_at = Some(world.now());
                        scope = absent;
                        let hook = peer_put(&world.rig, Record::Scope(leaf));
                        (absent, Box::new(hook) as Hook)
                    }
                    Race::AbsentParent => {
                        let reads = [world.rig.scope];
                        let (orphan, absent) = (world.scope_id(), world.scope_id());
                        world.put_scope(orphan, Some(absent));
                        let mut parent = world.rig.scope_record(absent, Some(scope), &reads);
                        parent.paused_at = Some(world.now());
                        scope = orphan;
                        let hook = peer_put(&world.rig, Record::Scope(parent));
                        (absent, Box::new(hook) as Hook)
                    }
                };
                let event = world.event_in(scope, "raced");
                world.store.before_commit(hook);
                assert_eq!(world.kernel().bind(event), Ok(None), "{way:?}");
                assert_eq!(
                    world.store.ran().before_commit,
                    1,
                    "{way:?}: the hook fired"
                );
                let attempts = world.store.commit_attempts();
                assert_eq!(
                    attempts,
                    vec![Err(CommitError::Conflict(Key::Scope(held)))],
                    "{way:?}: the one commit is refused on the paused scope"
                );
                assert!(world.tasks().is_empty(), "{way:?}: no task is stored");
                assert_eq!(world.event_row(event).0.task, None, "{way:?}");
                assert!(world.scope(held).unwrap().0.paused_at.is_some());
            }

            let world = World::new();
            let chain = world.chain(order);
            let event = world.event_in(*chain.last().unwrap(), "ordered");
            let seen = world.seen_at_the_store_read(&chain);
            let clock = world.rig.worker_store();
            let moved = Timestamp::from_millis(world.now().as_millis() + later);
            world
                .store
                .after_get(Key::Scope(chain[0]), move || clock.advance(later));
            let before = (world.chain_reads(&chain), world.draws());
            let task = world.kernel().bind(event).unwrap();
            assert!(task.is_some());
            assert_eq!(
                *locked(&seen),
                Some(before),
                "bind reads the store's scope before the chain and before its draw"
            );
            assert_eq!(world.store.ran().after_get, 2, "both hooks fired");
            assert_eq!(
                world.now(),
                moved,
                "the root's read moved the store's clock"
            );
            let task = task.expect("a new task");
            assert_eq!(
                world.rig.task(task).0.created_at,
                moved,
                "bind reads the store's time after the chain's last scope row"
            );
        }

        #[test]
        fn pause_racing_a_mark_wins() {
            let mut stream = Stream::new(tod_seed(), "pause_racing_a_mark_wins");
            let mut ways = [Race::FirstPause, Race::AfterResume];
            stream.shuffle(&mut ways);
            let payloads: Vec<String> = ways
                .iter()
                .map(|_| format!("note {}", stream.draw()))
                .collect();
            let again = format!("again {}", stream.draw());
            let rechecked = [false, true].map(|_| format!("held {}", stream.draw()));
            let ordered = format!("ordered {}", stream.draw());
            let marked = [false, true].map(|_| format!("marked {}", stream.draw()));
            let order = stream.between(2, 4) as usize;
            for (way, payload) in ways.into_iter().zip(payloads) {
                let world = World::new();
                if let Race::AfterResume = way {
                    world.pause(ScopeId::STORE);
                    world.resume(ScopeId::STORE);
                }
                let lease = world.leased("goal");
                let request = world.effect("comment", &payload);
                let operation = world.kernel().request_effect(&lease, request).unwrap();
                let before = world.operation(operation);
                world.store.before_commit(world.pause_hook(ScopeId::STORE));
                let log = world.rig.destination.log();
                let attempts = world.store.commit_attempts().len();
                let sent = world.kernel().dispatch(&lease, operation);
                assert_eq!(sent, Err(PUBLISH), "{way:?}");
                assert_eq!(
                    world.store.ran().before_commit,
                    1,
                    "{way:?}: the hook fired"
                );
                let tried = world.store.commit_attempts();
                assert_eq!(
                    tried[attempts..],
                    [Err(CommitError::Conflict(Key::Scope(ScopeId::STORE)))],
                    "{way:?}: the one mark's commit is refused on the store's scope"
                );
                assert_eq!(
                    world.operation(operation),
                    before,
                    "{way:?}: no mark is stored"
                );
                assert_eq!(
                    world.rig.destination.log(),
                    log,
                    "{way:?}: no destination call"
                );
            }

            let world = World::new();
            let lease = world.leased("goal");
            let request = world.effect("again", &again);
            let operation = world.kernel().request_effect(&lease, request).unwrap();
            world.rig.destination.fail_next(PortErrorKind::Unavailable);
            assert!(world.kernel().dispatch(&lease, operation).is_err());
            assert_eq!(world.rig.destination.faults_ran(), 1, "the delivery failed");
            assert_eq!(world.operation(operation).0, OperationState::Dispatched);
            assert!(world.rig.ports.destination().writes(&tracker()).is_empty());
            let before = world.operation(operation);
            world.store.before_commit(world.pause_hook(ScopeId::STORE));
            let log = world.rig.destination.log().len();
            let attempts = world.store.commit_attempts().len();
            assert_eq!(
                world.kernel().dispatch(&lease, operation),
                Err(KernelError::Contended),
                "a send again whose mark a pause fails behind its lookup answers Contended"
            );
            assert_eq!(world.store.ran().before_commit, 1, "the hook fired");
            assert_eq!(
                world.store.commit_attempts()[attempts..],
                [Err(CommitError::Conflict(Key::Scope(ScopeId::STORE)))],
                "a send again's mark is refused on the store's scope"
            );
            assert_eq!(world.operation(operation), before, "no mark is stored");
            let verbs: Vec<_> = world.rig.destination.log()[log..]
                .iter()
                .map(|call| call.verb)
                .collect();
            assert_eq!(verbs, ["lookup"], "one lookup and no delivery");
            let attempts = world.store.commit_attempts().len();
            world.refused(&lease, operation);
            assert_eq!(
                world.store.commit_attempts().len(),
                attempts,
                "the next call answers the denial and tries no commit"
            );
            assert_eq!(world.operation(operation), before, "no mark is stored");

            for (resumes, payload) in [false, true].into_iter().zip(rechecked) {
                let world = World::new();
                let lease = world.leased("goal");
                let request = world.effect("held", &payload);
                let operation = world.kernel().request_effect(&lease, request).unwrap();
                let (mut ports, killed) = world.rig.worker_ports();
                killed.records().kill_after(1);
                ports.destination = world.rig.ports.ports().destination;
                let worker = WorkerId::mint(world.rig.at(), world.rig.draw()).unwrap();
                let killer = Kernel::new(ports, worker);
                assert_eq!(
                    killer.dispatch(&lease, operation),
                    Err(KernelError::Unavailable)
                );
                assert_eq!(world.operation(operation).0, OperationState::Dispatched);
                if resumes {
                    world.pause(ScopeId::STORE);
                }
                let peer = world.paused_scope(ScopeId::STORE, (!resumes).then(|| world.now()));
                let put = peer_put(&world.rig, Record::Scope(peer));
                let handoff = Handoff::new();
                let (hand, watch) = (handoff.clone(), world.rig.worker_store());
                world.store.after_get(Key::Scope(ScopeId::STORE), move || {
                    put();
                    hand.hand(&watch);
                });
                let before = world.operation(operation);
                let log = world.rig.destination.log().len();
                let attempts = world.store.commit_attempts().len();
                let sent = if resumes {
                    world.kernel().dispatch(&lease, operation)
                } else {
                    let mut answer = None;
                    let (observer, caller) = (world.observer(), world.caller());
                    let call = || {
                        let sent = world.kernel().dispatch(&lease, operation);
                        answer = Some(sent.clone());
                        sent
                    };
                    let destination = &world.rig.destination;
                    assert_refused_after_hook(
                        observer,
                        caller,
                        destination,
                        &handoff,
                        PUBLISH,
                        call,
                    );
                    answer.expect("the dispatch ran")
                };
                assert_eq!(world.store.ran().after_get, 1, "{resumes}: the hook fired");
                let calls = world.rig.destination.log()[log..].to_vec();
                let tried = world.store.commit_attempts()[attempts..].to_vec();
                if resumes {
                    assert_eq!(
                        sent,
                        Ok(OperationState::Confirmed),
                        "a resume before the recheck"
                    );
                    let verbs: Vec<_> = calls.iter().map(|call| call.verb).collect();
                    assert_eq!(verbs, ["lookup"], "the held write is looked up");
                    world.confirmed(operation, "a resume before the recheck");
                    assert_eq!(
                        world.operation(operation).1,
                        before.1 + 1,
                        "the confirmation takes one store version"
                    );
                    assert_eq!(tried, [Ok(())], "the caller's one commit is the outcome");
                } else {
                    assert_eq!(sent, Err(PUBLISH), "a pause before the recheck");
                    assert_eq!(world.operation(operation), before);
                    assert!(calls.is_empty(), "no lookup: {calls:?}");
                    assert_eq!(tried, [], "the denied call tries no commit");
                    let rule = "a denial behind the recheck attempts no commit";
                    assert_eq!(world.store.commit_attempts().len(), attempts, "{rule}");
                }
            }

            for (inside, payload) in [false, true].into_iter().zip(marked) {
                let world = World::new();
                let lease = world.leased("goal");
                let request = world.effect("marked", &payload);
                let operation = world.kernel().request_effect(&lease, request).unwrap();
                let pause = world.pause_hook(ScopeId::STORE);
                if inside {
                    world.rig.destination.on_deliver(pause);
                } else {
                    let mut pause = Some(pause);
                    world.store.record_commits(move |_| {
                        if let Some(pause) = pause.take() {
                            pause();
                        }
                    });
                }
                let log = world.rig.destination.log().len();
                let sent = world.kernel().dispatch(&lease, operation);
                assert_eq!(
                    sent,
                    Ok(OperationState::Confirmed),
                    "{inside}: a mark that committed before the pause makes its delivery"
                );
                assert!(world.scope(ScopeId::STORE).unwrap().0.paused_at.is_some());
                assert_eq!(world.operation(operation).0, OperationState::Confirmed);
                let verbs: Vec<_> = world.rig.destination.log()[log..]
                    .iter()
                    .map(|call| call.verb)
                    .collect();
                assert_eq!(verbs, ["deliver"], "{inside}");
                let sends = world.rig.ports.destination().sends(&tracker());
                assert_eq!(sends, vec![operation], "{inside}");
            }

            let world = World::new();
            let chain = world.chain(order);
            let task = world.task_in(*chain.last().unwrap());
            let lease = world.kernel().claim(task).unwrap();
            let request = world.effect("ordered", &ordered);
            let operation = world.kernel().request_effect(&lease, request).unwrap();
            let seen = world.seen_at_the_store_read(&chain);
            let before = (world.chain_reads(&chain), world.draws());
            let sent = world.kernel().dispatch(&lease, operation);
            assert_eq!(sent, Ok(OperationState::Confirmed));
            assert_eq!(
                *locked(&seen),
                Some(before),
                "the mark reads the store's scope before the chain"
            );
        }

        #[test]
        fn paused_chain_sends_nothing_and_resumes() {
            let mut stream = Stream::new(tod_seed(), "paused_chain_sends_nothing_and_resumes");
            let payloads: Vec<String> = (0..10)
                .map(|n| format!("send {n} {}", stream.draw()))
                .collect();
            let gap = stream.between(0, 1_000);
            let depth = stream.between(2, 4) as usize;
            let world = World::new();
            let a = world.leased("a");
            let [again, receipted, looked] =
                [("held", 0), ("receipt", 1), ("lookup", 2)].map(|(kind, payload)| {
                    let request = world.effect(kind, &payloads[payload]);
                    let id = world.kernel().request_effect(&a, request).unwrap();
                    let (mut ports, killed) = world.rig.worker_ports();
                    killed.records().kill_after(1);
                    ports.destination = world.rig.ports.ports().destination;
                    let worker = WorkerId::mint(world.rig.at(), world.rig.draw()).unwrap();
                    let killer = Kernel::new(ports, worker);
                    assert_eq!(killer.dispatch(&a, id), Err(KernelError::Unavailable));
                    assert_eq!(world.rig.operation(id).state, OperationState::Dispatched);
                    id
                });
            let second = world.take_in("b");
            let (reads, gets) = (world.store.clock_reads(), world.store.gets().len());
            let drawn = world.draws();
            let b = world.kernel().bind(second).unwrap().expect("a task for b");
            let rule = "the creating bind reads the store's clock once";
            assert_eq!(world.store.clock_reads() - reads, 1, "{rule}");
            let rule = "the creating bind draws once, for the task's id";
            assert_eq!(world.draws() - drawn, 1, "{rule}");
            let read = world.store.gets();
            let rows = read[gets..]
                .iter()
                .filter(|key| !matches!(key, Key::Scope(_)));
            let rows: Vec<&Key> = rows.collect();
            let rule = "the creating bind reads the event once and beside it scope rows alone";
            assert_eq!(rows, [&Key::Event(second)], "{rule}");
            let c = world.leased("c");
            let request = world.effect("cancelled", &payloads[3]);
            let cancelled = world.kernel().request_effect(&c, request).unwrap();
            let s = world.leased("s");
            let request = world.effect("stale", &payloads[4]);
            let stale_op = world.kernel().request_effect(&s, request).unwrap();
            let stale = Lease::new(s.task, FencingToken::INITIAL, s.expires_at);
            assert_ne!(stale.token, s.token);
            let u = world.leased("u");
            let outcomes = [
                (PortErrorKind::OutcomeUnknown, OperationState::Unknown, 8),
                (PortErrorKind::Refused, OperationState::Failed, 9),
            ];
            let [unknown, failed] = outcomes.map(|(kind, state, payload)| {
                let request =
                    world.effect(&format!("{state:?}").to_lowercase(), &payloads[payload]);
                let id = world.kernel().request_effect(&u, request).unwrap();
                world.rig.destination.fail_next(kind);
                let _ = world.kernel().dispatch(&u, id);
                assert_eq!(world.operation(id).0, state);
                id
            });

            let chain = world.chain(depth);
            let branch = *chain.last().unwrap();
            let held = world.kernel().claim(world.task_in(branch)).unwrap();
            let request = world.effect("branch", &payloads[6]);
            let branched = world.kernel().request_effect(&held, request).unwrap();
            for scope in chain {
                world.pause(scope);
                world.refused(&held, branched);
                world.resume(scope);
            }
            world.pause(branch);
            world.refused(&held, branched);

            world.advance(gap);
            let lease = world.kernel().claim(b).unwrap();
            let later = world.scope_id();
            let rooted = world.kernel().claim(world.task_in(later)).unwrap();
            world.pause(ScopeId::STORE);
            world.put_scope(later, None);
            let first = world.effect("first", &payloads[5]);
            let step = Step::new(vec![second], vec![], vec![first.clone()], StepEnd::Continue);
            assert_eq!(world.kernel().commit_step(&lease, step), Ok(()));
            assert_eq!(world.rig.event_status(second), EventStatus::Handled);
            let rows = world.observer().scan(RecordKind::Operation).unwrap();
            let intents: Vec<Key> = rows.iter().map(|row| row.record().key()).collect();
            let fresh = world.kernel().request_effect(&lease, first).unwrap();
            assert!(
                intents.contains(&Key::Operation(fresh)),
                "the step wrote the intent"
            );
            assert_eq!(world.operation(fresh).0, OperationState::Intended);
            world.refused(&lease, fresh);
            world.refused(&a, again);

            let request = world.effect("late", &payloads[7]);
            let late = world.kernel().request_effect(&rooted, request).unwrap();
            world.refused(&rooted, late);

            let writes = world.rig.ports.destination().writes(&tracker());
            let write = writes
                .iter()
                .find(|write| write.operation_id() == receipted);
            let receipt = write.expect("the held write").receipt().clone();
            let confirmed = Ok(OperationState::Confirmed);
            let (reads, draws) = (world.store.clock_reads(), world.draws());
            let gets = world.store.gets().len();
            let given = world.kernel().record_receipt(receipted, receipt.clone());
            assert_eq!(given, confirmed);
            let rule = "the receipt's outcome commit reads the store's clock once";
            assert_eq!(world.store.clock_reads() - reads, 1, "{rule}");
            let rule = "the receipt's outcome commit reads the operation's row and no other record";
            let read = [Key::Operation(receipted)];
            assert_eq!(world.store.gets()[gets..], read, "{rule}");
            assert_eq!(world.operation(receipted).0, OperationState::Confirmed);
            let (reads, before) = (
                world.store.clock_reads(),
                support::snapshot(world.observer()),
            );
            assert_eq!(world.kernel().record_receipt(receipted, receipt), confirmed);
            let rule =
                "a receipt given again over a Confirmed row reads no clock and writes nothing";
            assert_eq!(world.store.clock_reads(), reads, "{rule}");
            assert_eq!(support::snapshot(world.observer()), before, "{rule}");
            assert_eq!(world.draws(), draws, "neither receipt draws");
            assert_eq!(world.kernel().reconcile(looked), confirmed);
            assert_eq!(world.kernel().cancel_task(c.task), Ok(()));
            assert_eq!(world.rig.task(c.task).0.state, TaskState::Cancelled);
            let answer = world.unwritten("a cancelled task", &[], || {
                world.kernel().dispatch(&c, cancelled)
            });
            assert_eq!(answer, Err(KernelError::TaskCancelled));
            let fenced = [Err(CommitError::Fenced(stale.task))];
            let answer = world.unwritten("a stale lease", &fenced, || {
                world.kernel().dispatch(&stale, stale_op)
            });
            assert_eq!(answer, Err(KernelError::LeaseLost));
            let answer = world.unwritten("a settled operation", &[], || {
                world.kernel().dispatch(&a, looked)
            });
            assert_eq!(answer, confirmed, "a settled operation");
            let answer = world.unwritten("an unknown outcome", &[], || {
                world.kernel().dispatch(&u, unknown)
            });
            assert_eq!(answer, Err(KernelError::OutcomeUnknown));
            let answer = world.unwritten("a failed operation", &[], || {
                world.kernel().dispatch(&u, failed)
            });
            assert_eq!(answer, Ok(OperationState::Failed));

            world.resume(ScopeId::STORE);
            world.refused(&held, branched);
            world.resume(branch);
            for (lease, id) in [
                (&lease, fresh),
                (&a, again),
                (&rooted, late),
                (&held, branched),
            ] {
                assert_eq!(world.kernel().dispatch(lease, id), confirmed);
                world.confirmed(id, "a send after the resume");
            }
            let sends = world.rig.ports.destination().sends(&tracker());
            for id in [fresh, again, late, branched, receipted, looked] {
                let landed = sends.iter().filter(|sent| **sent == id).count();
                assert_eq!(landed, 1, "each send lands once");
            }
        }

        #[test]
        fn paused_store_takes_in_as_before() {
            let mut stream = Stream::new(tod_seed(), "paused_store_takes_in_as_before");
            let distinct = stream.between(2, 12) as usize;
            let mut keys: Vec<String> = (0..distinct).map(|n| format!("k{n}")).collect();
            for _ in 0..stream.between(1, 4) {
                let again = keys[stream.index(distinct)].clone();
                keys.push(again);
            }
            stream.shuffle(&mut keys);
            let chunks: Vec<usize> = keys.iter().map(|_| stream.between(1, 3) as usize).collect();
            let [open, paused] = [World::new(), World::new()];
            paused.pause(ScopeId::STORE);
            let task = paused.task_in(paused.rig.scope);
            let mut bound = 0;
            for (key, chunk) in keys.iter().zip(chunks) {
                let taken = [&open, &paused].map(|world| {
                    world
                        .rig
                        .ports
                        .intake()
                        .push(&world.rig.source, arrival(key));
                    let outcome = world.kernel().intake(&world.rig.source, chunk).unwrap();
                    for &event in &outcome.stored {
                        bound += usize::from(world.kernel().bind(event).unwrap().is_some());
                    }
                    (outcome.stored.len(), outcome.duplicates, outcome.position)
                });
                assert_eq!(taken[0], taken[1], "{key}");
            }
            assert_eq!(paused.kernel().cancel_task(task), Ok(()));
            assert_eq!(paused.rig.task(task).0.state, TaskState::Cancelled);
            let events = |world: &World| {
                let rows = world.observer().scan(RecordKind::Event).unwrap();
                let events = rows.into_iter().map(|row| match row.into_record() {
                    Record::Event(event) => event,
                    other => panic!("{other:?} under an event key"),
                });
                events.collect::<Vec<_>>()
            };
            let compared = |world: &World| {
                let mut events: Vec<_> = events(world)
                    .into_iter()
                    .map(|event| {
                        (
                            event.delivery_id,
                            event.payload_hash,
                            event.status,
                            event.scope,
                        )
                    })
                    .collect();
                events.sort_by_key(|event| event.0.to_bytes());
                events
            };
            assert_eq!(bound, distinct, "the open store binds each event");
            assert!(
                events(&paused).iter().all(|event| event.task.is_none()),
                "the paused store binds nothing"
            );
            assert_eq!(compared(&open).len(), distinct);
            assert_eq!(compared(&open), compared(&paused));
            let source = &open.rig.source;
            assert_eq!(open.cursor(source).position, paused.cursor(source).position);
            let cursor = Key::SourceCursor(source.clone());
            assert_eq!(
                paused.rig.row(&cursor),
                open.rig.row(&cursor),
                "the paused store's cursor row is the open store's, each field and the version"
            );
            let acked = |world: &World| world.rig.ports.intake().acked(source);
            assert_eq!(acked(&open), acked(&paused));
        }

        #[test]
        fn a_pause_changes_no_other_verb() {
            let mut stream = Stream::new(tod_seed(), "a_pause_changes_no_other_verb");
            let script = Script {
                gap: stream.between(1, 1_000),
                wait_ms: stream.between(1_000, 5_000),
                payloads: [0, 1, 2, 3].map(|n| format!("other {n} {}", stream.draw())),
            };
            // Every row but the paused scope's, with the counts of draws, blob puts and the kernel's commits,
            // the acknowledged position and the destination's log.
            let state = |world: &World, held: ScopeId| {
                let mut rows = support::snapshot(world.observer());
                rows.retain(|row| row.record().key() != Key::Scope(held));
                let acked = world.rig.ports.intake().acked(&world.rig.source);
                let counts = (world.draws(), world.puts(), world.caller().commits());
                (rows, counts, acked, world.rig.destination.log())
            };
            let open = World::new();
            let told = other_verbs(&open, &script, None);
            let refusal = told.answers.iter().find(|answer| answer.contains("Err("));
            assert_eq!(refusal, None, "the open store answers every call");
            let confirmed = "the held write: Confirmed".to_owned();
            assert!(told.answers.contains(&confirmed), "{:?}", told.answers);
            assert_eq!(told.reads.len(), told.answers.len());
            // `claim`, a creating `bind`, the `dispatch` mark, and `publish_denial` call `load_store_scope`.
            let claims = ["claim", "claim after the park", "claim of a further task"];
            for (verb, [store, _]) in &told.reads {
                let once = usize::from(claims.contains(&verb.as_str()));
                assert_eq!(*store, once, "{verb} reads the store's scope row");
            }
            let walks_the_chain = ["read", "wake_context"];
            for (verb, [_, root]) in &told.reads {
                if !walks_the_chain.contains(&verb.as_str()) {
                    assert_eq!(*root, 0, "{verb} reads the root's scope row");
                }
            }
            let binds = ["bind a named event", "bind a completion", "bind it again"];
            for bind in binds {
                let told = told.reads.iter().filter(|(verb, _)| verb == bind).count();
                assert_eq!(told, 1, "the script runs {bind}");
            }
            for held in [ScopeId::STORE, open.rig.scope] {
                let paused = World::new();
                let under = other_verbs(&paused, &script, Some(held));
                assert_eq!(
                    under.answers, told.answers,
                    "{held:?}: each answer under the pause"
                );
                assert_eq!(
                    under.reads, told.reads,
                    "{held:?}: each verb reads the store's scope row and the root's row as on the open store"
                );
                assert!(paused.scope(held).unwrap().0.paused_at.is_some());
                let (mut fields, version) = paused.scope(held).unwrap();
                let lifts = if held == ScopeId::STORE { 3 } else { 0 };
                assert_eq!(under.lifts, lifts, "{held:?}: the lifts of the pause");
                let (written, at) = under.pinned.clone().expect("the row as the pause wrote it");
                assert_eq!(
                    fields, written,
                    "{held:?}: the paused row stands, each field as the pause wrote it"
                );
                assert_eq!(
                    version,
                    at + 2 * lifts,
                    "{held:?}: the version as the pause wrote it, two higher for each lift"
                );
                fields.paused_at = None;
                match open.scope(held) {
                    Some((row, open_version)) => {
                        assert_eq!(fields, row, "{held:?}: the fields beside paused_at");
                        let puts = 1 + 2 * lifts;
                        assert_eq!(
                            version,
                            open_version + puts,
                            "{held:?}: the pause's put and two for each lift"
                        );
                    }
                    None => assert_eq!(fields, Scope::store(fields.created_at), "{held:?}"),
                }
                assert_eq!(
                    state(&paused, held),
                    state(&open, held),
                    "{held:?}: the stores differ in the paused scope alone"
                );
                let task = paused.task_in(paused.rig.scope);
                let puts = paused.puts();
                let read = paused.unwritten("publish_denial", &[], || {
                    paused.kernel().publish_denial(task, &tracker())
                });
                let named = Ok(Some(Denial::Paused { scope: held }));
                assert_eq!(
                    read, named,
                    "{held:?}: publish_denial names the paused scope"
                );
                let rule = "publish_denial puts no blob";
                assert_eq!(paused.puts(), puts, "{held:?}: {rule}");
            }
        }

        #[test]
        fn stale_alert_once_for_each_good_check() {
            let mut stream = Stream::new(tod_seed(), "stale_alert_once_for_each_good_check");
            let later = stream.between(1, 5_000);
            let checked = stream.between(1, 5_000);
            let failures: Vec<u64> = (0..stream.between(1, 4))
                .map(|_| stream.between(1, STALE_AFTER_MS / 4))
                .collect();
            let world = World::new();
            let other = world.rig.other_worker();
            let source = world.rig.source.clone();

            world
                .observer()
                .set(Timestamp::from_millis(START + STALE_AFTER_MS));
            assert_eq!(world.raise(), vec![], "no note at the bound");
            assert!(world.notes().is_empty());
            world.advance(1);
            let onset = START + STALE_AFTER_MS;
            let first = world.stale_id(onset);
            let cursor_key = Key::SourceCursor(source.clone());
            let (cursor_version, raised_at) = (world.rig.row(&cursor_key).version(), world.now());
            assert_eq!(
                world.raise(),
                vec![first],
                "a never-checked cursor ages from its creation"
            );
            assert_eq!(
                world.rig.row(&cursor_key).version(),
                cursor_version,
                "a stale-only commit checks the cursor and leaves its version"
            );
            let cursor = world.cursor(&source);
            let alert = Alert::StaleIntake {
                source: source.clone(),
                onset: Timestamp::from_millis(onset),
            };
            let built = alert.note(cursor.scope, cursor.compartment, raised_at);
            assert_ne!(raised_at, Timestamp::from_millis(onset));
            assert_eq!(
                world.notes(),
                vec![built.unwrap()],
                "the note as the builder makes it"
            );
            let time = NoteId::mint(Timestamp::from_millis(onset), 0).unwrap();
            assert_eq!(
                first.to_bytes()[..6],
                time.to_bytes()[..6],
                "the id carries the onset"
            );
            world.advance(later);
            assert_eq!(
                other.raise_alerts(&source),
                Ok(vec![]),
                "a second worker in the episode"
            );
            let replay = || {
                let attempts = world.store.commit_attempts().len();
                (support::snapshot(world.observer()), world.puts(), attempts)
            };
            let before = replay();
            assert_eq!(world.raise(), vec![]);
            assert_eq!(replay(), before, "a replay in the episode writes nothing");
            assert_eq!(world.note_ids(), vec![first]);
            let note = &world.notes()[0];
            assert_eq!(note.sources, vec![Key::SourceCursor(source.clone())]);
            let onset = Timestamp::from_millis(onset);
            let text = Alert::StaleIntake {
                source: source.clone(),
                onset,
            }
            .text();
            assert_eq!(note.body, ContentHash::of(text.as_bytes()));
            let compartment = CompartmentId::of(world.rig.scope);
            let stored = world
                .rig
                .ports
                .ports()
                .blob_store
                .get(compartment, &note.body)
                .unwrap();
            assert_eq!(
                stored.as_deref(),
                Some(text.as_bytes()),
                "the text stands in the cursor's compartment"
            );

            world.good_check();
            let base = world.now().as_millis();
            world.advance(STALE_AFTER_MS);
            assert_eq!(world.raise(), vec![]);
            world.advance(1);
            let second = world.stale_id(base + STALE_AFTER_MS);
            world.pause(ScopeId::STORE);
            world.pause(world.rig.scope);
            assert_eq!(
                other.raise_alerts(&source),
                Ok(vec![second]),
                "a good check and a second aging, raised under a pause"
            );
            world.resume(ScopeId::STORE);
            world.resume(world.rig.scope);
            assert_eq!(world.raise(), vec![]);

            world.advance(checked);
            world.good_check();
            world.advance(STALE_AFTER_MS + 1);
            let attempts = world.store.commit_attempts().len();
            let peer = world.rig.other_worker();
            let hooked = source.clone();
            world.store.before_commit(move || {
                peer.intake(&hooked, 8).unwrap();
            });
            assert_eq!(
                world.raise(),
                vec![],
                "a good check that lands first cancels the alert"
            );
            assert_eq!(world.store.ran().before_commit, 1, "the hook fired");
            let tried = world.store.commit_attempts();
            let refused = Err(CommitError::Conflict(Key::SourceCursor(source.clone())));
            assert_eq!(tried[attempts..], [refused], "{tried:?}");
            assert_eq!(world.note_ids().len(), 2);

            let base = world.now().as_millis();
            for gap in &failures {
                world.advance(*gap);
                world.failed_read();
            }
            let elapsed = world.now().as_millis() - base;
            world.advance(STALE_AFTER_MS + 1 - elapsed);
            world.failed_read();
            let third = world.stale_id(base + STALE_AFTER_MS);
            assert_eq!(world.raise(), vec![third], "failed reads move no onset");
            world.advance(1);
            world.failed_read();
            assert_eq!(world.raise(), vec![]);
            let mut all = vec![first, second, third];
            all.sort();
            assert_eq!(world.note_ids(), all);
            let unregistered = SourceId::new("nobody").unwrap();
            let puts = world.puts();
            let raised = world.unwritten("an unregistered source", &[], || {
                world.kernel().raise_alerts(&unregistered)
            });
            assert_eq!(world.puts(), puts, "an unregistered source: no text is put");
            assert_eq!(
                raised,
                Err(KernelError::NotFound(Key::SourceCursor(unregistered)))
            );

            let late = World::new();
            late.set_cursor(|cursor| cursor.stale_after_ms = 1 << 48);
            late.observer()
                .set(Timestamp::from_millis(START + (1 << 49)));
            let (snapshot, puts) = (support::snapshot(late.observer()), late.puts());
            let raised = late.kernel().raise_alerts(&late.rig.source);
            assert_eq!(
                raised,
                Err(KernelError::OutOfRange),
                "an onset past the id range"
            );
            assert_eq!(
                (support::snapshot(late.observer()), late.puts()),
                (snapshot, puts)
            );

            let apart = World::new();
            let own = CompartmentId::of(apart.scope_id());
            apart.set_cursor(|cursor| cursor.compartment = own);
            apart
                .observer()
                .set(Timestamp::from_millis(START + STALE_AFTER_MS + 1));
            let raised = apart.stale_id(START + STALE_AFTER_MS);
            assert_eq!(apart.raise(), vec![raised]);
            let note = &apart.notes()[0];
            assert_eq!(
                note.compartment, own,
                "the note takes the cursor's compartment"
            );
            let held = |compartment| apart.blobs.get(compartment, &note.body).unwrap();
            assert_eq!(held(own).as_deref(), Some(text.as_bytes()));
            assert_eq!(held(CompartmentId::of(apart.rig.scope)), None);
        }

        #[test]
        fn slow_drain_is_one_episode() {
            let mut stream = Stream::new(tod_seed(), "slow_drain_is_one_episode");
            let threshold = stream.between(7_000, 20_000);
            let backlog = stream.between(2, 6) as usize;
            let arrivals: Vec<u64> = (0..backlog).map(|_| stream.between(1, 1_000)).collect();
            let moves: Vec<u64> = (0..backlog)
                .map(|_| stream.between(0, 3 * threshold))
                .collect();
            let inside = stream.index(backlog - 1);
            let second = stream.between(1, 4) as usize;
            let world = World::new();
            assert_ne!(threshold, PENDING_AFTER_MS);
            world.set_cursor(|cursor| {
                cursor.pending_after_ms = threshold;
                cursor.stale_after_ms = u64::MAX;
            });
            let source = world.rig.source.clone();
            let oldest = world.now().as_millis();
            let mut events = Vec::new();
            for (n, gap) in arrivals.iter().enumerate() {
                events.push(world.take_in(&format!("first {n}")));
                world.advance(*gap);
            }
            let newest = world
                .event_row(events[backlog - 1])
                .0
                .created_at
                .as_millis();
            world
                .observer()
                .set(Timestamp::from_millis(oldest + threshold));
            assert_eq!(world.raise(), vec![], "no note at the threshold");
            world
                .observer()
                .set(Timestamp::from_millis(newest + threshold + 1));
            let onset = oldest + threshold;
            let first = world.old_id(onset);
            let raised_at = world.now();
            let mut moved = world.cursor(&source);
            assert_eq!(world.raise(), vec![first]);
            let stored = Some(Timestamp::from_millis(onset));
            moved.pending_alert_at = stored;
            assert_eq!(
                world.cursor(&source),
                moved,
                "the commit changes the onset alone"
            );
            let cursor = world.cursor(&source);
            let alert = Alert::OldWork {
                source: source.clone(),
                onset: Timestamp::from_millis(onset),
            };
            let built = alert
                .note(cursor.scope, cursor.compartment, raised_at)
                .unwrap();
            assert_eq!(world.notes(), vec![built.clone()]);
            let text = world.blobs.get(built.compartment, &built.body).unwrap();
            assert_eq!(text.as_deref(), Some(alert.text().as_bytes()));
            world.store.fail_next_read(PortErrorKind::Unavailable);
            let before = (support::snapshot(world.observer()), world.puts());
            let failed = world.kernel().raise_alerts(&source);
            assert_eq!(failed, Err(KernelError::Unavailable), "a failed summary");
            assert_eq!(world.store.ran().read_faults, 1, "the fault fired");
            let after = (support::snapshot(world.observer()), world.puts());
            assert_eq!(after, before, "a failed summary writes nothing");
            world.set_cursor(|cursor| cursor.pending_alert_at = None);
            assert_eq!(world.raise(), vec![], "the note at the onset's id stands");
            assert_eq!(
                world.cursor(&source).pending_alert_at,
                stored,
                "the field takes the onset again"
            );
            assert_eq!(world.note_ids(), vec![first]);
            for (nth, (event, gap)) in events.iter().zip(&moves).take(backlog - 1).enumerate() {
                world.handle(*event);
                world.advance(*gap);
                if nth == inside {
                    world.good_check();
                    assert_eq!(
                        world.cursor(&source).pending_alert_at,
                        stored,
                        "a good read keeps the onset"
                    );
                    world.failed_read();
                    assert_eq!(
                        world.cursor(&source).pending_alert_at,
                        stored,
                        "a failed read keeps the onset"
                    );
                }
                let commits = world.caller().commits();
                assert_eq!(world.raise(), vec![], "one episode while the oldest moves");
                assert_eq!(
                    world.caller().commits(),
                    commits,
                    "an evaluation inside the episode commits nothing"
                );
                assert_eq!(world.cursor(&source).pending_alert_at, stored);
            }
            assert_eq!(world.note_ids(), vec![first]);
            let last = events[backlog - 1];
            let cursor_key = Key::SourceCursor(source.clone());
            let standing = world.rig.row(&cursor_key);
            let bound = world.kernel().bind(last).unwrap();
            let lease = world.kernel().claim(bound.expect("a task")).unwrap();
            let finish = Step::new(vec![last], vec![], vec![], StepEnd::Finish);
            assert_eq!(world.kernel().commit_step(&lease, finish), Ok(()));
            assert_eq!(world.rig.event_status(last), EventStatus::Handled);
            let summary = world.observer().pending_event_summary(&source).unwrap();
            assert_eq!(summary.count(), 0, "the step drained the backlog");
            assert_eq!(
                world.rig.row(&cursor_key),
                standing,
                "the step that handles the last pending event leaves the cursor row and its version"
            );
            let mut cleared = world.cursor(&source);
            assert!(cleared.last_failure.is_some(), "a failure stands");
            assert_eq!(
                cleared.pending_alert_at, stored,
                "the drained backlog keeps the onset until raise_alerts evaluates it"
            );
            assert_eq!(world.raise(), vec![], "the end of the episode puts no note");
            cleared.pending_alert_at = None;
            assert_eq!(
                world.cursor(&source),
                cleared,
                "the backlog cleared, and the commit changes the onset alone"
            );
            let notes = world.notes();
            assert_eq!(notes, vec![built], "the first episode leaves its one note");

            world.pause(ScopeId::STORE);
            world.pause(world.rig.scope);
            for n in 0..second {
                world
                    .rig
                    .ports
                    .intake()
                    .push(&source, arrival(&format!("second {n}")));
            }
            let backlog = world.kernel().intake(&source, second).unwrap().stored;
            assert_eq!(backlog.len(), second);
            let oldest = world.now().as_millis();
            world.advance(threshold + 1);
            let again = world.old_id(oldest + threshold);
            assert_eq!(
                world.raise(),
                vec![again],
                "a second backlog, raised under a pause of the store and of the cursor's scope"
            );
            let mut both = vec![first, again];
            both.sort();
            assert_eq!(world.note_ids(), both);

            let young = world.take_in("young");
            let born = world.event_row(young).0.created_at.as_millis();
            for event in backlog {
                world.handle(event);
            }
            world
                .observer()
                .set(Timestamp::from_millis(born + threshold));
            assert_eq!(world.raise(), vec![], "a young event at its threshold");
            assert_eq!(
                world.cursor(&source).pending_alert_at,
                None,
                "the episode ends while a young event waits"
            );
            let summary = world.observer().pending_event_summary(&source).unwrap();
            assert_eq!(summary.count(), 1, "the queue never emptied");
            world.advance(1);
            let third = world.old_id(born + threshold);
            assert_eq!(world.raise(), vec![third], "the young event's own episode");
            let onset = Some(Timestamp::from_millis(born + threshold));
            assert_eq!(world.cursor(&source).pending_alert_at, onset);
        }

        #[test]
        fn one_intake_call_stores_a_backlog_of_six() {
            let world = World::new();
            let source = &world.rig.source;
            let keys: Vec<_> = (0..6).map(|n| format!("waiting {n}")).collect();
            for key in &keys {
                world.rig.ports.intake().push(source, arrival(key));
            }
            let taken = world.kernel().intake(source, keys.len()).unwrap();
            let stored = taken.stored.iter().map(|id| world.event_row(*id).0);
            let stored: Vec<_> = stored
                .map(|event| event.delivery_id.key().as_str().to_owned())
                .collect();
            assert_eq!(stored, keys, "each waiting delivery is stored by one call");
        }

        #[test]
        fn a_drain_between_the_clock_and_the_summary_is_one_episode() {
            let mut stream = Stream::new(
                tod_seed(),
                "a_drain_between_the_clock_and_the_summary_is_one_episode",
            );
            let threshold = stream.between(7_000, 20_000);
            let gap = stream.between(1, threshold / 2);
            let step = stream.between(1, 1_000);
            let world = World::new();
            world.set_cursor(|cursor| {
                cursor.pending_after_ms = threshold;
                cursor.stale_after_ms = u64::MAX;
            });
            let source = world.rig.source.clone();
            let a = world.take_in("a");
            let a_at = world.now().as_millis();
            world.advance(gap);
            world.take_in("b");
            let b_at = world.now().as_millis();
            world
                .observer()
                .set(Timestamp::from_millis(a_at + threshold + 1));
            let first = world.old_id(a_at + threshold);
            assert_eq!(world.raise(), vec![first]);
            let (mut handled, _) = world.event_row(a);
            handled.status = EventStatus::Handled;
            let put = peer_put(&world.rig, Record::Event(handled));
            let clock = world.rig.worker_store();
            let to = Timestamp::from_millis(b_at + threshold + 1);
            world.store.before_read(move || {
                clock.set(to);
                put();
            });
            assert_eq!(world.raise(), vec![]);
            assert_eq!(world.store.ran().before_read, 1, "the hook fired");
            let onset = Some(Timestamp::from_millis(a_at + threshold));
            assert_eq!(
                world.cursor(&source).pending_alert_at,
                onset,
                "the episode keeps its first onset"
            );
            assert_eq!(world.raise(), vec![]);
            assert_eq!(world.note_ids(), vec![first], "one note for the episode");

            // The event leaves and the clock passes its threshold after the summary read it: it was never old.
            let world = World::new();
            world.set_cursor(|cursor| {
                cursor.pending_after_ms = threshold;
                cursor.stale_after_ms = u64::MAX;
            });
            let a = world.take_in("a");
            let a_at = world.now().as_millis();
            world
                .observer()
                .set(Timestamp::from_millis(a_at + threshold));
            let (mut handled, _) = world.event_row(a);
            handled.status = EventStatus::Handled;
            let put = peer_put(&world.rig, Record::Event(handled));
            let clock = world.rig.worker_store();
            let to = Timestamp::from_millis(a_at + threshold + step);
            world.store.after_read(move || {
                put();
                clock.set(to);
            });
            assert_eq!(world.raise(), vec![], "the event left before it was old");
            assert_eq!(world.store.ran().after_read, 1, "the hook fired");
            assert!(world.notes().is_empty());
            assert_eq!(world.cursor(&source).pending_alert_at, None);

            // The clock alone passes the threshold after the summary: the call plans again and raises.
            let world = World::new();
            world.set_cursor(|cursor| {
                cursor.pending_after_ms = threshold;
                cursor.stale_after_ms = u64::MAX;
            });
            world.take_in("a");
            let a_at = world.now().as_millis();
            world
                .observer()
                .set(Timestamp::from_millis(a_at + threshold));
            let clock = world.rig.worker_store();
            let to = Timestamp::from_millis(a_at + threshold + step);
            world.store.after_read(move || clock.set(to));
            let raised = world.old_id(a_at + threshold);
            assert_eq!(world.raise(), vec![raised], "old at the second reading");
            assert_eq!(world.store.ran().after_read, 1, "the hook fired");
            assert_eq!(world.notes()[0].created_at, to);

            // Both conditions hold at both readings: the notes take the later reading as their time.
            let world = World::new();
            world.set_cursor(|cursor| cursor.pending_after_ms = threshold);
            world.take_in("a");
            let a_at = world.now().as_millis();
            let due = a_at + threshold.max(STALE_AFTER_MS) + 1;
            world.observer().set(Timestamp::from_millis(due));
            let clock = world.rig.worker_store();
            let to = Timestamp::from_millis(due + step);
            world.store.before_read(move || clock.set(to));
            let both = vec![
                world.stale_id(a_at + STALE_AFTER_MS),
                world.old_id(a_at + threshold),
            ];
            assert_eq!(world.raise(), both);
            assert_eq!(world.store.ran().before_read, 1, "the hook fired");
            let dates: Vec<Timestamp> = world.notes().iter().map(|note| note.created_at).collect();
            assert_eq!(
                dates,
                vec![to, to],
                "each note is dated by the later reading"
            );
        }

        #[test]
        fn a_moved_cursor_plans_the_alerts_again() {
            let mut stream = Stream::new(tod_seed(), "a_moved_cursor_plans_the_alerts_again");
            let threshold = stream.between(7_000, 20_000);
            let step = stream.between(1, 1_000);

            // A peer empties the stored onset after the call read the cursor: the call has no note to put, and
            // it stores the onset again.
            let world = World::new();
            world.set_cursor(|cursor| {
                cursor.pending_after_ms = threshold;
                cursor.stale_after_ms = u64::MAX;
            });
            let source = world.rig.source.clone();
            world.take_in("a");
            let onset = world.now().as_millis() + threshold;
            world.observer().set(Timestamp::from_millis(onset + 1));
            let first = world.old_id(onset);
            assert_eq!(world.raise(), vec![first]);
            world.advance(step);
            let mut emptied = world.cursor(&source);
            emptied.pending_alert_at = None;
            let key = Key::SourceCursor(source.clone());
            let peer = peer_put(&world.rig, Record::SourceCursor(emptied));
            world.store.after_get(key.clone(), peer);
            let attempts = world.store.commit_attempts().len();
            assert_eq!(world.raise(), vec![], "the note at the onset's id stands");
            assert_eq!(world.store.ran().after_get, 1, "the hook fired");
            assert_eq!(
                world.store.commit_attempts()[attempts..],
                [Ok(())],
                "the second plan's one commit stores the onset"
            );
            assert_eq!(
                world.cursor(&source).pending_alert_at,
                Some(Timestamp::from_millis(onset)),
                "the call read the cursor again and stored the onset"
            );
            assert_eq!(world.note_ids(), vec![first]);

            // A good check lands after the call read a cursor whose stale onset passes the id range.
            let world = World::new();
            world.set_cursor(|cursor| cursor.stale_after_ms = 1 << 48);
            world
                .observer()
                .set(Timestamp::from_millis(START + (1 << 49) + step));
            let peer = world.rig.other_worker();
            let hooked = source.clone();
            world.store.after_get(key, move || {
                peer.intake(&hooked, 8).unwrap();
            });
            let puts = world.puts();
            let attempts = world.store.commit_attempts().len();
            let raised = world.kernel().raise_alerts(&source);
            assert_eq!(raised, Ok(vec![]), "the checked cursor is not stale");
            assert_eq!(world.store.ran().after_get, 1, "the hook fired");
            assert!(world.notes().is_empty());
            assert_eq!(world.puts(), puts, "no text is put");
            assert_eq!(
                world.store.commit_attempts().len(),
                attempts,
                "the caller tries no commit"
            );

            // The source is stale under both bounds, but the peer's update changes which onset determines the
            // note ID.
            let world = World::new();
            world.set_cursor(|cursor| cursor.stale_after_ms = 1 << 48);
            world
                .observer()
                .set(Timestamp::from_millis(START + (1 << 49) + step));
            let key = Key::SourceCursor(source.clone());
            let mut lowered = world.cursor(&source);
            lowered.stale_after_ms = threshold;
            let moved = Versioned::new(
                Record::SourceCursor(lowered.clone()),
                world.rig.row(&key).version() + 1,
            );
            let peer = peer_put(&world.rig, Record::SourceCursor(lowered));
            world.store.after_get(key.clone(), peer);
            let put = world.put_keys();
            let (reads, commits) = (world.store.reads(&key), world.caller().commits());
            let attempts = world.store.commit_attempts().len();
            let due = world.stale_id(START + threshold);
            let raised = world.kernel().raise_alerts(&source);
            assert_eq!(
                raised,
                Ok(vec![due]),
                "the source is stale at the lowered bound"
            );
            assert_eq!(world.store.ran().after_get, 1, "the hook fired");
            assert_eq!(
                world.store.reads(&key) - reads,
                3,
                "the first plan reads the cursor and its version again, and the second plan reads it"
            );
            assert_eq!(
                world.store.commit_attempts()[attempts..],
                [Ok(())],
                "the second plan commits"
            );
            assert_eq!(world.caller().commits() - commits, 1);
            assert_eq!(world.note_ids(), vec![due]);
            assert_eq!(world.cursor(&source).stale_after_ms, threshold);
            assert_eq!(
                *locked(&put),
                vec![vec![Key::Note(due)]],
                "the second plan's commit puts the note alone"
            );
            assert_eq!(
                world.rig.row(&key),
                moved,
                "the cursor row stands as the peer put it, at the peer's version"
            );

            // When a peer sets `pending_after_ms` to `u64::MAX` after `raise_alerts` reads the cursor,
            // `raise_alerts` preserves the peer's bound and raises only the stale note.
            let world = World::new();
            world.set_cursor(|cursor| cursor.pending_after_ms = 1 << 48);
            world.take_in("late");
            world.good_check();
            let checked = world.now().as_millis();
            world.advance((1 << 48) + 1);
            let at = world.now();
            let mut relaxed = world.cursor(&source);
            relaxed.pending_after_ms = u64::MAX;
            let key = Key::SourceCursor(source.clone());
            let moved = Versioned::new(
                Record::SourceCursor(relaxed.clone()),
                world.rig.row(&key).version() + 1,
            );
            let peer = peer_put(&world.rig, Record::SourceCursor(relaxed));
            world.store.after_get(key.clone(), peer);
            let put = world.put_keys();
            let (puts, commits) = (world.puts(), world.caller().commits());
            let attempts = world.store.commit_attempts().len();
            let stale = world.stale_id(checked + STALE_AFTER_MS);
            let raised = world.kernel().raise_alerts(&source);
            assert_eq!(raised, Ok(vec![stale]), "the stale note alone");
            assert_eq!(world.store.ran().after_get, 1, "the hook fired");
            assert_eq!(world.now(), at, "the clock stands across the call");
            assert_eq!(world.puts() - puts, 1, "one text is put");
            assert_eq!(
                world.store.commit_attempts()[attempts..],
                [Ok(())],
                "the second plan commits once"
            );
            assert_eq!(world.caller().commits() - commits, 1, "one commit");
            assert_eq!(world.note_ids(), vec![stale]);
            let cursor = world.cursor(&source);
            assert_eq!(cursor.pending_alert_at, None, "no old-work onset is stored");
            assert_eq!(cursor.pending_after_ms, u64::MAX, "the peer's bound stands");
            assert_eq!(
                *locked(&put),
                vec![vec![Key::Note(stale)]],
                "the second plan's commit puts the note alone"
            );
            assert_eq!(
                world.rig.row(&key),
                moved,
                "the cursor row stands as the peer put it, at the peer's version"
            );
        }

        #[test]
        fn healthy_ticks_commit_nothing() {
            let mut stream = Stream::new(tod_seed(), "healthy_ticks_commit_nothing");
            let ticks: Vec<u64> = (0..stream.between(2, 6))
                .map(|_| stream.between(0, STALE_AFTER_MS / 8))
                .collect();
            let held = stream.between(1, 4) as usize;
            let pending_ms = stream.between(1_000, STALE_AFTER_MS / 2);
            let world = World::new();
            let source = world.rig.source.clone();
            let oldest = world.now().as_millis();
            for n in 0..held {
                world.take_in(&format!("held {n}"));
            }
            for gap in ticks {
                world.advance(gap);
                let (puts, commits) = (world.puts(), world.caller().commits());
                assert_eq!(world.raise(), vec![]);
                let after = (world.puts(), world.caller().commits());
                assert_eq!(after, (puts, commits), "a healthy tick writes nothing");
                world.good_check();
            }
            let checked = world.now().as_millis();
            let kept = Arc::new(Mutex::new(Vec::new()));
            let into = kept.clone();
            world.store.record_commits(move |transaction| {
                let puts = transaction.puts().iter();
                let kinds: Vec<RecordKind> = puts.map(|put| put.record().kind()).collect();
                locked(&into).push(kinds);
            });
            let events = world.observer().scan(RecordKind::Event).unwrap();
            let pending = world.observer().pending_event_summary(&source).unwrap();
            world.advance(PENDING_AFTER_MS + 1);
            let stale = world.stale_id(checked + STALE_AFTER_MS);
            let old = world.old_id(oldest + PENDING_AFTER_MS);
            assert_eq!(
                world.raise(),
                vec![stale, old],
                "both alerts, the stale note's first"
            );
            assert_eq!(
                world.observer().scan(RecordKind::Event).unwrap(),
                events,
                "no event appears"
            );
            assert_eq!(
                world.observer().pending_event_summary(&source).unwrap(),
                pending
            );
            let kept = locked(&kept).clone();
            let only = vec![vec![
                RecordKind::Note,
                RecordKind::Note,
                RecordKind::SourceCursor,
            ]];
            assert_eq!(kept, only, "the commit puts the notes and the cursor alone");

            // Old work's onset before the stale onset, both due at one call: the stale note's id still comes first.
            let due = |world: &World| {
                world.set_cursor(|cursor| cursor.pending_after_ms = pending_ms);
                let oldest = world.now().as_millis();
                world.take_in("due");
                world.good_check();
                let checked = world.now().as_millis();
                world.advance(STALE_AFTER_MS + 1);
                let stale = world.stale_id(checked + STALE_AFTER_MS);
                (
                    stale,
                    world.old_id(oldest + pending_ms),
                    oldest + pending_ms,
                )
            };
            let world = World::new();
            let (stale, old, _) = due(&world);
            assert!(old < stale, "the old-work id sorts first");
            let readable = Arc::new(Mutex::new(Vec::new()));
            let (into, blobs) = (readable.clone(), world.blobs.clone());
            world.store.record_commits(move |transaction| {
                for put in transaction.puts() {
                    if let Record::Note(note) = put.record() {
                        let text = blobs.get(note.compartment, &note.body).unwrap();
                        locked(&into).push(text.is_some());
                    }
                }
            });
            world
                .blobs
                .fail_at
                .store(world.puts() + 2, Ordering::SeqCst);
            let before = support::snapshot(world.observer());
            let failed = world.kernel().raise_alerts(&world.rig.source);
            assert_eq!(
                failed,
                Err(KernelError::Unavailable),
                "the second text fails"
            );
            assert_eq!(
                support::snapshot(world.observer()),
                before,
                "no record moves"
            );
            assert_eq!(world.raise(), vec![stale, old], "the stale note's first");
            assert_eq!(
                *locked(&readable),
                [true, true],
                "each text stands at the commit"
            );

            let world = World::new();
            let (_, old, onset) = due(&world);
            let attempts = world.store.commit_attempts().len();
            let peer = world.rig.other_worker();
            let hooked = world.rig.source.clone();
            world.store.before_commit(move || {
                peer.intake(&hooked, 8).unwrap();
            });
            assert_eq!(
                world.raise(),
                vec![old],
                "a good check lands before the commit"
            );
            assert_eq!(world.store.ran().before_commit, 1, "the hook fired");
            let refused = Err(CommitError::Conflict(Key::SourceCursor(source.clone())));
            let tried = world.store.commit_attempts();
            assert_eq!(tried[attempts..], [refused, Ok(())], "{tried:?}");
            assert_eq!(world.note_ids(), vec![old], "no stale note");
            let cursor = world.cursor(&source);
            assert_eq!(
                cursor.checked_at,
                Some(world.now()),
                "the peer's check stands"
            );
            assert_eq!(cursor.pending_alert_at, Some(Timestamp::from_millis(onset)));

            let world = World::new();
            world.set_cursor(|cursor| cursor.pending_after_ms = pending_ms);
            world.advance(STALE_AFTER_MS + 1);
            let stale = world.stale_id(START + STALE_AFTER_MS);
            assert_eq!(world.raise(), vec![stale]);
            let born = world.now().as_millis();
            world.event_in(world.rig.scope, "behind a standing note");
            world.advance(pending_ms + 1);
            let old = world.old_id(born + pending_ms);
            assert_eq!(
                world.raise(),
                vec![old],
                "old work begins while the stale note stands"
            );
            let onset = Some(Timestamp::from_millis(born + pending_ms));
            assert_eq!(world.cursor(&source).pending_alert_at, onset);

            let world = World::new();
            world.set_cursor(|cursor| cursor.pending_after_ms = pending_ms);
            world.take_in("first old");
            world.advance(pending_ms + 1);
            let old = world.old_id(START + pending_ms);
            assert_eq!(world.raise(), vec![old]);
            world.advance(STALE_AFTER_MS - pending_ms);
            let stale = world.stale_id(START + STALE_AFTER_MS);
            assert_eq!(
                world.raise(),
                vec![stale],
                "stale intake begins while the old-work episode stands"
            );

            let world = World::new();
            world.set_cursor(|cursor| cursor.pending_after_ms = 1 << 48);
            world.take_in("late");
            world.good_check();
            world.advance((1 << 48) + 1);
            let (snapshot, puts) = (support::snapshot(world.observer()), world.puts());
            let raised = world.kernel().raise_alerts(&world.rig.source);
            assert_eq!(
                raised,
                Err(KernelError::OutOfRange),
                "a valid stale onset beside a late one"
            );
            assert_eq!(
                (support::snapshot(world.observer()), world.puts()),
                (snapshot, puts)
            );
        }

        #[test]
        fn chain_depth_limits_hold() {
            let mut stream = Stream::new(tod_seed(), "chain_depth_limits_hold");
            let payloads = [0, 1, 2].map(|n| format!("deep {n} {}", stream.draw()));
            let short = format!("short {}", stream.draw());
            let held = stream.index(61);
            // The mark's leaf occupies `chain[60]`, so `stream.index(60)` selects an ancestor.
            let ancestor = stream.index(60);
            let grown = format!("grown {}", stream.draw());
            let cancelled = format!("cancelled {}", stream.draw());
            let landed = format!("landed {}", stream.draw());
            // `chain(n)` contains `n + 1` scopes, including the root.
            for (depth, binds) in [(59, true), (60, false)] {
                let world = World::new();
                let chain = world.chain(depth);
                let leaf = *chain.last().unwrap();
                let event = world.event_in(leaf, "deep");
                let (before, draws) = (support::snapshot(world.observer()), world.draws());
                let attempts = world.store.commit_attempts().len();
                let gets = world.store.gets().len();
                let bound = world.kernel().bind(event);
                let mut read = world.store.gets().split_off(gets);
                if binds {
                    let task = bound.unwrap().expect("a task over 60 scopes");
                    assert_eq!(world.event_row(event).0.task, Some(task));
                    let rule = "a bind that commits reads the event, the store's scope and each scope once";
                    assert_eq!(read.len(), 62, "{rule}");
                } else {
                    assert_eq!(bound, Err(KernelError::TooLarge), "61 scopes");
                    let rule = "a bind that refuses 61 scopes reads its 63 rows and the same rows once more";
                    assert_eq!(read.len(), 63 + 63, "{rule}");
                    let mut again = read.split_off(63);
                    let mut rows: Vec<Key> = chain.iter().map(|id| Key::Scope(*id)).collect();
                    rows.extend([Key::Scope(ScopeId::STORE), Key::Event(event)]);
                    read.sort();
                    again.sort();
                    rows.sort();
                    assert_eq!([read, again], [rows.clone(), rows], "{rule}");
                    assert_eq!(support::snapshot(world.observer()), before);
                    assert_eq!(world.draws(), draws, "the refused bind draws nothing");
                    world.pause(ScopeId::STORE);
                    let draws = world.draws();
                    world.held_unbound(event, "the store's pause wins over the size");
                    world.resume(ScopeId::STORE);
                    let bound = world.kernel().bind(event);
                    assert_eq!(bound, Err(KernelError::TooLarge), "the store resumed");
                    world.pause(chain[held]);
                    world.held_unbound(event, "a chain scope's pause wins over the size");
                    assert_eq!(world.draws(), draws);
                    world.resume(chain[held]);
                    let bound = world.kernel().bind(event);
                    assert_eq!(bound, Err(KernelError::TooLarge), "after the resume");
                    assert_eq!(
                        world.store.commit_attempts().len(),
                        attempts,
                        "a bind over 61 scopes tries no commit, refused for its size or paused"
                    );
                }
            }
            // The mark takes 60 scopes and refuses 61. Over 59 scopes its commit holds one entry fewer than
            // `TRANSACTION_BOUND` and over 60 exactly the bound; both read each scope row once.
            let depths = [(58, true), (59, true), (60, false)];
            for ((depth, sends), payload) in depths.into_iter().zip(payloads) {
                let world = World::new();
                let chain = world.chain(depth);
                let leaf = *chain.last().unwrap();
                let lease = world.kernel().claim(world.task_in(leaf)).unwrap();
                let request = world.effect("deep", &payload);
                let operation = world.kernel().request_effect(&lease, request).unwrap();
                let (before, log) = (world.operation(operation), world.rig.destination.log());
                let lens = Arc::new(Mutex::new(Vec::new()));
                let seen = lens.clone();
                world.store.record_commits(move |transaction| {
                    locked(&seen).push(transaction.len());
                });
                let reads = world.chain_reads(&chain);
                let attempts = world.store.commit_attempts().len();
                let sent = world.kernel().dispatch(&lease, operation);
                if sends {
                    assert_eq!(sent, Ok(OperationState::Confirmed), "{depth}");
                    let sends = world.rig.ports.destination().sends(&tracker());
                    assert_eq!(sends, vec![operation]);
                    let mark = TRANSACTION_BOUND + depth - 59;
                    assert_eq!(locked(&lens)[0], mark, "the mark's entries at {depth}");
                    assert_eq!(
                        world.chain_reads(&chain) - reads,
                        chain.len(),
                        "a mark that fits reads each scope row once, {depth}"
                    );
                } else {
                    assert_eq!(sent, Err(KernelError::TooLarge), "61 scopes");
                    assert_eq!(world.operation(operation), before);
                    assert_eq!(world.rig.destination.log(), log, "no destination call");
                    assert_eq!(
                        world.store.commit_attempts()[attempts..],
                        [Err(CommitError::Invalid)],
                        "the store refuses the one oversized mark"
                    );
                    let pauses = [
                        (ScopeId::STORE, "the store's pause"),
                        (chain[ancestor], "an ancestor's pause"),
                    ];
                    for (paused, label) in pauses {
                        world.pause(paused);
                        let attempts = world.store.commit_attempts().len();
                        let send = || world.kernel().dispatch(&lease, operation);
                        let sent = world.unwritten(label, &[], send);
                        assert_eq!(sent, Err(PUBLISH), "{label} wins over the size");
                        let tried = world.store.commit_attempts().len();
                        assert_eq!(tried, attempts, "{label}: no commit is tried");
                        world.resume(paused);
                        let sent = world.kernel().dispatch(&lease, operation);
                        assert_eq!(sent, Err(KernelError::TooLarge), "{label} resumed");
                        assert_eq!(world.operation(operation), before, "{label}");
                        let calls = world.rig.destination.log();
                        assert_eq!(calls, log, "{label}: no destination call");
                    }
                }
            }

            // A peer shortens the chain after the verb read the leaf: the verb's walk still loads every old
            // scope, and the commit takes the shortened chain.
            fn shortened(world: &World, depth: usize) -> (ScopeId, Hook) {
                let chain = world.chain(depth);
                let leaf = *chain.last().unwrap();
                let (mut short, _) = world.scope(leaf).unwrap();
                short.parent = Some(chain[0]);
                (leaf, Box::new(peer_put(&world.rig, Record::Scope(short))))
            }
            let world = World::new();
            let (leaf, shorten) = shortened(&world, 60);
            let event = world.event_in(leaf, "shortened");
            world.store.after_get(Key::Scope(leaf), shorten);
            let bound = world.kernel().bind(event);
            assert_eq!(world.store.ran().after_get, 1, "the hook fired");
            let task = bound.expect("the bind plans again").expect("a task");
            assert_eq!(world.event_row(event).0.task, Some(task));
            assert_eq!(world.store.commit_attempts(), vec![Ok(())]);

            let world = World::new();
            let leaf = *world.chain(60).last().unwrap();
            let event = world.event_in(leaf, "bound by a peer");
            let task = world.task_in(leaf);
            let (mut bound, _) = world.event_row(event);
            bound.task = Some(task);
            let peer = peer_put(&world.rig, Record::Event(bound));
            world.store.after_get(Key::Scope(leaf), peer);
            let draws = world.draws();
            let attempts = world.store.commit_attempts().len();
            assert_eq!(
                world.kernel().bind(event),
                Ok(Some(task)),
                "the bind reads the event again"
            );
            assert_eq!(world.store.ran().after_get, 1, "the hook fired");
            assert_eq!(world.draws(), draws);
            let tried = world.store.commit_attempts().len();
            assert_eq!(
                tried, attempts,
                "the bind answers the peer's task and tries no commit"
            );

            // A store pause after bind reads the store row takes precedence over the 61-scope size error.
            let world = World::new();
            let leaf = *world.chain(60).last().unwrap();
            let event = world.event_in(leaf, "paused behind the store's read");
            let pause = world.pause_hook(ScopeId::STORE);
            world.store.after_get(Key::Scope(leaf), pause);
            let (row, draws) = (world.event_row(event), world.draws());
            let attempts = world.store.commit_attempts().len();
            assert_eq!(
                world.kernel().bind(event),
                Ok(None),
                "an oversized bind whose store row moved plans again and meets the pause"
            );
            assert_eq!(world.store.ran().after_get, 1, "the hook fired");
            assert!(world.scope(ScopeId::STORE).unwrap().0.paused_at.is_some());
            assert_eq!(world.event_row(event), row, "the event stays");
            assert_eq!(world.draws(), draws, "the bind draws nothing");
            let tried = world.store.commit_attempts().len();
            assert_eq!(tried, attempts, "the bind tries no commit");

            // A task cancel after the first send's mark reads the task row takes precedence over the 61-scope
            // size error.
            let world = World::new();
            let leaf = *world.chain(60).last().unwrap();
            let lease = world.kernel().claim(world.task_in(leaf)).unwrap();
            let request = world.effect("deep", &cancelled);
            let operation = world.kernel().request_effect(&lease, request).unwrap();
            let (peer, task) = (world.rig.other_worker(), lease.task);
            world.store.after_get(Key::Scope(leaf), move || {
                assert_eq!(peer.cancel_task(task), Ok(()));
            });
            let (before, log) = (world.operation(operation), world.rig.destination.log());
            let scopes = support::snapshot(world.observer());
            let scopes = scopes
                .into_iter()
                .filter(|row| row.record().kind() == RecordKind::Scope);
            let scopes: Vec<Versioned> = scopes.collect();
            let attempts = world.store.commit_attempts().len();
            let sent = world.kernel().dispatch(&lease, operation);
            assert_eq!(world.store.ran().after_get, 1, "the hook fired");
            assert_eq!(
                sent,
                Err(KernelError::TaskCancelled),
                "an oversized first mark whose task row moved plans again and meets the cancel"
            );
            assert_eq!(world.rig.task(task).0.state, TaskState::Cancelled);
            assert_eq!(world.operation(operation), before, "no mark is stored");
            assert_eq!(
                world.observer().scan(RecordKind::Scope).unwrap(),
                scopes,
                "the peer moved the task row alone"
            );
            assert_eq!(world.rig.destination.log(), log, "no destination call");
            let tried = world.store.commit_attempts().len();
            assert_eq!(tried, attempts, "the mark tries no commit");

            let world = World::new();
            let (leaf, shorten) = shortened(&world, 60);
            let lease = world.kernel().claim(world.task_in(leaf)).unwrap();
            let request = world.effect("deep", &short);
            let operation = world.kernel().request_effect(&lease, request).unwrap();
            world.store.after_get(Key::Scope(leaf), shorten);
            let attempts = world.store.commit_attempts().len();
            let sent = world.kernel().dispatch(&lease, operation);
            assert_eq!(world.store.ran().after_get, 1, "the hook fired");
            assert_eq!(sent, Ok(OperationState::Confirmed), "the mark plans again");
            assert_eq!(
                world.store.commit_attempts()[attempts..],
                [Ok(()), Ok(())],
                "the mark and the outcome"
            );
            let sends = world.rig.ports.destination().sends(&tracker());
            assert_eq!(sends, vec![operation]);

            // The first mark commits over two scopes and its delivery fails. A fixture commit then re-parents
            // the leaf under 59 further scopes, so the send again's mark holds 61 scope checks.
            let world = World::new();
            let chain = world.chain(59);
            let leaf = world.scope_id();
            world.put_scope(leaf, Some(chain[0]));
            let lease = world.kernel().claim(world.task_in(leaf)).unwrap();
            let request = world.effect("deep", &grown);
            let operation = world.kernel().request_effect(&lease, request).unwrap();
            world.rig.destination.fail_next(PortErrorKind::Unavailable);
            let sent = world.kernel().dispatch(&lease, operation);
            assert_eq!(sent, Err(KernelError::Unavailable), "the first mark fit");
            assert_eq!(world.rig.destination.faults_ran(), 1, "the delivery failed");
            assert!(world.rig.ports.destination().writes(&tracker()).is_empty());
            let (mut deep, _) = world.scope(leaf).unwrap();
            deep.parent = chain.last().copied();
            world.rig.put(Record::Scope(deep));
            let before = world.operation(operation);
            assert_eq!(before.0, OperationState::Dispatched);
            let verbs_from = |log: usize| -> Vec<&'static str> {
                let calls = world.rig.destination.log();
                calls[log..].iter().map(|call| call.verb).collect()
            };

            let (rows, log) = (
                support::snapshot(world.observer()),
                world.rig.destination.log().len(),
            );
            let (commits, attempts) = (
                world.caller().commits(),
                world.store.commit_attempts().len(),
            );
            let sent = world.kernel().dispatch(&lease, operation);
            assert_eq!(sent, Err(KernelError::TooLarge), "61 scopes that stand");
            assert_eq!(verbs_from(log), ["lookup"], "one lookup and no delivery");
            assert_eq!(support::snapshot(world.observer()), rows, "no row moves");
            assert_eq!(world.caller().commits(), commits, "no commit applies");
            assert_eq!(
                world.store.commit_attempts()[attempts..],
                [Err(CommitError::Invalid)],
                "the store refuses the one oversized mark"
            );

            // A peer pauses the store inside the payload read, which follows the lookup and precedes the
            // recheck of the oversized mark.
            let pause = world.pause_hook(ScopeId::STORE);
            let seen = Arc::new(Mutex::new(None));
            let (into, watch) = (seen.clone(), world.rig.worker_store());
            let destination = world.rig.destination.clone();
            let logged = world.rig.destination.log().len();
            world.before_blob_get(move || {
                pause();
                let calls = destination.log();
                let verbs: Vec<&'static str> =
                    calls[logged..].iter().map(|call| call.verb).collect();
                *locked(&into) = Some((verbs, support::snapshot(&watch)));
            });
            let attempts = world.store.commit_attempts().len();
            let sent = world.kernel().dispatch(&lease, operation);
            let (at_the_pause, paused) = locked(&seen).take().expect("the hook fired");
            assert_eq!(
                at_the_pause,
                ["lookup"],
                "the pause lands behind the lookup"
            );
            assert_eq!(
                sent,
                Err(KernelError::Contended),
                "a send again whose oversized mark meets a pause behind its lookup answers Contended"
            );
            assert_eq!(verbs_from(logged), ["lookup"], "one lookup and no delivery");
            assert_eq!(
                support::snapshot(world.observer()),
                paused,
                "the call stores nothing behind the peer's pause"
            );
            assert_eq!(world.operation(operation), before, "no mark is stored");
            assert_eq!(
                world.store.commit_attempts().len(),
                attempts,
                "the raced call tries no commit"
            );
            world.refused(&lease, operation);
            assert_eq!(
                world.store.commit_attempts().len(),
                attempts,
                "the next call answers the denial and tries no commit"
            );
            assert_eq!(world.operation(operation), before, "no mark is stored");

            // The record handle dies after the two-scope mark commits, but the destination still accepts
            // delivery. A fixture commit then re-parents the leaf under 59 further scopes.
            let world = World::new();
            let chain = world.chain(59);
            let leaf = world.scope_id();
            world.put_scope(leaf, Some(chain[0]));
            let lease = world.kernel().claim(world.task_in(leaf)).unwrap();
            let request = world.effect("deep", &landed);
            let operation = world.kernel().request_effect(&lease, request).unwrap();
            let (mut ports, killed) = world.rig.worker_ports();
            killed.records().kill_after(1);
            ports.destination = world.rig.ports.ports().destination;
            let worker = WorkerId::mint(world.rig.at(), world.rig.draw()).unwrap();
            let sent = Kernel::new(ports, worker).dispatch(&lease, operation);
            assert_eq!(sent, Err(KernelError::Unavailable), "the first mark fit");
            let before = world.rig.operation(operation);
            assert_eq!(
                (before.state, &before.receipt),
                (OperationState::Dispatched, &None),
                "the outcome is not stored"
            );
            let receipt = world.held_receipt(operation);
            let (mut deep, _) = world.scope(leaf).unwrap();
            deep.parent = chain.last().copied();
            world.rig.put(Record::Scope(deep));
            let version = world.operation(operation).1;
            let log = world.rig.destination.log().len();
            let attempts = world.store.commit_attempts().len();
            let sent = world.kernel().dispatch(&lease, operation);
            assert_eq!(
                sent,
                Ok(OperationState::Confirmed),
                "a held write over 61 scopes confirms ahead of the mark's size"
            );
            let calls = world.rig.destination.log();
            let verbs: Vec<&'static str> = calls[log..].iter().map(|call| call.verb).collect();
            assert_eq!(verbs, ["lookup"], "one lookup and no delivery");
            assert_eq!(
                world.store.commit_attempts()[attempts..],
                [Ok(())],
                "the caller's one commit stores the outcome"
            );
            let stored = world.rig.operation(operation);
            assert_eq!(
                (stored.state, stored.receipt),
                (OperationState::Confirmed, Some(receipt)),
                "the row holds the receipt of the destination's write"
            );
            assert_eq!(world.operation(operation).1, version + 1);
            let sends = world.rig.ports.destination().sends(&tracker());
            assert_eq!(sends, vec![operation], "the killed handle's one delivery");
        }

        #[test]
        fn long_outage_reads_unreadable_then_stale() {
            let mut stream = Stream::new(tod_seed(), "long_outage_reads_unreadable_then_stale");
            let gaps: Vec<u64> = (0..stream.between(3, 8))
                .map(|_| stream.between(STALE_AFTER_MS / 2, STALE_AFTER_MS))
                .collect();
            let lead = stream.between(1, 5_000);
            for checked in [true, false] {
                let world = World::new();
                let source = world.rig.source.clone();
                if checked {
                    world.advance(lead);
                    world.good_check();
                }
                let base = world.now().as_millis();
                for gap in &gaps {
                    world.advance(*gap);
                    world.failed_read();
                }
                assert!(
                    world.now().as_millis() - base > STALE_AFTER_MS,
                    "the outage passes the bound"
                );
                let cursor = world.cursor(&source);
                let failure = cursor.last_failure.clone().expect("a stored failure");
                assert_eq!(failure.at(), world.now(), "the last failed read's time");
                let state = || {
                    let read = || world.kernel().intake_health(&source);
                    let health = world.unwritten("intake_health", &[], read).unwrap();
                    let mut told = IntakeHealth::new(health.state, cursor.position, 0);
                    told.checked_at = cursor.checked_at;
                    told.last_failure = Some(failure.clone());
                    assert_eq!(
                        health, told,
                        "{checked}: the answer holds the cursor's position, check and last failure"
                    );
                    health.state
                };
                assert_eq!(state(), HealthState::Unreadable, "{checked}");
                let stale = world.stale_id(base + STALE_AFTER_MS);
                assert_eq!(
                    world.raise(),
                    vec![stale],
                    "{checked}: the stale note stands beside the failure"
                );
                assert_eq!(state(), HealthState::Unreadable, "{checked}");
                world.advance(STALE_AFTER_MS);
                assert_eq!(state(), HealthState::Unreadable, "{checked}");
                world.advance(1);
                assert_eq!(state(), HealthState::Stale, "{checked}");
                assert_eq!(world.raise(), vec![]);
                assert_eq!(world.note_ids(), vec![stale]);
            }
        }
    }
}
