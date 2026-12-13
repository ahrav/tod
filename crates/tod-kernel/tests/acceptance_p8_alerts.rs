//! Each case seeds its choice stream with `TOD_SEED` and its label.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use tod_core::port_error::PortError;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::entropy::Entropy;
use tod_core::ports::record_store::{
    CommitError, InMemoryRecordStore, Record, RecordKind, RecordStore,
};
use tod_core::records::{
    Alert, CompartmentId, ContentHash, DeliveryId, DeliveryKey, EffectKind, Event, EventId,
    EventKind, EventStatus, Key, Note, NoteId, OperationId, OperationState, Scope, ScopeId,
    SourceCursor, SourceId, Task, TaskId, TaskState, Timestamp, WorkerId,
};
use tod_core::verbs::{EffectRequest, HealthState, Lease, Step, StepEnd};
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

struct CountedBlobs {
    inner: Arc<dyn BlobStore>,
    puts: AtomicUsize,
}

impl BlobStore for CountedBlobs {
    fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
        self.puts.fetch_add(1, Ordering::SeqCst);
        self.inner.put(compartment, bytes)
    }

    fn get(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
    ) -> Result<Option<Vec<u8>>, PortError> {
        self.inner.get(compartment, hash)
    }
}

struct World {
    rig: Rig,
    store: Arc<Hooked>,
    kernel: Kernel,
    entropy: Arc<Counted>,
    blobs: Arc<CountedBlobs>,
}

impl World {
    fn new() -> Self {
        let (rig, store) = Rig::over(Hooked::over);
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
        });
        ports.entropy = entropy.clone();
        ports.blob_store = blobs.clone();
        let kernel = Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap());
        Self {
            rig,
            store,
            kernel,
            entropy,
            blobs,
        }
    }
}

impl World {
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

    /// Commits scope `id` under `parent`, reading its own compartment and the rig's and publishing to `tracker`.
    fn put_scope(&self, id: ScopeId, parent: Option<ScopeId>) {
        let reads = [id, self.rig.scope];
        self.rig
            .put(Record::Scope(self.rig.scope_record(id, parent, &reads)));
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

    /// A commit of `paused_at` on scope `id`, which builds the store's scope record where it is absent.
    fn set_pause(&self, id: ScopeId, paused_at: Option<Timestamp>) {
        let mut scope = match self.scope(id) {
            Some((scope, _)) => scope,
            None if id == ScopeId::STORE => Scope::store(self.now()),
            None => panic!("no scope {id:?} to pause"),
        };
        scope.paused_at = paused_at;
        self.rig.put(Record::Scope(scope));
    }

    fn pause(&self, id: ScopeId) {
        self.set_pause(id, Some(self.now()));
    }

    fn resume(&self, id: ScopeId) {
        self.set_pause(id, None);
    }

    /// The store's commit of a pause in the store's scope or in scope `id`, through a handle of its own.
    fn pause_hook(&self, id: ScopeId) -> impl FnOnce() + Send + 'static {
        let mut scope = match self.scope(id) {
            Some((scope, _)) => scope,
            None => Scope::store(self.now()),
        };
        scope.paused_at = Some(self.now());
        peer_put(&self.rig, Record::Scope(scope))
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

    fn cursor(&self, source: &SourceId) -> SourceCursor {
        match self
            .rig
            .row(&Key::SourceCursor(source.clone()))
            .into_record()
        {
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
        self.rig.ports.intake().push(&self.rig.source, arrival(key));
        let outcome = self.kernel.intake(&self.rig.source, 8).unwrap();
        let [event] = outcome.stored[..] else {
            panic!("intake stored {:?} for one arrival", outcome.stored);
        };
        event
    }

    /// A good check: an intake call that finds no new arrival.
    fn good_check(&self) {
        let outcome = self.kernel.intake(&self.rig.source, 8).unwrap();
        assert!(outcome.stored.is_empty());
    }

    fn failed_read(&self) {
        self.rig.ports.intake().fail_next_reads(&self.rig.source, 1);
        let failed = self.kernel.intake(&self.rig.source, 8);
        assert_eq!(failed, Err(KernelError::SourceUnreadable));
    }

    /// A fixture commit that marks event `id` handled.
    fn handle(&self, id: EventId) {
        let (mut event, _) = self.event_row(id);
        event.status = EventStatus::Handled;
        self.rig.put(Record::Event(event));
    }

    fn leased(&self, key: &str) -> Lease {
        let event = self.take_in(key);
        let task = self.kernel.bind(event).unwrap().expect("a new task");
        self.kernel.claim(task).unwrap()
    }

    fn effect(&self, payload: &str) -> EffectRequest {
        let kind = EffectKind::new("comment").unwrap();
        EffectRequest::new(kind, tracker(), payload.as_bytes().to_vec())
    }

    fn operation(&self, id: OperationId) -> (OperationState, u64) {
        let row = self.rig.row(&Key::Operation(id));
        (self.rig.operation(id).state, row.version())
    }

    fn raise(&self) -> Vec<NoteId> {
        self.kernel.raise_alerts(&self.rig.source).unwrap()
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
}

#[derive(Clone, Copy, Debug)]
enum Placement {
    Store,
    Root,
    Ancestor,
    LaterRoot,
    Absent,
}

const PLACEMENTS: [Placement; 5] = [
    Placement::Store,
    Placement::Root,
    Placement::Ancestor,
    Placement::LaterRoot,
    Placement::Absent,
];

/// A world whose event `key` stands under a pause placed as `placement`, with the scope whose record holds the
/// pause. `depth` is the number of scopes under the root on the event's chain.
fn paused_event(
    world: &World,
    placement: Placement,
    depth: usize,
    pick: usize,
) -> (EventId, ScopeId) {
    let chain = world.chain(depth);
    let leaf = *chain.last().unwrap();
    match placement {
        Placement::Store => {
            world.pause(ScopeId::STORE);
            (world.event_in(leaf, "held"), ScopeId::STORE)
        }
        Placement::Root => {
            world.pause(chain[0]);
            (world.event_in(leaf, "held"), chain[0])
        }
        Placement::Ancestor => {
            let ancestor = chain[1 + pick % (chain.len() - 2)];
            world.pause(ancestor);
            (world.event_in(*chain.last().unwrap(), "held"), ancestor)
        }
        Placement::LaterRoot => {
            world.pause(ScopeId::STORE);
            let later = world.scope_id();
            world.put_scope(later, None);
            (world.event_in(later, "held"), ScopeId::STORE)
        }
        Placement::Absent => {
            world.pause(ScopeId::STORE);
            (world.event_in(world.scope_id(), "held"), ScopeId::STORE)
        }
    }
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
                .map(|placement| {
                    let depth = stream.between(2, 4) as usize;
                    let pick = stream.index(depth);
                    let gap = stream.between(0, 5_000);
                    (placement, depth, pick, gap)
                })
                .collect();
            for (placement, depth, pick, gap) in plans {
                let world = World::new();
                let lease = world.leased("goal");
                let correlation = world.rig.correlation();
                let opened = world
                    .kernel
                    .register_wait(&lease, wait_on(correlation, START + 60_000));
                assert_eq!(opened, Ok(tod_core::records::WaitState::Open));
                let (event, held) = paused_event(&world, placement, depth, pick);
                world.advance(gap);
                let tasks = world.tasks();
                let (before, draws, commits) = (
                    world.event_row(event),
                    world.draws(),
                    world.caller().commits(),
                );
                assert_eq!(world.kernel.bind(event), Ok(None), "{placement:?}");
                assert_eq!(
                    world.event_row(event),
                    before,
                    "{placement:?}: the event stays"
                );
                assert_eq!(before.0.status, EventStatus::Pending);
                assert_eq!(before.0.task, None);
                assert_eq!(
                    world.draws(),
                    draws,
                    "{placement:?}: a paused bind draws nothing"
                );
                assert_eq!(world.caller().commits(), commits, "{placement:?}");
                assert_eq!(world.tasks(), tasks, "{placement:?}: no task is stored");

                let done = arrival("done").with_correlation_id(correlation);
                world.rig.ports.intake().push(&world.rig.source, done);
                let outcome = world.kernel.intake(&world.rig.source, 8).unwrap();
                let [completion] = outcome.stored[..] else {
                    panic!("one completion stored: {outcome:?}");
                };
                let bound = world.kernel.bind(completion);
                assert_eq!(
                    bound,
                    Ok(Some(lease.task)),
                    "{placement:?}: a completion binds"
                );

                world.resume(held);
                let task = world
                    .kernel
                    .bind(event)
                    .unwrap()
                    .expect("a new task after the resume");
                assert_eq!(world.event_row(event).0.task, Some(task), "{placement:?}");
                let (stored, _) = world.rig.task(task);
                assert_eq!(stored.scope, before.0.scope, "{placement:?}");
            }
        }

        #[test]
        fn pause_racing_a_bind_wins() {
            let mut stream = Stream::new(tod_seed(), "pause_racing_a_bind_wins");
            let mut ways = [0, 1, 2];
            stream.shuffle(&mut ways);
            let depths: Vec<usize> = ways.iter().map(|_| stream.between(2, 4) as usize).collect();
            for (way, depth) in ways.into_iter().zip(depths) {
                let world = World::new();
                let chain = world.chain(depth);
                let leaf = *chain.last().unwrap();
                let held = match way {
                    0 => ScopeId::STORE,
                    1 => {
                        world.pause(ScopeId::STORE);
                        world.resume(ScopeId::STORE);
                        assert!(world.scope(ScopeId::STORE).is_some());
                        ScopeId::STORE
                    }
                    _ => chain[1],
                };
                let event = world.event_in(leaf, "raced");
                world.store.before_commit(world.pause_hook(held));
                assert_eq!(world.kernel.bind(event), Ok(None), "way {way}");
                assert_eq!(
                    world.store.ran().before_commit,
                    1,
                    "way {way}: the hook fired"
                );
                let attempts = world.store.commit_attempts();
                assert!(
                    matches!(attempts.first(), Some(Err(CommitError::Conflict(_)))),
                    "way {way}: the first commit is refused: {attempts:?}"
                );
                assert_eq!(attempts.len(), 1, "way {way}");
                assert!(world.tasks().is_empty(), "way {way}: no task is stored");
                assert_eq!(world.event_row(event).0.task, None, "way {way}");
                assert!(world.scope(held).unwrap().0.paused_at.is_some());
            }
        }

        #[test]
        fn pause_racing_a_mark_wins() {
            let mut stream = Stream::new(tod_seed(), "pause_racing_a_mark_wins");
            let mut ways = [0, 1];
            stream.shuffle(&mut ways);
            let payloads: Vec<String> = ways
                .iter()
                .map(|_| format!("note {}", stream.draw()))
                .collect();
            for (way, payload) in ways.into_iter().zip(payloads) {
                let world = World::new();
                if way == 1 {
                    world.pause(ScopeId::STORE);
                    world.resume(ScopeId::STORE);
                }
                let lease = world.leased("goal");
                let operation = world
                    .kernel
                    .request_effect(&lease, world.effect(&payload))
                    .unwrap();
                let before = world.operation(operation);
                world.store.before_commit(world.pause_hook(ScopeId::STORE));
                let log = world.rig.destination.log();
                let attempts = world.store.commit_attempts().len();
                assert_eq!(
                    world.kernel.dispatch(&lease, operation),
                    Err(PUBLISH),
                    "way {way}"
                );
                assert_eq!(
                    world.store.ran().before_commit,
                    1,
                    "way {way}: the hook fired"
                );
                let tried = world.store.commit_attempts();
                assert_eq!(tried.len(), attempts + 1, "way {way}: one mark was tried");
                assert!(
                    matches!(tried.last(), Some(Err(CommitError::Conflict(_)))),
                    "way {way}: the mark's commit is refused: {tried:?}"
                );
                assert_eq!(
                    world.operation(operation),
                    before,
                    "way {way}: no mark is stored"
                );
                assert_eq!(
                    world.rig.destination.log(),
                    log,
                    "way {way}: no destination call"
                );
            }
        }

        #[test]
        fn paused_chain_sends_nothing_and_resumes() {
            let mut stream = Stream::new(tod_seed(), "paused_chain_sends_nothing_and_resumes");
            let payloads: Vec<String> = (0..6)
                .map(|n| format!("send {n} {}", stream.draw()))
                .collect();
            let gap = stream.between(0, 1_000);
            let world = World::new();
            let kind = |name: &str| EffectKind::new(name).unwrap();
            let request = |name: &str, payload: &str| {
                EffectRequest::new(kind(name), tracker(), payload.as_bytes().to_vec())
            };
            let a = world.leased("a");
            let mut dispatched = Vec::new();
            for (name, payload) in [
                ("held", &payloads[0]),
                ("receipt", &payloads[1]),
                ("lookup", &payloads[2]),
            ] {
                let id = world
                    .kernel
                    .request_effect(&a, request(name, payload))
                    .unwrap();
                let (mut ports, killed) = world.rig.worker_ports();
                killed.records().kill_after(1);
                ports.destination = world.rig.ports.ports().destination;
                let killer = Kernel::new(
                    ports,
                    WorkerId::mint(world.rig.at(), world.rig.draw()).unwrap(),
                );
                assert_eq!(killer.dispatch(&a, id), Err(KernelError::Unavailable));
                assert_eq!(world.rig.operation(id).state, OperationState::Dispatched);
                dispatched.push(id);
            }
            let [again, receipted, looked] = dispatched[..] else {
                unreachable!("three dispatched operations");
            };
            let second = world.take_in("b");
            let b = world.kernel.bind(second).unwrap().expect("a task for b");
            let c = world.leased("c");
            let cancelled = world
                .kernel
                .request_effect(&c, request("cancelled", &payloads[3]))
                .unwrap();
            let s = world.leased("s");
            let stale_op = world
                .kernel
                .request_effect(&s, request("stale", &payloads[4]))
                .unwrap();
            let stale = Lease::new(
                s.task,
                tod_core::records::FencingToken::INITIAL,
                s.expires_at,
            );
            assert_ne!(stale.token, s.token);

            world.advance(gap);
            world.pause(ScopeId::STORE);
            let deliveries = |id: OperationId| {
                world
                    .rig
                    .ports
                    .destination()
                    .sends(&tracker())
                    .iter()
                    .filter(|sent| **sent == id)
                    .count()
            };
            let calls = || world.rig.destination.log().len();

            let lease = world.kernel.claim(b).unwrap();
            let first = request("first", &payloads[5]);
            let step = Step::new(vec![second], vec![], vec![first.clone()], StepEnd::Continue);
            assert_eq!(world.kernel.commit_step(&lease, step), Ok(()));
            let fresh = world.kernel.request_effect(&lease, first).unwrap();
            let (before, log) = (world.operation(fresh), calls());
            assert_eq!(before.0, OperationState::Intended);
            assert_eq!(
                world.kernel.dispatch(&lease, fresh),
                Err(PUBLISH),
                "a first send"
            );
            assert_eq!((world.operation(fresh), calls()), (before, log));

            let (before, log) = (world.operation(again), calls());
            assert_eq!(
                world.kernel.dispatch(&a, again),
                Err(PUBLISH),
                "a send again"
            );
            assert_eq!(
                (world.operation(again), calls()),
                (before, log),
                "no lookup, no delivery"
            );

            let later = world.scope_id();
            world.put_scope(later, None);
            let task = TaskId::mint(world.rig.at(), world.rig.draw()).unwrap();
            let row = Task::new(
                task,
                tod_core::records::Serves::Goal,
                later,
                CompartmentId::of(later),
                world.now(),
            );
            world.rig.put(Record::Task(row));
            let rooted = world.kernel.claim(task).unwrap();
            let late = world
                .kernel
                .request_effect(&rooted, request("late", "late"))
                .unwrap();
            let (before, log) = (world.operation(late), calls());
            assert_eq!(
                world.kernel.dispatch(&rooted, late),
                Err(PUBLISH),
                "a root committed after the pause"
            );
            assert_eq!((world.operation(late), calls()), (before, log));

            let write = world.rig.ports.destination().writes(&tracker());
            let held = write
                .iter()
                .find(|write| write.operation_id() == receipted)
                .unwrap();
            let receipt = held.receipt().clone();
            assert_eq!(
                world.kernel.record_receipt(receipted, receipt),
                Ok(OperationState::Confirmed)
            );
            assert_eq!(
                world.kernel.reconcile(looked),
                Ok(OperationState::Confirmed)
            );
            assert_eq!(world.kernel.cancel_task(c.task), Ok(()));
            assert_eq!(
                world.kernel.dispatch(&c, cancelled),
                Err(KernelError::TaskCancelled)
            );
            assert_eq!(
                world.kernel.dispatch(&stale, stale_op),
                Err(KernelError::LeaseLost)
            );
            assert_eq!(
                world.kernel.dispatch(&a, looked),
                Ok(OperationState::Confirmed)
            );
            assert_eq!(world.rig.task(c.task).0.state, TaskState::Cancelled);

            world.resume(ScopeId::STORE);
            assert_eq!(
                world.kernel.dispatch(&lease, fresh),
                Ok(OperationState::Confirmed)
            );
            assert_eq!(
                world.kernel.dispatch(&a, again),
                Ok(OperationState::Confirmed)
            );
            assert_eq!(
                world.kernel.dispatch(&rooted, late),
                Ok(OperationState::Confirmed)
            );
            for id in [fresh, again, late, receipted, looked] {
                assert_eq!(deliveries(id), 1, "each send lands once");
            }
        }

        #[test]
        fn paused_store_takes_in_as_before() {
            let mut stream = Stream::new(tod_seed(), "paused_store_takes_in_as_before");
            let distinct = stream.between(2, 12) as usize;
            let mut keys: Vec<String> = (0..distinct).map(|n| format!("k{n}")).collect();
            let repeats = stream.between(1, 4) as usize;
            for _ in 0..repeats {
                let again = keys[stream.index(distinct)].clone();
                keys.push(again);
            }
            stream.shuffle(&mut keys);
            let chunks: Vec<usize> = keys.iter().map(|_| stream.between(1, 3) as usize).collect();
            let [open, paused] = [World::new(), World::new()];
            paused.pause(ScopeId::STORE);
            let task = TaskId::mint(paused.rig.at(), paused.rig.draw()).unwrap();
            let scope = paused.rig.scope;
            let row = Task::new(
                task,
                tod_core::records::Serves::Goal,
                scope,
                CompartmentId::of(scope),
                paused.now(),
            );
            paused.rig.put(Record::Task(row));
            let mut bound = 0;
            for (key, chunk) in keys.iter().zip(chunks) {
                for world in [&open, &paused] {
                    world
                        .rig
                        .ports
                        .intake()
                        .push(&world.rig.source, arrival(key));
                }
                let taken = [&open, &paused].map(|world| {
                    let outcome = world.kernel.intake(&world.rig.source, chunk).unwrap();
                    for &event in &outcome.stored {
                        let task = world.kernel.bind(event).unwrap();
                        if task.is_some() {
                            bound += 1;
                        }
                    }
                    (outcome.stored.len(), outcome.duplicates, outcome.position)
                });
                assert_eq!(taken[0], taken[1], "{key}");
            }
            assert!(bound > 0, "the open store binds");
            assert_eq!(paused.kernel.cancel_task(task), Ok(()));
            assert_eq!(paused.rig.task(task).0.state, TaskState::Cancelled);
            let events = |world: &World| {
                let rows = world.observer().scan(RecordKind::Event).unwrap();
                let mut events: Vec<_> = rows
                    .into_iter()
                    .map(|row| match row.into_record() {
                        Record::Event(event) => (
                            event.delivery_id,
                            event.payload_hash,
                            event.status,
                            event.scope,
                            event.task.is_some(),
                        ),
                        other => panic!("{other:?} under an event key"),
                    })
                    .collect();
                events.sort_by_key(|event| event.0.to_bytes());
                events
            };
            let (shown, held) = (events(&open), events(&paused));
            assert_eq!(shown.len(), distinct);
            let strip = |events: Vec<(DeliveryId, ContentHash, EventStatus, ScopeId, bool)>| {
                events
                    .into_iter()
                    .map(|(delivery, hash, status, scope, _)| (delivery, hash, status, scope))
                    .collect::<Vec<_>>()
            };
            assert!(
                held.iter().all(|event| !event.4),
                "the paused store binds nothing"
            );
            assert_eq!(strip(shown), strip(held));
            let source = &open.rig.source;
            assert_eq!(open.cursor(source).position, paused.cursor(source).position);
            assert_eq!(
                open.rig.ports.intake().acked(source),
                paused.rig.ports.intake().acked(source)
            );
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
            let ids = |world: &World| {
                world
                    .notes()
                    .into_iter()
                    .map(|note| note.id)
                    .collect::<Vec<_>>()
            };

            world
                .observer()
                .set(Timestamp::from_millis(START + STALE_AFTER_MS));
            assert_eq!(world.raise(), vec![], "no note at the bound");
            assert!(world.notes().is_empty());
            world.advance(1);
            let onset = START + STALE_AFTER_MS;
            let first = world.stale_id(onset);
            assert_eq!(
                world.raise(),
                vec![first],
                "a never-checked cursor ages from its creation"
            );
            assert_eq!(
                first.to_bytes()[..6],
                NoteId::mint(Timestamp::from_millis(onset), 0)
                    .unwrap()
                    .to_bytes()[..6]
            );
            world.advance(later);
            assert_eq!(
                other.raise_alerts(&source),
                Ok(vec![]),
                "a second worker in the episode"
            );
            assert_eq!(world.raise(), vec![]);
            assert_eq!(ids(&world), vec![first]);
            let note = &world.notes()[0];
            assert_eq!(note.sources, vec![Key::SourceCursor(source.clone())]);
            let text = Alert::StaleIntake {
                source: source.clone(),
                onset: Timestamp::from_millis(onset),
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
            assert_eq!(
                other.raise_alerts(&source),
                Ok(vec![second]),
                "a good check and a second aging"
            );
            assert_eq!(world.raise(), vec![]);

            world.advance(checked);
            world.good_check();
            world.advance(STALE_AFTER_MS + 1);
            let attempts = world.store.commit_attempts().len();
            let peer = world.rig.other_worker();
            let landed = Arc::new(AtomicUsize::new(0));
            let mark = landed.clone();
            let source_for_hook = source.clone();
            world.store.before_commit(move || {
                peer.intake(&source_for_hook, 8).unwrap();
                mark.fetch_add(1, Ordering::SeqCst);
            });
            assert_eq!(
                world.raise(),
                vec![],
                "a good check that lands first cancels the alert"
            );
            assert_eq!(landed.load(Ordering::SeqCst), 1);
            let tried = world.store.commit_attempts();
            assert!(
                matches!(tried.get(attempts), Some(Err(CommitError::Conflict(_)))),
                "{tried:?}"
            );
            assert_eq!(ids(&world).len(), 2);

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
            assert_eq!(ids(&world), all);
            let unregistered = SourceId::new("nobody").unwrap();
            assert_eq!(
                world.kernel.raise_alerts(&unregistered),
                Err(KernelError::NotFound(Key::SourceCursor(unregistered)))
            );
        }

        #[test]
        fn slow_drain_is_one_episode() {
            let mut stream = Stream::new(tod_seed(), "slow_drain_is_one_episode");
            let threshold = stream.between(1_000, 20_000);
            let backlog = stream.between(2, 6) as usize;
            let moves: Vec<u64> = (0..backlog)
                .map(|_| stream.between(0, 3 * threshold))
                .collect();
            let inside = stream.index(backlog - 1);
            let second = stream.between(1, 4) as usize;
            let world = World::new();
            assert_ne!(threshold, tod_core::records::PENDING_AFTER_MS);
            world.set_cursor(|cursor| {
                cursor.pending_after_ms = threshold;
                cursor.stale_after_ms = u64::MAX;
            });
            let source = world.rig.source.clone();
            for n in 0..backlog {
                world
                    .rig
                    .ports
                    .intake()
                    .push(&source, arrival(&format!("first {n}")));
            }
            let events = world.kernel.intake(&source, backlog).unwrap().stored;
            assert_eq!(events.len(), backlog);
            let oldest = world.now().as_millis();
            world.advance(threshold);
            assert_eq!(world.raise(), vec![], "no note at the threshold");
            world.advance(1);
            let onset = oldest + threshold;
            let first = world.old_id(onset);
            assert_eq!(world.raise(), vec![first]);
            let stored = Some(Timestamp::from_millis(onset));
            assert_eq!(world.cursor(&source).pending_alert_at, stored);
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
                assert_eq!(world.raise(), vec![], "one episode");
                assert_eq!(world.cursor(&source).pending_alert_at, stored);
            }
            world.handle(events[backlog - 1]);
            assert_eq!(world.raise(), vec![], "the end of the episode puts no note");
            assert_eq!(
                world.cursor(&source).pending_alert_at,
                None,
                "the backlog cleared"
            );
            assert_eq!(world.notes().len(), 1);

            world.pause(ScopeId::STORE);
            for n in 0..second {
                world
                    .rig
                    .ports
                    .intake()
                    .push(&source, arrival(&format!("second {n}")));
            }
            assert_eq!(
                world.kernel.intake(&source, second).unwrap().stored.len(),
                second
            );
            let oldest = world.now().as_millis();
            world.advance(threshold + 1);
            let again = world.old_id(oldest + threshold);
            assert_eq!(
                world.raise(),
                vec![again],
                "a second backlog, raised under a pause"
            );
            assert_eq!(world.notes().len(), 2);
        }

        #[test]
        fn healthy_ticks_commit_nothing() {
            let mut stream = Stream::new(tod_seed(), "healthy_ticks_commit_nothing");
            let ticks: Vec<u64> = (0..stream.between(2, 6))
                .map(|_| stream.between(0, STALE_AFTER_MS / 8))
                .collect();
            let held = stream.between(1, 4) as usize;
            let world = World::new();
            let source = world.rig.source.clone();
            for n in 0..held {
                world.take_in(&format!("held {n}"));
            }
            for gap in ticks {
                world.advance(gap);
                let (puts, commits) = (world.puts(), world.caller().commits());
                assert_eq!(world.raise(), vec![]);
                assert_eq!(
                    (world.puts(), world.caller().commits()),
                    (puts, commits),
                    "a healthy tick writes nothing"
                );
                world.good_check();
            }
            let kept = Arc::new(std::sync::Mutex::new(Vec::new()));
            let into = kept.clone();
            world.store.record_commits(move |transaction| {
                let kinds: Vec<RecordKind> = transaction
                    .puts()
                    .iter()
                    .map(|put| put.record().kind())
                    .collect();
                locked(&into).push(kinds);
            });
            let events = world.observer().scan(RecordKind::Event).unwrap();
            let pending = world.observer().pending_event_summary(&source).unwrap();
            world.advance(tod_core::records::PENDING_AFTER_MS + 1);
            assert_eq!(world.raise().len(), 2, "both alerts are raised");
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
            assert_eq!(
                kept,
                vec![vec![
                    RecordKind::Note,
                    RecordKind::Note,
                    RecordKind::SourceCursor
                ]]
            );
        }

        #[test]
        fn long_outage_reads_unreadable_then_stale() {
            let mut stream = Stream::new(tod_seed(), "long_outage_reads_unreadable_then_stale");
            let gaps: Vec<u64> = (0..stream.between(3, 8))
                .map(|_| stream.between(STALE_AFTER_MS / 2, STALE_AFTER_MS))
                .collect();
            let world = World::new();
            let source = world.rig.source.clone();
            world.good_check();
            let base = world.now().as_millis();
            for gap in gaps {
                world.advance(gap);
                world.failed_read();
            }
            assert!(
                world.now().as_millis() - base > STALE_AFTER_MS,
                "the outage passes the bound"
            );
            let health = world.kernel.intake_health(&source).unwrap();
            assert_eq!(health.state, HealthState::Unreadable);
            let stale = world.stale_id(base + STALE_AFTER_MS);
            assert_eq!(
                world.raise(),
                vec![stale],
                "the stale note stands beside the failure"
            );
            assert_eq!(
                world.kernel.intake_health(&source).unwrap().state,
                HealthState::Unreadable
            );
            world.advance(STALE_AFTER_MS);
            assert_eq!(
                world.kernel.intake_health(&source).unwrap().state,
                HealthState::Unreadable
            );
            world.advance(1);
            assert_eq!(
                world.kernel.intake_health(&source).unwrap().state,
                HealthState::Stale
            );
            assert_eq!(world.raise(), vec![]);
            assert_eq!(
                world
                    .notes()
                    .into_iter()
                    .map(|note| note.id)
                    .collect::<Vec<_>>(),
                vec![stale]
            );
        }
    }
}
