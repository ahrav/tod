//! Kernel intake tests cover refused arrivals, deduplication, and which stored events `pending_events` lists
//! after a dropped answer.
//! Health queries preserve acknowledgement state. `intake` returns `Ok` when a later chunk fails.
//!
//! The kernel reads its intake through `Scripted`, a wrapper of the in-memory intake that returns a chosen
//! `PortError` and logs every call. A source can return `PortError` on its first or second read or on its first or
//! second acknowledgement. The worker's
//! clock is set apart from the store's, so a record dated from the worker's clock fails the case that reads its
//! time, and it stands behind `Racing`, which runs a second kernel handle's `intake` inside the first handle's.
//!
//! `TOD_SEED` (decimal, 0 when unset) picks each case's workload from a stream of the seed and the case's name.
//! Each case draws its whole workload before its first write, runs every variant on every seed, and on a failure
//! names itself and the seed on standard error, so it replays:
//! `TOD_SEED=<seed> cargo test -p tod-kernel --test acceptance_p2 -- acceptance::p2::<case name> --exact`.

mod support;
#[path = "support/uncalled.rs"]
mod uncalled;

mod acceptance {
    mod p2 {
        use std::collections::{BTreeMap, VecDeque};
        use std::panic::{self, AssertUnwindSafe};
        use std::sync::{Arc, Mutex};

        use tod_core::port_error::{PortError, PortErrorKind};
        use tod_core::ports::blob_store::BlobStore;
        use tod_core::ports::clock::Clock;
        use tod_core::ports::failure_bundles::{
            BundleKey, FailureBundle, MAX_ARTIFACTS, MAX_BUILD_LEN, MAX_INVARIANT_LEN,
        };
        use tod_core::ports::intake::{Arrival, Batch, Intake};
        use tod_core::ports::record_store::{
            CommitError, Expect, InMemoryRecordStore, IndexEntry, PageLimit, Record, RecordKind,
            RecordStore, Transaction, Versioned,
        };
        use tod_core::ports::wiring::{InMemoryPorts, Ports};
        use tod_core::records::{
            Authority, Budget, CompartmentId, ConnectionId, ContentHash, CorrelationId, Cost,
            DeliveredBy, DeliveryId, DeliveryKey, Event, EventId, EventKind, EventStatus,
            IntakeFailure, Key, Locator, MAX_BODY_LEN, Position, Scope, ScopeId, Serves,
            SourceCursor, SourceId, SubjectId, Task, TaskId, Timestamp, WorkerId, encode,
        };
        use tod_core::verbs::{HealthState, IntakeHealth, IntakeOutcome};
        use tod_kernel::{Kernel, KernelError};

        use crate::support::{Hooked, NoScan, Stream, locked as lock, tod_seed};
        use crate::uncalled;

        const STORE_ALONE: &str =
            "intake_health commits nothing and calls the record store alone (EX-HEALTH)";

        impl Stream {
            fn count(&mut self, low: usize, high: usize) -> usize {
                self.between(low as u64, high as u64) as usize
            }

            /// Lowercase text of `low..=high` bytes.
            fn text(&mut self, low: usize, high: usize) -> String {
                let len = self.count(low, high);
                (0..len)
                    .map(|_| char::from(b'a' + self.between(0, 25) as u8))
                    .collect()
            }

            /// `low..=high` distinct delivery key texts, each with `tag` in it.
            fn keys(&mut self, tag: &str, low: usize, high: usize) -> Vec<String> {
                let n = self.count(low, high);
                let base = self.draw();
                (0..n).map(|nth| format!("{tag}-{base:x}-{nth}")).collect()
            }
        }

        /// Runs `body` over the stream of `TOD_SEED` and `case`, and names both on standard error when it fails.
        fn run(case: &str, body: impl FnOnce(&mut Stream)) {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, case);
            if let Err(failure) = panic::catch_unwind(AssertUnwindSafe(|| body(&mut stream))) {
                eprintln!(
                    "acceptance::p2::{case} failed at TOD_SEED={seed}; replay with \
                     TOD_SEED={seed} cargo test -p tod-kernel --test acceptance_p2 -- acceptance::p2::{case} --exact"
                );
                panic::resume_unwind(failure);
            }
        }

        /// One call the kernel made of the intake port.
        #[derive(Debug, Clone, PartialEq, Eq)]
        enum Call {
            Read {
                source: SourceId,
                after: Position,
                max: usize,
            },
            Ack {
                source: SourceId,
                through: Position,
            },
        }

        type Replies<T> = Mutex<BTreeMap<SourceId, VecDeque<Option<T>>>>;

        enum AckFault {
            BeforeApply(PortError),
            AfterApply(PortError),
        }

        /// The wiring's own intake behind a script: a source named in `reads` holds the replies of its next
        /// reads in order, an error to return once, whatever the read's `after`, or `None` for a read that goes
        /// through; `acks` scripts each source's acknowledgements in call order.
        /// A `Refused` error that a read inside the source's log returns is a reply the `Intake` contract never
        /// gives; the cases use it because the kernel stores every returned error alike (EX-FAIL).
        struct Scripted {
            inner: Arc<dyn Intake>,
            reads: Replies<PortError>,
            acks: Replies<AckFault>,
            faults: Mutex<usize>,
            calls: Mutex<Vec<Call>>,
            unbounded: Mutex<bool>,
            batch: Mutex<Option<Batch>>,
        }

        impl Scripted {
            fn new(inner: Arc<dyn Intake>) -> Self {
                Self {
                    inner,
                    reads: Mutex::default(),
                    acks: Mutex::default(),
                    faults: Mutex::default(),
                    calls: Mutex::default(),
                    unbounded: Mutex::default(),
                    batch: Mutex::default(),
                }
            }

            /// The next read returns `batch`, whatever its source and `after`.
            fn reply_next_read(&self, batch: Batch) {
                *lock(&self.batch) = Some(batch);
            }

            /// Subsequent reads forwarded to `inner.read` use `COMMIT` as `max`.
            fn ignore_max(&self) {
                *lock(&self.unbounded) = true;
            }

            fn fail_next_read(&self, source: &SourceId, error: PortError) {
                lock(&self.reads).insert(source.clone(), VecDeque::from([Some(error)]));
            }

            /// The next read of `source` goes through, and the one after it returns `error`.
            fn fail_second_read(&self, source: &SourceId, error: PortError) {
                lock(&self.reads).insert(source.clone(), VecDeque::from([None, Some(error)]));
            }

            fn lose_next_ack(&self, source: &SourceId, error: PortError) {
                lock(&self.acks).insert(
                    source.clone(),
                    VecDeque::from([Some(AckFault::BeforeApply(error))]),
                );
            }

            fn lose_second_ack(&self, source: &SourceId, error: PortError) {
                lock(&self.acks).insert(
                    source.clone(),
                    VecDeque::from([None, Some(AckFault::BeforeApply(error))]),
                );
            }

            fn lose_next_ack_reply(&self, source: &SourceId, error: PortError) {
                lock(&self.acks).insert(
                    source.clone(),
                    VecDeque::from([Some(AckFault::AfterApply(error))]),
                );
            }

            fn faults(&self) -> usize {
                *lock(&self.faults)
            }

            fn scripted<T>(&self, replies: &Replies<T>, source: &SourceId) -> Option<T> {
                let reply = lock(replies).get_mut(source).and_then(VecDeque::pop_front);
                let error = reply.flatten();
                *lock(&self.faults) += usize::from(error.is_some());
                error
            }

            fn calls(&self) -> Vec<Call> {
                lock(&self.calls).clone()
            }

            fn forget_calls(&self) {
                lock(&self.calls).clear();
            }
        }

        impl Intake for Scripted {
            fn read(
                &self,
                source: &SourceId,
                after: Position,
                max: usize,
            ) -> Result<Batch, PortError> {
                let call = Call::Read {
                    source: source.clone(),
                    after,
                    max,
                };
                lock(&self.calls).push(call);
                if let Some(batch) = lock(&self.batch).take() {
                    return Ok(batch);
                }
                let max = if *lock(&self.unbounded) { COMMIT } else { max };
                match self.scripted(&self.reads, source) {
                    Some(error) => Err(error),
                    None => self.inner.read(source, after, max),
                }
            }

            fn ack(&self, source: &SourceId, through: Position) -> Result<(), PortError> {
                let call = Call::Ack {
                    source: source.clone(),
                    through,
                };
                lock(&self.calls).push(call);
                match self.scripted(&self.acks, source) {
                    Some(AckFault::BeforeApply(error)) => Err(error),
                    Some(AckFault::AfterApply(error)) => {
                        self.inner.ack(source, through)?;
                        Err(error)
                    }
                    None => self.inner.ack(source, through),
                }
            }

            fn last(&self, source: &SourceId) -> Result<Position, PortError> {
                self.inner.last(source)
            }
        }

        /// The first worker's clock behind a hook: once a race is armed for a source, the kernel's next reading
        /// of its worker's clock first runs the second kernel handle's whole `intake` of that source. The kernel
        /// reads its worker's clock to mint an id, so the second handle's commit lands inside the first handle's
        /// call.
        struct Racing {
            inner: Arc<dyn Clock>,
            rival: Kernel,
            armed: Mutex<Option<SourceId>>,
            raced: Mutex<Option<Result<IntakeOutcome, KernelError>>>,
        }

        impl Racing {
            fn race(&self, source: &SourceId) {
                *lock(&self.armed) = Some(source.clone());
            }

            /// What the second handle's `intake` answered, or `None` when the race never ran.
            fn raced(&self) -> Option<Result<IntakeOutcome, KernelError>> {
                lock(&self.raced).take()
            }
        }

        impl Clock for Racing {
            fn now(&self) -> Timestamp {
                let armed = lock(&self.armed).take();
                if let Some(source) = armed {
                    *lock(&self.raced) = Some(self.rival.intake(&source, COMMIT));
                }
                self.inner.now()
            }
        }

        /// `SlowBlobs` advances the record store's clock by `gap` after every `inner.put` call, including calls
        /// that return `Err`.
        struct SlowBlobs {
            inner: Arc<dyn BlobStore>,
            store: InMemoryRecordStore,
            gap: u64,
        }

        impl BlobStore for SlowBlobs {
            fn put(
                &self,
                compartment: CompartmentId,
                bytes: &[u8],
            ) -> Result<ContentHash, PortError> {
                let hash = self.inner.put(compartment, bytes);
                self.store.advance(self.gap);
                hash
            }

            fn get(
                &self,
                compartment: CompartmentId,
                hash: &ContentHash,
            ) -> Result<Option<Vec<u8>>, PortError> {
                self.inner.get(compartment, hash)
            }
        }

        struct CountedBlobs {
            inner: Arc<dyn BlobStore>,
            calls: Mutex<usize>,
        }

        impl CountedBlobs {
            fn calls(&self) -> usize {
                *lock(&self.calls)
            }
        }

        impl BlobStore for CountedBlobs {
            fn put(
                &self,
                compartment: CompartmentId,
                bytes: &[u8],
            ) -> Result<ContentHash, PortError> {
                *lock(&self.calls) += 1;
                self.inner.put(compartment, bytes)
            }

            fn get(
                &self,
                compartment: CompartmentId,
                hash: &ContentHash,
            ) -> Result<Option<Vec<u8>>, PortError> {
                *lock(&self.calls) += 1;
                self.inner.get(compartment, hash)
            }
        }

        /// One scope with its compartment, a kernel over the first worker's ports with the scripted intake, a
        /// second kernel handle over a second worker's ports behind the first worker's clock, and the store's
        /// clock at `start` with both workers' clocks `skew` milliseconds past it.
        struct World {
            ports: InMemoryPorts,
            intake: Arc<Scripted>,
            clock: Arc<Racing>,
            kernel: Kernel,
            health_reader: Kernel,
            scope: ScopeId,
            compartment: CompartmentId,
        }

        impl World {
            fn new(start: u64, skew: u64) -> Self {
                let ports = InMemoryPorts::new(start);
                let at = Timestamp::from_millis(start);
                ports.record_store().set(at);
                ports.clock().set(Timestamp::from_millis(start + skew));
                let mut wired = ports.ports();
                let intake = Arc::new(Scripted::new(wired.intake.clone()));
                wired.intake = intake.clone();
                let second = ports.worker();
                second.clock().set(Timestamp::from_millis(start + skew));
                let mut rival = second.ports();
                rival.intake = intake.clone();
                let clock = Arc::new(Racing {
                    inner: wired.clock.clone(),
                    rival: Kernel::new(rival, WorkerId::mint(at, 3).unwrap()),
                    armed: Mutex::default(),
                    raced: Mutex::default(),
                });
                wired.clock = clock.clone();
                let only = uncalled::ports(STORE_ALONE, wired.record_store.clone());
                // Draw `1 << 64` distinguishes `health_reader` from `kernel` (draw `1`) and `rival` (draw `3`).
                let health_reader = Kernel::new(only, WorkerId::mint(at, 1 << 64).unwrap());
                let kernel = Kernel::new(wired, WorkerId::mint(at, 1).unwrap());
                let scope = ScopeId::mint(at, 2).unwrap();
                let compartment = CompartmentId::of(scope);
                let budget = Budget::capped_at(Cost::from_billionths(1));
                let scope_record = Scope::new(scope, Authority::empty(), budget, compartment, at);
                let world = Self {
                    ports,
                    intake,
                    clock,
                    kernel,
                    health_reader,
                    scope,
                    compartment,
                };
                world.clocks_apart();
                world.put(Record::Scope(scope_record));
                world
            }

            /// A fixture commit of `record` under its next version, through the kernel's own store handle.
            fn put(&self, record: Record) {
                let store = self.ports.record_store();
                let expect = match store.get(&record.key()).unwrap() {
                    Some(row) => Expect::Version(row.version()),
                    None => Expect::Absent,
                };
                assert_eq!(store.commit(Transaction::new().put(record, expect)), Ok(()));
            }

            /// Registers `source` in the world's scope and compartment, created at the store's time.
            fn register(&self, source: &SourceId, stale_after_ms: u64) {
                let (scope, compartment, now) = (self.scope, self.compartment, self.now());
                let cursor =
                    SourceCursor::new(source.clone(), stale_after_ms, scope, compartment, now);
                self.put(Record::SourceCursor(cursor));
            }

            fn now(&self) -> Timestamp {
                self.ports.record_store().now().unwrap()
            }

            fn advance(&self, millis: u64) {
                self.ports.record_store().advance(millis);
                self.clocks_apart();
            }

            fn set(&self, at: u64) {
                self.ports.record_store().set(Timestamp::from_millis(at));
                self.clocks_apart();
            }

            /// Reads both clocks, so a world whose worker clock was never set apart fails every case.
            fn clocks_apart(&self) {
                let (store, worker) = (self.now(), self.ports.clock().now());
                assert!(store < worker, "the store's clock stays below the worker's");
            }

            fn commits(&self) -> u64 {
                self.ports.record_store().commits()
            }

            fn push(&self, source: &SourceId, arrival: Arrival) -> Position {
                self.ports.intake().push(source, arrival)
            }

            /// One arrival of `source` for each of `keys`, in order, each with its key's text as the payload.
            fn push_keys(&self, source: &SourceId, keys: &[String]) -> Vec<Position> {
                let push = |key: &String| self.push(source, arrival(key, key.as_bytes()));
                keys.iter().map(push).collect()
            }

            fn hooked(&self) -> Arc<Hooked> {
                Hooked::over(self.ports.record_store().worker())
            }

            fn no_scan(&self) -> Arc<NoScan> {
                NoScan::over(self.ports.record_store().worker())
            }

            fn kernel_over(&self, store: Arc<dyn RecordStore>, draw: u128) -> Kernel {
                self.worker_over(store, draw).0
            }

            fn worker_over(
                &self,
                store: Arc<dyn RecordStore>,
                draw: u128,
            ) -> (Kernel, InMemoryPorts) {
                let (ports, worker) = self.worker_ports(store);
                let id = WorkerId::mint(self.now(), draw).unwrap();
                (Kernel::new(ports, id), worker)
            }

            fn worker_ports(&self, store: Arc<dyn RecordStore>) -> (Ports, InMemoryPorts) {
                let worker = self.ports.worker();
                worker.clock().set(self.ports.clock().now());
                let mut ports = worker.ports();
                ports.record_store = store;
                ports.intake = self.intake.clone();
                (ports, worker)
            }

            fn counted_over(
                &self,
                store: Arc<dyn RecordStore>,
                draw: u128,
            ) -> (Kernel, Arc<CountedBlobs>) {
                let (mut ports, _) = self.worker_ports(store);
                let blobs = Arc::new(CountedBlobs {
                    inner: ports.blob_store.clone(),
                    calls: Mutex::default(),
                });
                ports.blob_store = blobs.clone();
                let id = WorkerId::mint(self.now(), draw).unwrap();
                (Kernel::new(ports, id), blobs)
            }

            fn kernel_with_slow_blobs(&self, store: Arc<Hooked>, draw: u128, gap: u64) -> Kernel {
                let worker = self.ports.worker();
                worker.clock().set(self.ports.clock().now());
                let mut ports = worker.ports();
                ports.blob_store = Arc::new(SlowBlobs {
                    inner: ports.blob_store.clone(),
                    store: self.ports.record_store().worker(),
                    gap,
                });
                ports.record_store = store;
                ports.intake = self.intake.clone();
                Kernel::new(ports, WorkerId::mint(self.now(), draw).unwrap())
            }

            fn peer_put_of_cursor(&self, source: &SourceId) -> impl FnOnce() + Send + 'static {
                let store = self.ports.record_store().worker();
                let key = Key::SourceCursor(source.clone());
                move || {
                    let row = store.get(&key).unwrap().expect("a registered source");
                    let expect = Expect::Version(row.version());
                    let put = Transaction::new().put(row.into_record(), expect);
                    assert_eq!(store.commit(put), Ok(()));
                }
            }

            fn ids(&self, source: &SourceId, keys: &[String]) -> Vec<EventId> {
                let one = |key: &String| {
                    let events = self.deliveries(source, key);
                    let [event] = &events[..] else {
                        panic!("one event under {key}: {events:?}");
                    };
                    event.id
                };
                let mut ids: Vec<EventId> = keys.iter().map(one).collect();
                ids.sort_unstable();
                ids
            }

            fn keyed(&self, returned: &[EventId]) -> Vec<(EventId, DeliveryId)> {
                let stored = |id: &EventId| (*id, self.event(*id).delivery_id);
                let mut keyed: Vec<_> = returned.iter().map(stored).collect();
                keyed.sort_unstable();
                keyed
            }

            /// Panics unless `source` holds exactly one stored event for each of `keys`.
            fn pushed(
                &self,
                source: &SourceId,
                keys: &[&DeliveryKey],
            ) -> Vec<(EventId, DeliveryId)> {
                let one = |key: &&DeliveryKey| {
                    let events = self.deliveries(source, key.as_str());
                    let [event] = &events[..] else {
                        panic!("one event under {key:?}: {events:?}");
                    };
                    (event.id, event.delivery_id.clone())
                };
                let mut pushed: Vec<_> = keys.iter().map(one).collect();
                pushed.sort_unstable();
                pushed
            }

            fn source_ids(&self, source: &SourceId) -> Vec<EventId> {
                let events = self.events().into_iter();
                let own = events.filter(|event| event.delivery_id.source() == source);
                let mut ids: Vec<EventId> = own.map(|event| event.id).collect();
                ids.sort_unstable();
                ids
            }

            fn positions(&self, source: &SourceId) -> [Position; 2] {
                [self.cursor(source).position, self.acked(source)]
            }

            fn acked(&self, source: &SourceId) -> Position {
                self.ports.intake().acked(source)
            }

            fn cursor(&self, source: &SourceId) -> SourceCursor {
                let row = self
                    .ports
                    .record_store()
                    .get(&Key::SourceCursor(source.clone()));
                match row.unwrap().expect("a registered source").into_record() {
                    Record::SourceCursor(cursor) => cursor,
                    other => panic!("{other:?} under a cursor key"),
                }
            }

            /// Every stored record of every kind, with its version.
            fn state(&self) -> Vec<Versioned> {
                let store = self.ports.record_store();
                RecordKind::ALL
                    .into_iter()
                    .flat_map(|kind| store.scan(kind).unwrap())
                    .collect()
            }

            /// Every stored event, counted before any grouping by delivery id.
            fn events(&self) -> Vec<Event> {
                let rows = self.ports.record_store().scan(RecordKind::Event).unwrap();
                let events = rows.into_iter().map(|row| match row.into_record() {
                    Record::Event(event) => event,
                    other => panic!("{other:?} in a scan of events"),
                });
                events.collect()
            }

            fn event(&self, id: EventId) -> Event {
                let row = self.ports.record_store().get(&Key::Event(id)).unwrap();
                match row.expect("a stored event").into_record() {
                    Record::Event(event) => event,
                    other => panic!("{other:?} under an event key"),
                }
            }

            /// The events of the delivery id of `source` and `key`.
            fn deliveries(&self, source: &SourceId, key: &str) -> Vec<Event> {
                let delivery = DeliveryId::new(source.clone(), DeliveryKey::new(key).unwrap());
                let events = self.events().into_iter();
                events
                    .filter(|event| event.delivery_id == delivery)
                    .collect()
            }

            fn blob(&self, compartment: CompartmentId, hash: &ContentHash) -> Option<Vec<u8>> {
                let blobs = self.ports.ports().blob_store;
                blobs.get(compartment, hash).unwrap()
            }

            fn task(&self, id: TaskId) -> Task {
                let row = self.ports.record_store().get(&Key::Task(id)).unwrap();
                match row.expect("a stored task").into_record() {
                    Record::Task(task) => task,
                    other => panic!("{other:?} under a task key"),
                }
            }

            fn health(&self, source: &SourceId) -> IntakeHealth {
                self.health_reader.intake_health(source).unwrap()
            }

            /// A failed read of `source` with `error`: `intake` answers `SourceUnreadable`. The call asks for two
            /// chunks, and the kernel's first read asks for at most one chunk, `COMMIT_BOUND` deliveries.
            fn fail(&self, source: &SourceId, error: &PortError) {
                self.intake.fail_next_read(source, error.clone());
                let refused = self.kernel.intake(source, 2 * COMMIT);
                assert_eq!(refused, Err(KernelError::SourceUnreadable));
            }
        }

        /// The kernel's chunk bound, as `COMMIT_BOUND` holds it.
        const COMMIT: usize = tod_core::ports::intake::COMMIT_BOUND;

        const PLANS: usize = 8;

        fn sorted(mut outcome: IntakeOutcome) -> IntakeOutcome {
            outcome.stored.sort_unstable();
            outcome
        }

        fn named(answers: &[&Result<IntakeOutcome, KernelError>]) -> Vec<EventId> {
            let outcomes = answers.iter().filter_map(|answer| answer.as_ref().ok());
            let mut ids: Vec<EventId> = outcomes.flat_map(|o| o.stored.clone()).collect();
            ids.sort_unstable();
            ids
        }

        fn drained(source: &SourceId, after: Position, last: Position) -> [Call; 4] {
            [
                read_of(source, after),
                ack_of(source, last),
                read_of(source, last),
                ack_of(source, last),
            ]
        }

        fn read_of(source: &SourceId, after: Position) -> Call {
            read_at(source, after, COMMIT)
        }

        fn read_at(source: &SourceId, after: Position, max: usize) -> Call {
            let source = source.clone();
            Call::Read { source, after, max }
        }

        fn ack_of(source: &SourceId, through: Position) -> Call {
            let source = source.clone();
            Call::Ack { source, through }
        }

        /// The staleness bound of a source whose case moves the clock by no bound of its own.
        const BOUND: u64 = 60_000;

        const KINDS: [PortErrorKind; 3] = [
            PortErrorKind::Unavailable,
            PortErrorKind::Refused,
            PortErrorKind::OutcomeUnknown,
        ];

        fn source(name: &str) -> SourceId {
            SourceId::new(name).unwrap()
        }

        fn arrival(key: &str, payload: &[u8]) -> Arrival {
            let kind = EventKind::new("build").unwrap();
            Arrival::new(
                DeliveryKey::new(key).unwrap(),
                kind,
                vec![],
                payload.to_vec(),
            )
        }

        /// The 16-byte subject ids alone exceed `MAX_BODY_LEN`, so intake refuses the arrival as `TooLarge`.
        fn oversized(key: &str, at: Timestamp) -> Arrival {
            let count = MAX_BODY_LEN / 16 + 1;
            let draws = 0..u128::try_from(count).unwrap();
            let subjects = draws.map(|draw| SubjectId::mint(at, draw).unwrap());
            let kind = EventKind::new("build").unwrap();
            let key = DeliveryKey::new(key).unwrap();
            Arrival::new(key, kind, subjects.collect(), b"oversized".to_vec())
        }

        fn refusal(at: Timestamp) -> IntakeFailure {
            let detail = "the arrival is too large to store or to bind";
            IntakeFailure::new(at, PortError::new(PortErrorKind::Refused, detail))
        }

        fn stamp() -> DeliveredBy {
            DeliveredBy::Connection(ConnectionId::new("intake").unwrap())
        }

        #[track_caller]
        fn assert_stamped(world: &World) {
            for event in world.events() {
                assert_eq!(event.delivered_by, stamp(), "{:?}", event.id);
            }
        }

        /// `WIDER` is the first store time with a four-byte varint.
        const WIDER: u64 = 1 << 21;

        /// At `at`, the event record for `source` encodes to exactly `MAX_BODY_LEN` bytes with a task bound.
        fn at_limit(world: &World, source: &SourceId, label: &str, at: Timestamp) -> Arrival {
            const KEY: usize = 200;
            let key = |len: usize| format!("{label}{}", "k".repeat(len - label.len()));
            let bound_len = |subjects: &[SubjectId], key: &str| {
                let delivery = DeliveryId::new(source.clone(), DeliveryKey::new(key).unwrap());
                let (id, kind) = (
                    EventId::mint(at, 0).unwrap(),
                    EventKind::new("build").unwrap(),
                );
                let (scope, compartment) = (world.scope, world.compartment);
                let payload = ContentHash::of(key.as_bytes());
                let mut event = Event::new(id, delivery, kind, payload, scope, compartment, at);
                event.subjects = subjects.to_vec();
                event.task = Some(TaskId::mint(at, 0).unwrap());
                event.delivered_by = stamp();
                encode(&Record::Event(event)).unwrap().len()
            };
            // The subject count's varint takes two bytes more than the empty list's.
            let count = (MAX_BODY_LEN - bound_len(&[], &key(KEY)) - 2) / 16;
            let draws = 0..u128::try_from(count).unwrap();
            let subjects: Vec<_> = draws
                .map(|draw| SubjectId::mint(at, draw).unwrap())
                .collect();
            let fitting = key(MAX_BODY_LEN - (bound_len(&subjects, &key(KEY)) - KEY));
            let len = bound_len(&subjects, &fitting);
            assert_eq!(len, MAX_BODY_LEN, "the arrival fills the body");
            let kind = EventKind::new("build").unwrap();
            let key = DeliveryKey::new(&fitting).unwrap();
            Arrival::new(key, kind, subjects, fitting.into())
        }

        /// Returns `true` when intake's event for `arrival` from `source` at store time `at` encodes with a task
        /// bound.
        fn fits(world: &World, source: &SourceId, arrival: &Arrival, at: Timestamp) -> bool {
            let delivery = DeliveryId::new(source.clone(), arrival.key().clone());
            let (id, kind) = (EventId::mint(at, 0).unwrap(), arrival.kind().clone());
            let (scope, compartment) = (world.scope, world.compartment);
            let payload = ContentHash::of(arrival.payload());
            let mut event = Event::new(id, delivery, kind, payload, scope, compartment, at);
            event.subjects = arrival.subjects().to_vec();
            event.task = Some(arrival.task().unwrap_or(TaskId::mint(at, 0).unwrap()));
            event.correlation_id = arrival.correlation_id();
            event.delivered_by = stamp();
            encode(&Record::Event(event)).is_ok()
        }

        /// A store start and a worker clock skew: the worker's clock reads later than the store's by more than
        /// any case moves the store's clock.
        fn clocks(stream: &mut Stream) -> (u64, u64) {
            (stream.between(1, 1 << 40), stream.between(1 << 20, 1 << 30))
        }

        /// A port error of `kind` with a drawn detail of `shortest` to `PortError::MAX_DETAIL_LEN` bytes.
        fn port_error(stream: &mut Stream, kind: PortErrorKind, shortest: usize) -> PortError {
            let detail = stream.text(shortest, PortError::MAX_DETAIL_LEN);
            let error = PortError::new(kind, &detail);
            assert_eq!(
                error.detail(),
                detail,
                "a detail within the bound is kept whole"
            );
            error
        }

        #[test]
        fn a_bundle_is_one_event_and_one_blob() {
            run("a_bundle_is_one_event_and_one_blob", |stream| {
                let (start, skew) = clocks(stream);
                let build = stream.text(1, MAX_BUILD_LEN);
                let seed = stream.draw();
                let invariant = stream.text(1, MAX_INVARIANT_LEN);
                let artifacts: Vec<Locator> = (0..stream.count(0, MAX_ARTIFACTS))
                    .map(|_| Locator::new(&stream.text(1, 40)).unwrap())
                    .collect();
                let keys = stream.keys("bundle", 2, 2);
                let ci = source("ci");

                let world = World::new(start, skew);
                world.register(&ci, BOUND);
                let bundles: Vec<FailureBundle> = keys
                    .iter()
                    .map(|key| {
                        let key = BundleKey::new(key);
                        let (build, invariant) = (build.clone(), invariant.clone());
                        FailureBundle::new(key, build, seed, invariant, artifacts.clone())
                    })
                    .collect();
                for bundle in &bundles {
                    world.push(&ci, bundle.arrival().unwrap());
                }
                let outcome = world.kernel.intake(&ci, COMMIT).unwrap();
                assert_eq!((outcome.stored.len(), outcome.duplicates), (2, 0));
                let encoding = bundles[0].encode().unwrap();
                assert_eq!(
                    bundles[1].encode().unwrap(),
                    encoding,
                    "the key stays outside the bytes"
                );
                let hash = ContentHash::of(&encoding);
                let cursor = world.cursor(&ci);
                for (id, key) in outcome.stored.iter().zip(&keys) {
                    let event = world.event(*id);
                    let delivery = DeliveryId::new(ci.clone(), DeliveryKey::new(key).unwrap());
                    assert_eq!(event.delivery_id, delivery, "in delivery order");
                }
                let mut tasks = Vec::new();
                let mut ids = Vec::new();
                for (key, bundle) in keys.iter().zip(&bundles) {
                    // Each key's one event, matched by its delivery id.
                    let events = world.deliveries(&ci, key);
                    let [event] = &events[..] else {
                        panic!("one event under {key}: {events:?}");
                    };
                    let id = &event.id;
                    ids.push(*id);
                    // The kind is the contract's text, written here, so a changed constant fails the case.
                    assert_eq!(event.kind, EventKind::new("failure-bundle").unwrap());
                    assert_eq!(event.payload_hash, hash);
                    assert_eq!(
                        (event.subjects.len(), event.task, event.correlation_id),
                        (0, None, None)
                    );
                    let bytes = world.blob(cursor.compartment, &hash);
                    let bytes = bytes.expect("the payload in the cursor's compartment");
                    assert_eq!(bytes, encoding);
                    let key = BundleKey::new(key);
                    assert_eq!(FailureBundle::decode(key, &bytes).as_ref(), Ok(bundle));
                    let task = world.kernel.bind(*id).unwrap().expect("a new task");
                    assert!(!tasks.contains(&task), "each event binds a task of its own");
                    tasks.push(task);
                    // Three fields alone: a later unit adds fields to `Task`.
                    let Task {
                        serves,
                        scope,
                        compartment,
                        ..
                    } = world.task(task);
                    assert_eq!(
                        (serves, scope, compartment),
                        (Serves::Goal, cursor.scope, cursor.compartment)
                    );
                    assert_eq!(world.event(*id).task, Some(task));
                }
                let mut stored = outcome.stored.clone();
                stored.sort_unstable();
                ids.sort_unstable();
                assert_eq!(stored, ids, "the outcome names each event once");
                assert_eq!(world.events().len(), 2, "two events and no other");
            });
        }

        #[test]
        fn a_repeat_stores_nothing() {
            run("a_repeat_stores_nothing", |stream| {
                let (start, skew) = clocks(stream);
                let keys = stream.keys("delivery", 10, 10);
                let (repeated, others, tail) = (keys[0].clone(), &keys[1..8], &keys[8..]);
                // The first read holds the original, other keys around it and the repeat; the later call holds
                // a repeat and a new key; the last holds a repeat after every event is handled.
                let before = stream.count(0, 3);
                let between = stream.count(0, 3);
                let bytes: Vec<Vec<u8>> = (0..4)
                    .map(|nth| format!("{nth}-{}", stream.draw()).into_bytes())
                    .collect();
                // The last repeat comes after the source's own staleness bound has passed since the original.
                let aged = stream.between(BOUND + 1, 2 * BOUND);
                let raced = stream.keys("raced", 2, 5);
                let ci = source("ci");

                let world = World::new(start, skew);
                world.register(&ci, BOUND);
                world.push_keys(&ci, &others[..before]);
                world.push(&ci, arrival(&repeated, &bytes[0]));
                world.push_keys(&ci, &others[before..before + between]);
                let through = world.push(&ci, arrival(&repeated, &bytes[1]));
                // Each call ends with the outcome, the cursor and the acknowledgement at the last delivery pushed,
                // a repeat included.
                let settled = |outcome: &IntakeOutcome, through: Position| {
                    let at = [
                        outcome.position,
                        world.cursor(&ci).position,
                        world.acked(&ci),
                    ];
                    assert_eq!(at, [through; 3], "taken in through the last delivery");
                };
                let first = world.kernel.intake(&ci, COMMIT).unwrap();
                settled(&first, through);
                let distinct = before + between + 1;
                assert_eq!(
                    (first.stored.len(), first.duplicates),
                    (distinct, 1),
                    "a repeat inside one read"
                );
                let fresh = &others[before + between];
                world.push(&ci, arrival(&repeated, &bytes[2]));
                let through = world.push(&ci, arrival(fresh, fresh.as_bytes()));
                let later = world.kernel.intake(&ci, COMMIT).unwrap();
                settled(&later, through);
                assert_eq!(
                    (later.stored.len(), later.duplicates),
                    (1, 1),
                    "a repeat in a later call"
                );
                assert_eq!(
                    world.event(later.stored[0]).delivery_id.key().as_str(),
                    fresh
                );
                assert_eq!(
                    world.events().len(),
                    distinct + 1,
                    "the events, before any grouping"
                );
                let original = world.deliveries(&ci, &repeated);
                assert_eq!(original.len(), 1, "one event for the repeated key");
                assert_eq!(
                    original[0].payload_hash,
                    ContentHash::of(&bytes[0]),
                    "the first delivery's hash"
                );
                for other in &bytes[1..3] {
                    assert_eq!(
                        world.blob(world.compartment, &ContentHash::of(other)),
                        None,
                        "a repeat's bytes are not stored"
                    );
                }

                // The repeated key's event is bound to a task as the kernel binds it, then every event is handled.
                let task = world
                    .kernel
                    .bind(original[0].id)
                    .unwrap()
                    .expect("a new task");
                for mut event in world.events() {
                    event.status = EventStatus::Handled;
                    world.put(Record::Event(event));
                }
                let bound = world.deliveries(&ci, &repeated);
                assert_eq!(
                    (bound[0].task, bound[0].status),
                    (Some(task), EventStatus::Handled)
                );
                world.advance(aged);
                let through = world.push(&ci, arrival(&repeated, &bytes[3]));
                // A call for exactly the one repeat: no further chunk of the call moves the cursor or
                // acknowledges in this chunk's place.
                let handled = world.kernel.intake(&ci, 1).unwrap();
                settled(&handled, through);
                assert_eq!(
                    (handled.stored.len(), handled.duplicates),
                    (0, 1),
                    "a repeat of a handled event"
                );
                assert_eq!(world.events().len(), distinct + 1);
                assert_eq!(
                    world.deliveries(&ci, &repeated),
                    bound,
                    "the handled, bound event stays as it was"
                );
                assert_eq!(bound[0].payload_hash, ContentHash::of(&bytes[0]));
                assert_eq!(
                    world.blob(world.compartment, &ContentHash::of(&bytes[3])),
                    None
                );

                // A chunk of repeats alone does not end a call, and `max` bounds what the call consumes: of one
                // chunk of repeats and two new keys, a call for one delivery more than a chunk takes the repeats
                // and the first new key, and the second new key waits for the next call.
                for _ in 0..COMMIT {
                    world.push(&ci, arrival(&repeated, &bytes[3]));
                }
                let through = world.push(&ci, arrival(&tail[0], tail[0].as_bytes()));
                let left = world.push(&ci, arrival(&tail[1], tail[1].as_bytes()));
                let bounded = world.kernel.intake(&ci, COMMIT + 1).unwrap();
                assert_eq!(
                    (bounded.stored.len(), bounded.duplicates),
                    (1, COMMIT),
                    "a chunk of repeats, then one new delivery"
                );
                settled(&bounded, through);
                assert_eq!(world.deliveries(&ci, &tail[0]).len(), 1);
                assert_eq!(world.deliveries(&ci, &tail[1]), [], "past the call's max");
                let rest = world.kernel.intake(&ci, COMMIT).unwrap();
                assert_eq!((rest.stored.len(), rest.duplicates), (1, 0));
                settled(&rest, left);
                assert_eq!(world.deliveries(&ci, &repeated), bound);
                assert_eq!(world.events().len(), distinct + 3);

                // Two kernel handles take in one read's deliveries: the second handle's whole call runs between
                // the first handle's read and its commit. Each delivery id still has one event, and the two
                // outcomes together name each event once.
                let ends: Vec<Position> = raced
                    .iter()
                    .map(|key| world.push(&ci, arrival(key, key.as_bytes())))
                    .collect();
                world.intake.forget_calls();
                world.clock.race(&ci);
                let ours = world.kernel.intake(&ci, COMMIT).unwrap();
                let theirs = world.clock.raced();
                let theirs = theirs.expect("the second handle ran inside the call");
                let theirs = theirs.unwrap();
                // The log's first two calls are the two handles' reads after one position: the second handle
                // read what the first had read and not yet committed.
                let calls = world.intake.calls();
                let [
                    Call::Read { after: first, .. },
                    Call::Read { after: second, .. },
                    ..,
                ] = &calls[..]
                else {
                    panic!("two reads first: {calls:?}");
                };
                assert_eq!(first, second, "{calls:?}");
                let mut committed = Vec::with_capacity(raced.len());
                for key in &raced {
                    let events = world.deliveries(&ci, key);
                    assert_eq!(events.len(), 1, "one event under {key}: {events:?}");
                    committed.push(events[0].id);
                }
                assert_eq!(world.events().len(), distinct + 3 + raced.len());
                settled(&ours, *ends.last().unwrap());
                let mut named = ours.stored;
                named.extend(theirs.stored);
                named.sort_unstable();
                committed.sort_unstable();
                assert_eq!(
                    named, committed,
                    "the outcomes name each committed event once"
                );
                assert_stamped(&world);
            });
        }

        #[test]
        fn stored_failure_is_the_error_the_read_returned() {
            run("stored_failure_is_the_error_the_read_returned", |stream| {
                // One of the three kinds carries a detail of exactly `MAX_DETAIL_LEN` bytes.
                let longest = stream.count(0, 2);
                let plans: Vec<_> = KINDS
                    .into_iter()
                    .enumerate()
                    .map(|(nth, kind)| {
                        let (start, skew) = clocks(stream);
                        let taken = stream.keys("taken", 1, 5);
                        let waiting = stream.keys("waiting", 1, 5);
                        let gap = stream.between(1, 1_000);
                        let shortest = if nth == longest {
                            PortError::MAX_DETAIL_LEN
                        } else {
                            1
                        };
                        let error = port_error(stream, kind, shortest);
                        let second = stream.keys("second", COMMIT + 1, COMMIT + 5);
                        (start, skew, taken, waiting, gap, error, second)
                    })
                    .collect();
                for (start, skew, taken, waiting, gap, error, second) in plans {
                    let ci = source("ci");
                    let world = World::new(start, skew);
                    world.register(&ci, BOUND);
                    world.push_keys(&ci, &taken);
                    world.kernel.intake(&ci, COMMIT).unwrap();
                    world.push_keys(&ci, &waiting);
                    world.advance(gap);
                    let before = world.cursor(&ci);
                    assert!(before.position > Position::START && before.checked_at.is_some());
                    let events = world.events();
                    world.intake.forget_calls();

                    world.fail(&ci, &error);
                    let calls = world.intake.calls();
                    let [Call::Read { source, after, max }] = &calls[..] else {
                        panic!("one read and no acknowledgement: {calls:?}");
                    };
                    // `fail` asks two chunks, so the kernel's first read asks one whole chunk: `COMMIT`.
                    assert_eq!(
                        (source, *after, *max),
                        (&ci, before.position, COMMIT),
                        "one read of one whole chunk"
                    );
                    let after = world.cursor(&ci);
                    let stored = after.last_failure.clone().expect("a stored failure");
                    assert_eq!(
                        (stored.reason().kind(), stored.reason().detail()),
                        (error.kind(), error.detail())
                    );
                    assert_eq!(
                        stored,
                        IntakeFailure::new(world.now(), error.clone()),
                        "at the store's time"
                    );
                    assert_eq!(
                        after,
                        SourceCursor {
                            last_failure: Some(stored.clone()),
                            ..before
                        },
                        "every other field kept"
                    );
                    assert_eq!(world.events(), events, "a failed read stores no event");
                    assert_eq!(world.acked(&ci), before.position);
                    let health = world.health(&ci);
                    assert_eq!(
                        (health.state, health.last_failure),
                        (HealthState::Unreadable, Some(stored.clone()))
                    );
                    // One millisecond past the failure's own bound the source reads stale, its pending events and
                    // its stored failure notwithstanding, and the answer still carries the failure.
                    world.advance(BOUND + 1);
                    let aged = world.health(&ci);
                    assert_eq!(
                        (aged.state, aged.last_failure, aged.pending),
                        (HealthState::Stale, Some(stored), taken.len())
                    );

                    let good = world.kernel.intake(&ci, COMMIT).unwrap();
                    assert_eq!(good.stored.len(), waiting.len());
                    assert_eq!(
                        world.cursor(&ci).last_failure,
                        None,
                        "a good read clears the failure"
                    );
                    assert_eq!(world.health(&ci).last_failure, None);

                    // A failed read in a call's second chunk: the first chunk stays stored and acknowledged, the
                    // cursor stands at its end with its good check, and the failure is stored as a first read's is.
                    let ends = world.push_keys(&ci, &second);
                    world.advance(gap);
                    let (before, events) = (world.cursor(&ci), world.events().len());
                    let owned = world.source_ids(&ci);
                    world.intake.forget_calls();
                    world.intake.fail_second_read(&ci, error.clone());
                    let taken = world.kernel.intake(&ci, 2 * COMMIT).map(sorted);
                    let chunk_end = ends[COMMIT - 1];
                    let first = world.ids(&ci, &second[..COMMIT]);
                    let expected = IntakeOutcome::new(first, 0, chunk_end);
                    assert_eq!(taken, Ok(expected), "the first chunk's ids at its end");
                    let (read, ack) = (read_of(&ci, before.position), ack_of(&ci, chunk_end));
                    assert_eq!(world.intake.calls(), [read, ack, read_of(&ci, chunk_end)]);
                    let failure = IntakeFailure::new(world.now(), error.clone());
                    let expected = SourceCursor {
                        position: chunk_end,
                        checked_at: Some(world.now()),
                        last_failure: Some(failure),
                        ..before
                    };
                    assert_eq!(world.cursor(&ci), expected);
                    assert_eq!(world.events().len(), events + COMMIT);
                    assert_eq!(world.acked(&ci), chunk_end);

                    world.intake.forget_calls();
                    world.intake.fail_next_read(&ci, error.clone());
                    let again = world.kernel.intake(&ci, 2 * COMMIT);
                    assert_eq!(again, Err(KernelError::SourceUnreadable));
                    assert_eq!(world.intake.calls(), [read_of(&ci, chunk_end)]);
                    assert_eq!(world.events().len(), events + COMMIT, "nothing more stored");
                    world.intake.forget_calls();
                    let rest = world.kernel.intake(&ci, 2 * COMMIT).map(sorted);
                    let last = *ends.last().unwrap();
                    let later = world.ids(&ci, &second[COMMIT..]);
                    assert_eq!(rest, Ok(IntakeOutcome::new(later, 0, last)));
                    assert_eq!(world.intake.calls(), drained(&ci, chunk_end, last));
                    let named = named(&[&taken, &again, &rest]);
                    assert_eq!(named, world.ids(&ci, &second), "each id in one answer");
                    let mut owed = [owned, named].concat();
                    owed.sort_unstable();
                    assert_eq!(world.source_ids(&ci), owed, "no event outside the answers");
                }
            });
        }

        #[test]
        fn health_query_moves_no_acknowledgement() {
            run("health_query_moves_no_acknowledgement", |stream| {
                let (start, skew) = clocks(stream);
                let unread = stream.keys("unread", 1, 8);
                let taken = stream.keys("taken", 1, 8);
                let held = stream.keys("held", 1, 8);
                let gap = stream.between(0, 30_000);
                let later = stream.keys("later", 1, 8);
                let apart = stream.between(1, 10_000);
                let handled = stream.count(0, taken.len() - 1);
                let (ci, peer) = (source("ci"), source("ci-peer"));

                let world = World::new(start, skew);
                world.register(&ci, BOUND);
                world.register(&peer, BOUND);
                world.push_keys(&ci, &unread);
                // The peer's events stand at two store times, and its last good check at the later one.
                world.push_keys(&peer, &taken);
                world.kernel.intake(&peer, COMMIT).unwrap();
                let first_at = world.now();
                world.advance(apart);
                world.push_keys(&peer, &later);
                world.kernel.intake(&peer, COMMIT).unwrap();
                let checked_at = world.now();
                // A pending event that is bound to a task is still a pending event.
                let bound = world.deliveries(&peer, &later[0]).remove(0);
                world.kernel.bind(bound.id).unwrap().expect("a new task");
                world.push_keys(&peer, &held);
                world.advance(gap);
                // Two rounds: some of the older events handled, so the oldest pending time is the older one, then
                // every older event handled, so it is the later one. A handled event is no pending event.
                let mut marked = 0;
                for (done, oldest) in [(handled, first_at), (taken.len(), checked_at)] {
                    for key in &taken[marked..done] {
                        let mut event = world.deliveries(&peer, key).remove(0);
                        event.status = EventStatus::Handled;
                        world.put(Record::Event(event));
                    }
                    marked = done;
                    let (calls, commits) = (world.intake.calls(), world.commits());
                    let (state, acked) = (world.state(), [world.acked(&ci), world.acked(&peer)]);

                    let answers = [world.health(&ci), world.health(&peer)];
                    assert_eq!(
                        world.intake.calls(),
                        calls,
                        "a health query calls the intake port for nothing"
                    );
                    assert_eq!(world.commits(), commits, "a health query commits nothing");
                    assert_eq!(world.state(), state);
                    assert_eq!([world.acked(&ci), world.acked(&peer)], acked);
                    // Each answer whole. Unread deliveries stay unread: the first source's position is the start.
                    let quiet = IntakeHealth::new(HealthState::Quiet, Position::START, 0);
                    let pending = taken.len() - done + later.len();
                    let position = world.cursor(&peer).position;
                    let mut busy = IntakeHealth::new(HealthState::Busy, position, pending);
                    busy.checked_at = Some(checked_at);
                    busy.oldest_pending_at = Some(oldest);
                    assert_eq!(answers, [quiet, busy]);
                }
            });
        }

        #[test]
        fn two_failing_sources_keep_their_own_failures() {
            run("two_failing_sources_keep_their_own_failures", |stream| {
                // Two variants: the good read after the two failures is either source's. The clock then moves
                // past both good checks' bound and stays within it of both failures.
                let plans: Vec<_> = [0, 1]
                    .map(|recovers| {
                        let (start, skew) = clocks(stream);
                        let first = stream.count(0, 2);
                        let kinds = [KINDS[first], KINDS[(first + stream.count(1, 2)) % 3]];
                        let errors = kinds.map(|kind| port_error(stream, kind, 1));
                        let gaps = [stream.between(1, 5_000), stream.between(1, 5_000)];
                        // The clock comes to `past` after the bound of both good checks, at most the first
                        // gap, so it stays within the bound of the first failure and of the later second.
                        let past = stream.between(1, gaps[0]);
                        (recovers, start, skew, errors, gaps, past)
                    })
                    .into();
                for (recovers, start, skew, errors, gaps, past) in plans {
                    let sources = [source("ci"), source("ci-peer")];
                    let world = World::new(start, skew);
                    for source in &sources {
                        world.register(source, BOUND);
                    }
                    // The second source's failure is armed across the first source's good read: a scripted
                    // failure waits for a read of its own source.
                    world.kernel.intake(&sources[1], COMMIT).unwrap();
                    world.intake.fail_next_read(&sources[1], errors[1].clone());
                    world.kernel.intake(&sources[0], COMMIT).unwrap();
                    world.intake.fail_next_read(&sources[0], errors[0].clone());
                    let failures = [0, 1].map(|nth| {
                        world.advance(gaps[nth]);
                        assert_eq!(
                            world.kernel.intake(&sources[nth], 2 * COMMIT),
                            Err(KernelError::SourceUnreadable)
                        );
                        Some(IntakeFailure::new(world.now(), errors[nth].clone()))
                    });
                    // The second kind is the first moved by 1 or 2 of the three, so the two kinds differ.
                    assert_ne!(errors[0].kind(), errors[1].kind(), "two kinds");
                    let times = failures.each_ref().map(|f| f.as_ref().unwrap().at());
                    assert!(times[0] < times[1], "two times");
                    let answers = |world: &World| {
                        let answers = sources.each_ref().map(|source| world.health(source));
                        answers.map(|answer| (answer.state, answer.last_failure))
                    };
                    let failing = failures
                        .clone()
                        .map(|failure| (HealthState::Unreadable, failure));
                    assert_eq!(answers(&world), failing);
                    world.set(start + BOUND + past);
                    let now = world.now().as_millis();
                    assert!(now - start > BOUND, "past both good checks' bound");
                    for failure in failures.iter().flatten() {
                        assert!(
                            now - failure.at().as_millis() <= BOUND,
                            "within both failures' bound"
                        );
                    }
                    assert_eq!(
                        answers(&world),
                        failing,
                        "a fresh failure is a sign of life"
                    );
                    // At the first failure's bound both still read unreadable; one millisecond later the first
                    // alone is stale, and each source keeps its own failure.
                    let deadline = times[0].as_millis() + BOUND;
                    world.set(deadline);
                    assert_eq!(answers(&world), failing, "at the first failure's bound");
                    world.set(deadline + 1);
                    let mut split = failing.clone();
                    split[0].0 = HealthState::Stale;
                    assert_eq!(
                        answers(&world),
                        split,
                        "past the first failure's bound alone"
                    );
                    world.kernel.intake(&sources[recovers], COMMIT).unwrap();
                    let mut expected = split;
                    expected[recovers] = (HealthState::Quiet, None);
                    assert_eq!(
                        answers(&world),
                        expected,
                        "the sibling's good read leaves this failure"
                    );
                    let kept = &sources[1 - recovers];
                    assert_eq!(world.cursor(kept).last_failure, failures[1 - recovers]);
                }
            });
        }

        #[test]
        fn staleness_is_each_sources_own() {
            run("staleness_is_each_sources_own", |stream| {
                // Two variants: the never-checked source takes the lower bound, or the higher.
                let plans: Vec<_> = [false, true]
                    .map(|swapped| {
                        let (start, skew) = clocks(stream);
                        let low = stream.between(3, 50_000);
                        let high = low + stream.between(1, 50_000);
                        let bounds = if swapped { [high, low] } else { [low, high] };
                        // The never-checked source is created `lag` after its scope and its sibling, and the
                        // sibling's good check comes `gap` after the start, later still.
                        let gap = stream.between(2, low - 1);
                        let lag = stream.between(1, gap - 1);
                        (start, skew, bounds, gap, lag, stream.keys("taken", 1, 4))
                    })
                    .into();
                for (start, skew, bounds, gap, lag, taken) in plans {
                    let (unchecked, checked) = (source("ci"), source("ci-peer"));
                    let world = World::new(start, skew);
                    world.register(&checked, bounds[1]);
                    world.advance(lag);
                    world.register(&unchecked, bounds[0]);
                    let created = world.cursor(&unchecked).created_at.as_millis();
                    assert_eq!(created, start + lag, "created at the store's time");
                    assert_ne!(created, world.cursor(&checked).created_at.as_millis());
                    world.advance(gap - lag);
                    world.push_keys(&checked, &taken);
                    world.kernel.intake(&checked, COMMIT).unwrap();
                    let alive = [
                        created,
                        world.cursor(&checked).checked_at.unwrap().as_millis(),
                    ];
                    assert_eq!(alive[1], start + gap, "the good check is the store's time");
                    assert_eq!(world.cursor(&unchecked).checked_at, None);
                    // A never-checked source ages from its creation. Each source is probed one millisecond before
                    // its own bound, at it and one past it; `lag < gap < low` keeps every probe after the good
                    // check. The store's clock moves forward alone, so the probes run in time order.
                    let mut probes: Vec<u64> = (0..2)
                        .flat_map(|nth| {
                            let bound = alive[nth] + bounds[nth];
                            [bound - 1, bound, bound + 1]
                        })
                        .collect();
                    probes.sort_unstable();
                    let calm = [HealthState::Quiet, HealthState::Busy];
                    for at in probes {
                        world.set(at);
                        for (nth, source) in [&unchecked, &checked].into_iter().enumerate() {
                            let stale = at - alive[nth] > bounds[nth];
                            let state = if stale { HealthState::Stale } else { calm[nth] };
                            let health = world.health(source);
                            assert_eq!(
                                health.state, state,
                                "{source:?} at {at}, alive at {}, bound {}",
                                alive[nth], bounds[nth]
                            );
                        }
                    }
                }
            });
        }

        #[test]
        fn second_chunk_with_a_peer_present() {
            run("second_chunk_with_a_peer_present", |stream| {
                let (start, skew) = clocks(stream);
                let count = stream.count(COMMIT + 1, COMMIT + 15);
                let mut keys = stream.keys("delivery", count, count);
                let shared = stream.count(0, count - 1);
                let peer_key = stream.keys("peer", 1, 1).remove(0);
                keys[shared] = format!("shared-{}", stream.draw());
                let payloads: Vec<Vec<u8>> = keys
                    .iter()
                    .map(|key| format!("{key}/{}", stream.draw()).into_bytes())
                    .collect();
                let max = stream.count(count + 1, 4 * COMMIT);
                // Every delivery names 0, 1 or 2 subjects by its index, every second one a correlation id and two
                // of every four a task, so each combination stands in the first chunk on every seed.
                let at = Timestamp::from_millis(start);
                let named: Vec<_> = (0..count)
                    .map(|nth| {
                        let mut draw = || u128::from(stream.draw());
                        let subjects: Vec<SubjectId> = (0..nth % 3)
                            .map(|_| SubjectId::mint(at, draw()).unwrap())
                            .collect();
                        let correlation = CorrelationId::mint(at, draw()).unwrap();
                        let task = TaskId::mint(at, draw()).unwrap();
                        let correlation = (nth % 2 == 0).then_some(correlation);
                        (subjects, correlation, (nth % 4 < 2).then_some(task))
                    })
                    .collect();
                // The peer's delivery under the shared key carries the first source's bytes in one leg, so the
                // source alone tells the two deliveries apart, and other bytes in the other, so a payload looked up
                // by the delivery key alone fails the first source's whole event.
                let peer_payloads = [
                    payloads[shared].clone(),
                    format!("peer/{}", stream.draw()).into_bytes(),
                ];
                assert_ne!(peer_payloads[0], peer_payloads[1]);
                let (ci, peer) = (source("ci"), source("ci-peer"));

                for peer_payload in &peer_payloads {
                    let world = World::new(start, skew);
                    world.register(&ci, BOUND);
                    world.register(&peer, BOUND);
                    world.push(&peer, arrival(&keys[shared], peer_payload));
                    let taken = world.kernel.intake(&peer, COMMIT).unwrap();
                    assert_eq!(taken.stored.len(), 1);
                    world.push(&peer, arrival(&peer_key, b"a further delivery"));
                    let peer_acked = world.acked(&peer);
                    let ends: Vec<Position> = keys
                        .iter()
                        .zip(&payloads)
                        .zip(&named)
                        .map(|((key, payload), (subjects, correlation, task))| {
                            let kind = EventKind::new("build").unwrap();
                            let key = DeliveryKey::new(key).unwrap();
                            let mut arrival =
                                Arrival::new(key, kind, subjects.clone(), payload.clone());
                            if let Some(correlation) = correlation {
                                arrival = arrival.with_correlation_id(*correlation);
                            }
                            if let Some(task) = task {
                                arrival = arrival.with_task(*task);
                            }
                            world.push(&ci, arrival)
                        })
                        .collect();
                    world.intake.forget_calls();
                    let outcome = world.kernel.intake(&ci, max).unwrap();
                    // Reads and acknowledgements alternate: each read of at most one chunk starts where the last
                    // acknowledgement ended, and each acknowledgement ends at a pushed position no more than the
                    // read's `max` past its start.
                    let calls = world.intake.calls();
                    let mut through = Position::START;
                    let prefixes: Vec<Position> =
                        [Position::START].into_iter().chain(ends.clone()).collect();
                    for pair in calls.chunks(2) {
                        let [
                            Call::Read { source, after, max },
                            Call::Ack {
                                source: acked,
                                through: end,
                            },
                        ] = pair
                        else {
                            panic!("a read, then its acknowledgement: {calls:?}");
                        };
                        assert_eq!((source, acked, *after), (&ci, &ci, through), "{calls:?}");
                        assert!(*max <= COMMIT, "a read of at most one chunk: {calls:?}");
                        let from = prefixes.iter().position(|at| at == after).unwrap();
                        let to = prefixes
                            .iter()
                            .position(|at| at == end)
                            .expect("a pushed position");
                        assert!(from <= to && to - from <= *max, "{calls:?}");
                        through = *end;
                    }
                    assert!(calls.len() >= 4, "two chunks at least: {calls:?}");
                    assert_eq!(
                        through,
                        *ends.last().unwrap(),
                        "acknowledged through the last delivery"
                    );
                    assert_eq!(
                        (outcome.stored.len(), outcome.duplicates),
                        (count, 0),
                        "every delivery, in two chunks"
                    );
                    assert_eq!(outcome.position, world.cursor(&ci).position);
                    assert_eq!(world.acked(&ci), outcome.position);
                    for (id, key) in outcome.stored.iter().zip(&keys) {
                        let delivery = DeliveryId::new(ci.clone(), DeliveryKey::new(key).unwrap());
                        assert_eq!(world.event(*id).delivery_id, delivery, "in delivery order");
                    }
                    let now = world.now();
                    let mut ids = Vec::new();
                    for ((key, payload), (subjects, correlation, task)) in
                        keys.iter().zip(&payloads).zip(&named)
                    {
                        // Each key's one event, matched by its delivery id.
                        let events = world.deliveries(&ci, key);
                        let [event] = &events[..] else {
                            panic!("one event under {key}: {events:?}");
                        };
                        let id = &event.id;
                        ids.push(*id);
                        let delivery = DeliveryId::new(ci.clone(), DeliveryKey::new(key).unwrap());
                        let kind = EventKind::new("build").unwrap();
                        let mut expected = Event::new(
                            *id,
                            delivery,
                            kind,
                            ContentHash::of(payload),
                            world.scope,
                            world.compartment,
                            now,
                        );
                        expected.subjects.clone_from(subjects);
                        expected.correlation_id = *correlation;
                        expected.task = *task;
                        expected.delivered_by = stamp();
                        assert_eq!(world.event(*id), expected, "the whole event");
                    }
                    let mut stored = outcome.stored.clone();
                    stored.sort_unstable();
                    ids.sort_unstable();
                    assert_eq!(stored, ids, "the outcome names each event once");
                    let both = [
                        world.deliveries(&ci, &keys[shared]),
                        world.deliveries(&peer, &keys[shared]),
                    ];
                    assert_eq!(
                        both.each_ref().map(|events| events.len()),
                        [1, 1],
                        "the shared key gives two events"
                    );
                    assert_eq!(
                        both.map(|events| events[0].payload_hash),
                        [&payloads[shared], peer_payload].map(|bytes| ContentHash::of(bytes)),
                        "each source's event under the shared key holds its own bytes"
                    );
                    assert_eq!(world.events().len(), count + 1);
                    assert_stamped(&world);
                    assert_eq!(
                        world.acked(&peer),
                        peer_acked,
                        "the peer's acknowledged position stays"
                    );
                    assert_eq!(world.cursor(&peer).position, peer_acked);
                }
            });
        }

        #[test]
        fn unregistered_source_and_empty_read_answer_as_today() {
            run(
                "unregistered_source_and_empty_read_answer_as_today",
                |stream| {
                    let (start, skew) = clocks(stream);
                    let max = stream.count(0, 2 * COMMIT);
                    let stray = stream.keys("stray", 1, 4);
                    let taken = stream.keys("taken", 1, 4);
                    let waiting = stream.keys("waiting", 1, 4);
                    let kind = KINDS[stream.count(0, 2)];
                    let error = port_error(stream, kind, 1);
                    let gap = stream.between(1, 30_000);
                    let (ci, unknown) = (source("ci"), source("ci-unregistered"));

                    let world = World::new(start, skew);
                    world.register(&ci, BOUND);
                    world.push_keys(&unknown, &stray);
                    let (state, commits) = (world.state(), world.commits());
                    let missing = KernelError::NotFound(Key::SourceCursor(unknown.clone()));
                    assert_eq!(world.kernel.intake(&unknown, max), Err(missing.clone()));
                    assert_eq!(world.kernel.intake_health(&unknown).err(), Some(missing));
                    assert_eq!((world.commits(), world.state()), (commits, state));
                    assert_eq!(
                        world.intake.calls(),
                        [],
                        "an unregistered source is never read"
                    );

                    let pushed = *world.push_keys(&ci, &taken).last().unwrap();
                    // Losing the first chunk's acknowledgement leaves the acknowledged position at `Position::START`
                    // until the empty read retries the acknowledgement.
                    let lost =
                        PortError::new(PortErrorKind::Unavailable, "the acknowledgement is lost");
                    world.intake.lose_next_ack(&ci, lost);
                    let unacknowledged = world.kernel.intake(&ci, COMMIT).map(sorted);
                    let expected = IntakeOutcome::new(world.ids(&ci, &taken), 0, pushed);
                    assert_eq!(unacknowledged, Ok(expected), "the taken ids at the cursor");
                    assert_eq!(world.intake.faults(), 1, "the acknowledgement was lost");
                    let calls = [read_of(&ci, Position::START), ack_of(&ci, pushed)];
                    assert_eq!(world.intake.calls(), calls);
                    let position = world.cursor(&ci).position;
                    assert_eq!(position, pushed, "the cursor moved");
                    assert_eq!(
                        world.events().len(),
                        taken.len(),
                        "the chunk's events stand"
                    );
                    assert_eq!(world.acked(&ci), Position::START);
                    let waiting_at = world.push_keys(&ci, &waiting);
                    world.fail(&ci, &error);
                    assert!(world.cursor(&ci).last_failure.is_some());
                    world.advance(gap);
                    world.intake.forget_calls();
                    let (events, commits) = (world.events(), world.commits());
                    let empty = world.kernel.intake(&ci, 0).unwrap();
                    assert_eq!(
                        empty,
                        IntakeOutcome::new(vec![], 0, position),
                        "no id, no duplicate, the stored position"
                    );
                    let read = Call::Read {
                        source: ci.clone(),
                        after: position,
                        max: 0,
                    };
                    let ack = Call::Ack {
                        source: ci.clone(),
                        through: position,
                    };
                    assert_eq!(world.intake.calls(), [read, ack]);
                    assert_eq!(world.commits(), commits + 1, "one commit");
                    let cursor = world.cursor(&ci);
                    assert_eq!(
                        (cursor.position, cursor.checked_at, cursor.last_failure),
                        (position, Some(world.now()), None)
                    );
                    assert_eq!(world.events(), events);
                    assert_eq!(
                        world.acked(&ci),
                        position,
                        "the empty read's acknowledgement stands in for the lost one"
                    );
                    // The source holds each waiting delivery behind the repaired position, in push order.
                    let arrivals = waiting.iter().map(|key| arrival(key, key.as_bytes()));
                    let retained =
                        Batch::new(position, waiting_at.into_iter().zip(arrivals).collect());
                    assert_eq!(
                        world.ports.intake().read(&ci, position, waiting.len() + 1),
                        Ok(retained.expect("positions that rise from the repair")),
                        "the repair keeps the waiting deliveries"
                    );
                },
            );
        }

        /// If the second chunk's commit stays contended, `intake` returns `Ok` with the first chunk's ids and end,
        /// and the next call returns `Contended` while the conflicts last.
        #[test]
        fn a_contended_commit_behind_a_committed_chunk() {
            run("a_contended_commit_behind_a_committed_chunk", |stream| {
                let (start, skew) = clocks(stream);
                let keys = stream.keys("contended", COMMIT + 1, 2 * COMMIT - 1);
                let ci = source("ci");

                let world = World::new(start, skew);
                world.register(&ci, BOUND);
                let ends = world.push_keys(&ci, &keys);
                let (chunk_end, last) = (ends[COMMIT - 1], *ends.last().unwrap());
                let store = world.hooked();
                let kernel = world.kernel_over(store.clone(), 4);
                let conflict = Err(CommitError::Conflict(Key::SourceCursor(ci.clone())));
                for _ in 0..PLANS {
                    store.before_commit(world.peer_put_of_cursor(&ci));
                }
                store.before_commit(|| {});
                let first = kernel.intake(&ci, 2 * COMMIT).map(sorted);
                let ahead = world.ids(&ci, &keys[..COMMIT]);
                assert_eq!(first, Ok(IntakeOutcome::new(ahead, 0, chunk_end)));
                let mut attempts = vec![Ok(())];
                attempts.extend(vec![conflict.clone(); PLANS]);
                assert_eq!(store.commit_attempts(), attempts);
                assert_eq!(store.ran().before_commit, PLANS + 1);
                let mut calls = vec![read_of(&ci, Position::START), ack_of(&ci, chunk_end)];
                calls.extend(vec![read_of(&ci, chunk_end); PLANS]);
                assert_eq!(world.intake.calls(), calls);
                let events = world.events();
                assert_eq!(events.len(), COMMIT);
                assert_eq!(world.positions(&ci), [chunk_end; 2]);

                world.intake.forget_calls();
                for _ in 0..PLANS {
                    store.before_commit(world.peer_put_of_cursor(&ci));
                }
                let again = kernel.intake(&ci, 2 * COMMIT);
                assert_eq!(again, Err(KernelError::Contended));
                attempts.extend(vec![conflict; PLANS]);
                assert_eq!(store.commit_attempts(), attempts);
                assert_eq!(store.ran().before_commit, 2 * PLANS + 1);
                let calls = world.intake.calls();
                assert_eq!(calls, vec![read_of(&ci, chunk_end); PLANS]);
                assert_eq!(world.events(), events);
                assert_eq!(world.positions(&ci), [chunk_end; 2]);

                world.intake.forget_calls();
                let rest = kernel.intake(&ci, 2 * COMMIT).map(sorted);
                let behind = world.ids(&ci, &keys[COMMIT..]);
                assert_eq!(rest, Ok(IntakeOutcome::new(behind, 0, last)));
                attempts.extend([Ok(()), Ok(())]);
                assert_eq!(store.commit_attempts(), attempts);
                assert_eq!(world.intake.calls(), drained(&ci, chunk_end, last));
                assert_eq!(world.positions(&ci), [last; 2]);
                let named = named(&[&first, &again, &rest]);
                assert_eq!(named, world.source_ids(&ci), "each id in one answer");
                assert_eq!(world.events().len(), keys.len());
            });
        }

        #[test]
        fn an_unavailable_store_behind_a_committed_chunk() {
            run("an_unavailable_store_behind_a_committed_chunk", |stream| {
                let (start, skew) = clocks(stream);
                let keys = stream.keys("unavailable", COMMIT + 1, 2 * COMMIT - 1);
                let ci = source("ci");

                let world = World::new(start, skew);
                world.register(&ci, BOUND);
                let ends = world.push_keys(&ci, &keys);
                let (chunk_end, last) = (ends[COMMIT - 1], *ends.last().unwrap());
                let store = world.hooked();
                store.records().kill_after(1);
                let kernel = world.kernel_over(store.clone(), 4);
                let first = kernel.intake(&ci, 2 * COMMIT).map(sorted);
                let ahead = world.ids(&ci, &keys[..COMMIT]);
                assert_eq!(first, Ok(IntakeOutcome::new(ahead, 0, chunk_end)));
                assert!(store.records().killed(), "the handle met the kill");
                let mut attempts = vec![Ok(()), Err(CommitError::Unavailable)];
                assert_eq!(store.commit_attempts(), attempts);
                let start_read = read_of(&ci, Position::START);
                let calls = [start_read, ack_of(&ci, chunk_end), read_of(&ci, chunk_end)];
                assert_eq!(world.intake.calls(), calls);
                let events = world.events();
                assert_eq!(events.len(), COMMIT);
                assert_eq!(world.positions(&ci), [chunk_end; 2]);

                world.intake.forget_calls();
                let again = kernel.intake(&ci, 2 * COMMIT);
                assert_eq!(again, Err(KernelError::Unavailable));
                attempts.push(Err(CommitError::Unavailable));
                assert_eq!(store.commit_attempts(), attempts);
                assert_eq!(world.intake.calls(), [read_of(&ci, chunk_end)]);
                assert_eq!(world.events(), events);
                assert_eq!(world.positions(&ci), [chunk_end; 2]);

                world.intake.forget_calls();
                let other = world.hooked();
                let rest = world.kernel_over(other.clone(), 5).intake(&ci, 2 * COMMIT);
                let rest = rest.map(sorted);
                let behind = world.ids(&ci, &keys[COMMIT..]);
                assert_eq!(rest, Ok(IntakeOutcome::new(behind, 0, last)));
                assert_eq!(other.commit_attempts(), [Ok(()), Ok(())]);
                assert_eq!(world.intake.calls(), drained(&ci, chunk_end, last));
                assert_eq!(world.positions(&ci), [last; 2]);
                let named = named(&[&first, &again, &rest]);
                assert_eq!(named, world.source_ids(&ci), "each id in one answer");
                assert_eq!(world.events().len(), keys.len());
            });
        }

        #[test]
        fn pending_events_recovers_a_chunk_whose_commit_reply_is_lost() {
            run(
                "pending_events_recovers_a_chunk_whose_commit_reply_is_lost",
                |stream| {
                    let (start, skew) = clocks(stream);
                    let keys = stream.keys("lost", COMMIT + 1, 2 * COMMIT - 1);
                    let ci = source("ci");
                    for prefix in [0, COMMIT] {
                        let world = World::new(start, skew);
                        world.register(&ci, BOUND);
                        let keys = &keys[COMMIT - prefix..];
                        let ends = world.push_keys(&ci, keys);
                        let last = *ends.last().unwrap();
                        let store = world.hooked();
                        store.lose_commit_reply_after(usize::from(prefix != 0));
                        let kernel = world.kernel_over(store.clone(), 4);
                        let answer = kernel.intake(&ci, 2 * COMMIT).map(sorted);
                        let mut calls = vec![read_of(&ci, Position::START)];
                        let mut replies = vec![];
                        let acked = if prefix == 0 {
                            assert_eq!(answer, Err(KernelError::Unavailable));
                            Position::START
                        } else {
                            let through = ends[prefix - 1];
                            let known = world.ids(&ci, &keys[..prefix]);
                            assert_eq!(answer, Ok(IntakeOutcome::new(known, 0, through)));
                            calls.extend([ack_of(&ci, through), read_of(&ci, through)]);
                            replies.push(Ok(()));
                            through
                        };
                        replies.push(Err(CommitError::Unavailable));
                        assert_eq!(store.commit_attempts(), replies);
                        assert_eq!(world.intake.calls(), calls);
                        assert_eq!(world.positions(&ci), [last, acked]);

                        let reader = world.kernel_over(world.no_scan(), 5);
                        let all = world.ids(&ci, keys);
                        assert_eq!(reader.pending_events(&ci), Ok(all.clone()));
                        world.intake.forget_calls();
                        assert_eq!(
                            reader.intake(&ci, COMMIT),
                            Ok(IntakeOutcome::new(vec![], 0, last))
                        );
                        assert_eq!(
                            world.intake.calls(),
                            [read_of(&ci, last), ack_of(&ci, last)]
                        );
                        assert_eq!(world.positions(&ci), [last; 2]);
                        assert_eq!(world.source_ids(&ci), all);
                    }
                },
            );
        }

        #[test]
        fn a_lost_ack_reply_preserves_the_outcome_and_repeats_the_ack() {
            run(
                "a_lost_ack_reply_preserves_the_outcome_and_repeats_the_ack",
                |stream| {
                    let (start, skew) = clocks(stream);
                    let keys = stream.keys("ack", 1, COMMIT - 1);
                    let error = port_error(stream, PortErrorKind::OutcomeUnknown, 1);
                    let ci = source("ci");
                    let world = World::new(start, skew);
                    world.register(&ci, BOUND);
                    let last = *world.push_keys(&ci, &keys).last().unwrap();
                    world.intake.lose_next_ack_reply(&ci, error);
                    let answer = world.kernel.intake(&ci, 2 * COMMIT).map(sorted);
                    let all = world.ids(&ci, &keys);
                    assert_eq!(answer, Ok(IntakeOutcome::new(all.clone(), 0, last)));
                    assert_eq!(world.intake.faults(), 1);
                    assert_eq!(
                        world.intake.calls(),
                        [read_of(&ci, Position::START), ack_of(&ci, last)]
                    );
                    assert_eq!(world.positions(&ci), [last; 2]);

                    world.intake.forget_calls();
                    assert_eq!(
                        world.kernel.intake(&ci, COMMIT),
                        Ok(IntakeOutcome::new(vec![], 0, last))
                    );
                    assert_eq!(
                        world.intake.calls(),
                        [read_of(&ci, last), ack_of(&ci, last)]
                    );
                    assert_eq!(world.source_ids(&ci), all);
                },
            );
        }

        #[test]
        fn an_id_out_of_range_behind_a_committed_chunk() {
            run("an_id_out_of_range_behind_a_committed_chunk", |stream| {
                let (start, skew) = clocks(stream);
                let keys = stream.keys("unminted", COMMIT + 1, 2 * COMMIT - 1);
                let ci = source("ci");

                let world = World::new(start, skew);
                world.register(&ci, BOUND);
                let ends = world.push_keys(&ci, &keys);
                let (chunk_end, last) = (ends[COMMIT - 1], *ends.last().unwrap());
                let store = world.hooked();
                let (kernel, worker) = world.worker_over(store.clone(), 4);
                let past = Timestamp::from_millis(1 << 48);
                assert_eq!(EventId::mint(past, 0), None, "no id holds this time");
                store.before_commit(move || worker.clock().set(past));
                let first = kernel.intake(&ci, 2 * COMMIT).map(sorted);
                let ahead = world.ids(&ci, &keys[..COMMIT]);
                assert_eq!(first, Ok(IntakeOutcome::new(ahead, 0, chunk_end)));
                assert_eq!(store.ran().before_commit, 1, "the clock moved");
                assert_eq!(store.commit_attempts(), [Ok(())]);
                let start_read = read_of(&ci, Position::START);
                let calls = [start_read, ack_of(&ci, chunk_end), read_of(&ci, chunk_end)];
                assert_eq!(world.intake.calls(), calls);
                let events = world.events();
                assert_eq!(events.len(), COMMIT);
                assert_eq!(world.positions(&ci), [chunk_end; 2]);

                world.intake.forget_calls();
                let again = kernel.intake(&ci, 2 * COMMIT);
                assert_eq!(again, Err(KernelError::OutOfRange));
                assert_eq!(store.commit_attempts(), [Ok(())]);
                assert_eq!(world.intake.calls(), [read_of(&ci, chunk_end)]);
                assert_eq!(world.events(), events);
                assert_eq!(world.positions(&ci), [chunk_end; 2]);

                world.intake.forget_calls();
                let other = world.hooked();
                let rest = world.kernel_over(other.clone(), 5).intake(&ci, 2 * COMMIT);
                let rest = rest.map(sorted);
                let behind = world.ids(&ci, &keys[COMMIT..]);
                assert_eq!(rest, Ok(IntakeOutcome::new(behind, 0, last)));
                assert_eq!(other.commit_attempts(), [Ok(()), Ok(())]);
                assert_eq!(world.intake.calls(), drained(&ci, chunk_end, last));
                assert_eq!(world.positions(&ci), [last; 2]);
                let named = named(&[&first, &again, &rest]);
                assert_eq!(named, world.source_ids(&ci), "each id in one answer");
                assert_eq!(world.events().len(), keys.len());
            });
        }

        /// If the second acknowledgement fails, `intake` returns `Ok` with both chunks' ids and the second chunk's
        /// end position.
        #[test]
        fn a_lost_acknowledgement_in_a_second_chunk_and_its_repair() {
            run(
                "a_lost_acknowledgement_in_a_second_chunk_and_its_repair",
                |stream| {
                    let (start, skew) = clocks(stream);
                    let keys = stream.keys("unacknowledged", COMMIT + 1, 2 * COMMIT);
                    let kind = KINDS[stream.count(0, 2)];
                    let error = port_error(stream, kind, 1);
                    let ci = source("ci");

                    let world = World::new(start, skew);
                    world.register(&ci, BOUND);
                    let ends = world.push_keys(&ci, &keys);
                    let (chunk_end, last) = (ends[COMMIT - 1], *ends.last().unwrap());
                    world.intake.lose_second_ack(&ci, error.clone());
                    let both = world.kernel.intake(&ci, 2 * COMMIT).map(sorted);
                    let all = world.ids(&ci, &keys);
                    assert_eq!(both, Ok(IntakeOutcome::new(all, 0, last)));
                    assert_eq!(
                        world.intake.faults(),
                        1,
                        "the second acknowledgement failed"
                    );
                    let calls = [
                        read_of(&ci, Position::START),
                        ack_of(&ci, chunk_end),
                        read_of(&ci, chunk_end),
                        ack_of(&ci, last),
                    ];
                    assert_eq!(world.intake.calls(), calls);
                    assert_eq!(world.positions(&ci), [last, chunk_end]);
                    let events = world.events();
                    assert_eq!(events.len(), keys.len());

                    world.intake.forget_calls();
                    world.intake.lose_next_ack(&ci, error);
                    let commits = world.commits();
                    let again = world.kernel.intake(&ci, 2 * COMMIT);
                    assert_eq!(again, Err(KernelError::Unavailable));
                    assert_eq!(world.intake.faults(), 2, "the acknowledgement failed again");
                    assert_eq!(world.commits(), commits + 1, "the empty chunk commits");
                    assert_eq!(
                        world.intake.calls(),
                        [read_of(&ci, last), ack_of(&ci, last)]
                    );
                    assert_eq!(world.events(), events);
                    assert_eq!(world.positions(&ci), [last, chunk_end]);

                    world.intake.forget_calls();
                    let repaired = world.kernel.intake(&ci, 2 * COMMIT);
                    assert_eq!(repaired, Ok(IntakeOutcome::new(vec![], 0, last)));
                    assert_eq!(
                        world.intake.calls(),
                        [read_of(&ci, last), ack_of(&ci, last)]
                    );
                    assert_eq!(world.positions(&ci), [last; 2]);
                    assert_eq!(world.events(), events);
                    let named = named(&[&both, &again, &repaired]);
                    assert_eq!(named, world.source_ids(&ci), "each id in one answer");
                },
            );
        }

        /// If the second chunk meets an arrival past the body bound, `intake` returns `Ok` with the first chunk's
        /// thirty ids.
        #[test]
        fn thirty_arrivals_ahead_of_a_refused_one() {
            run("thirty_arrivals_ahead_of_a_refused_one", |stream| {
                let (start, skew) = clocks(stream);
                let keys = stream.keys("ahead", COMMIT, COMMIT);
                let refused = stream.keys("refused", 1, 1).remove(0);
                let gap = stream.between(1, 30_000);
                let ci = source("ci");

                let world = World::new(start, skew);
                world.register(&ci, BOUND);
                let ends = world.push_keys(&ci, &keys);
                let chunk_end = ends[COMMIT - 1];
                let at = Timestamp::from_millis(start);
                let count = MAX_BODY_LEN / 16 + 1;
                let draws = 0..u128::try_from(count).unwrap();
                let subjects = draws
                    .map(|draw| SubjectId::mint(at, draw).unwrap())
                    .collect();
                let kind = EventKind::new("build").unwrap();
                let key = DeliveryKey::new(&refused).unwrap();
                world.push(&ci, Arrival::new(key, kind, subjects, b"refused".to_vec()));
                let commits = world.commits();
                let first = world.kernel.intake(&ci, 2 * COMMIT).map(sorted);
                let ahead = world.ids(&ci, &keys);
                assert_eq!(first, Ok(IntakeOutcome::new(ahead, 0, chunk_end)));
                assert_eq!(world.commits(), commits + 2, "the chunk and the refusal");
                let start_read = read_of(&ci, Position::START);
                let calls = [start_read, ack_of(&ci, chunk_end), read_of(&ci, chunk_end)];
                assert_eq!(world.intake.calls(), calls);
                assert_eq!(world.acked(&ci), chunk_end);
                let events = world.events();
                assert_eq!(events.len(), COMMIT);
                let cursor = world.cursor(&ci);
                let at = world.now();
                let stands = (
                    cursor.position,
                    cursor.checked_at,
                    cursor.last_failure.clone(),
                );
                assert_eq!(stands, (chunk_end, Some(at), Some(refusal(at))));

                world.advance(gap);
                world.intake.forget_calls();
                let again = world.kernel.intake(&ci, 2 * COMMIT);
                assert_eq!(again, Err(KernelError::TooLarge));
                assert_eq!(world.commits(), commits + 3, "the refusal stored again");
                assert_eq!(world.events(), events);
                assert_eq!(world.acked(&ci), chunk_end);
                assert_eq!(world.intake.calls(), [read_of(&ci, chunk_end)]);
                let mut renewed = cursor;
                renewed.last_failure = Some(refusal(world.now()));
                assert_eq!(
                    world.cursor(&ci),
                    renewed,
                    "the refusal at the later store time"
                );
                let named = named(&[&first, &again]);
                assert_eq!(named, world.source_ids(&ci), "each id in one answer");
            });
        }

        #[test]
        fn a_prefix_ahead_of_a_refused_arrival() {
            run("a_prefix_ahead_of_a_refused_arrival", |stream| {
                let (start, skew) = clocks(stream);
                let k = stream.count(1, COMMIT - 1);
                let keys = stream.keys("ahead", k, k);
                let dup = stream.count(0, k - 1);
                let refused = stream.keys("refused", 1, 1).remove(0);
                let behind = stream.keys("behind", 1, COMMIT);
                let gap = stream.between(1, 30_000);
                let ci = source("ci");

                let world = World::new(start, skew);
                world.register(&ci, BOUND);
                let held = &keys[dup..=dup];
                let start_end = *world.push_keys(&ci, held).last().unwrap();
                let earlier = world.kernel.intake(&ci, 1);
                let ids = world.ids(&ci, held);
                assert_eq!(earlier, Ok(IntakeOutcome::new(ids, 0, start_end)));
                let mut kth = start_end;
                for (nth, key) in keys.iter().enumerate() {
                    let ahead = if nth == dup {
                        oversized(key, world.now())
                    } else {
                        arrival(key, key.as_bytes())
                    };
                    kth = world.push(&ci, ahead);
                }
                let head = oversized(&refused, world.now());
                let head_at = world.push(&ci, head.clone());
                let behind_at = world.push_keys(&ci, &behind);
                let waiting = behind.iter().map(|key| arrival(key, key.as_bytes()));
                let mut suffix = vec![(head_at, head)];
                suffix.extend(behind_at.into_iter().zip(waiting));
                let suffix = Batch::new(kth, suffix).expect("positions that rise from the prefix");
                let retained = || world.ports.intake().read(&ci, kth, behind.len() + 2);
                world.intake.forget_calls();
                let mut cursor = world.cursor(&ci);
                let commits = world.commits();
                let first = world.kernel.intake(&ci, 2 * COMMIT).map(sorted);
                let narrowed = read_at(&ci, start_end, k);
                let wide = read_of(&ci, start_end);
                let calls = [wide, narrowed, ack_of(&ci, kth), read_of(&ci, kth)];
                assert_eq!(world.intake.calls(), calls, "the width of each read");
                let mut new = keys.clone();
                new.remove(dup);
                let taken = IntakeOutcome::new(world.ids(&ci, &new), 1, kth);
                assert_eq!(first, Ok(taken), "the new ids and the duplicate");
                assert_eq!(world.commits(), commits + 2, "the prefix and the refusal");
                cursor.position = kth;
                cursor.checked_at = Some(world.now());
                cursor.last_failure = Some(refusal(world.now()));
                assert_eq!(world.cursor(&ci), cursor, "the good check and the refusal");
                assert_eq!(world.deliveries(&ci, &keys[dup]).len(), 1);
                assert_eq!(world.acked(&ci), kth);
                assert_eq!(
                    retained(),
                    Ok(suffix.clone()),
                    "the source holds the refused delivery and each one behind it"
                );
                assert_stamped(&world);
                let events = world.events();

                world.advance(gap);
                world.intake.forget_calls();
                let again = world.kernel.intake(&ci, 2 * COMMIT);
                assert_eq!(again, Err(KernelError::TooLarge));
                assert_eq!(world.commits(), commits + 3, "the refusal stored again");
                cursor.last_failure = Some(refusal(world.now()));
                assert_eq!(
                    world.cursor(&ci),
                    cursor,
                    "the refusal at the later store time"
                );
                assert_eq!(world.intake.calls(), [read_of(&ci, kth)]);
                assert_eq!(world.events(), events, "no event more");
                assert_eq!(world.acked(&ci), kth);
                assert_eq!(
                    retained(),
                    Ok(suffix),
                    "a second refusal leaves the same deliveries waiting"
                );
                let named = named(&[&earlier, &first, &again]);
                assert_eq!(named, world.source_ids(&ci), "each id in one answer");
            });
        }

        #[test]
        fn a_refusal_stands_behind_a_read_of_0_alone() {
            run("a_refusal_stands_behind_a_read_of_0_alone", |stream| {
                let (start, skew) = clocks(stream);
                let keys = stream.keys("waiting", 1, COMMIT);
                let gap = stream.between(1, 30_000);
                let other = port_error(stream, PortErrorKind::Refused, 1);
                let ci = source("ci");

                let world = World::new(start, skew);
                world.register(&ci, BOUND);
                let last = *world.push_keys(&ci, &keys).last().unwrap();
                world.fail(&ci, &other);
                let stored = Some(IntakeFailure::new(world.now(), other.clone()));
                let held = world.cursor(&ci).last_failure;
                assert_eq!(held, stored, "the failure of another detail");
                let none = IntakeOutcome::new(vec![], 0, Position::START);
                assert_eq!(world.kernel.intake(&ci, 0), Ok(none.clone()));
                let cleared = world.cursor(&ci).last_failure;
                assert_eq!(cleared, None, "a read of 0 clears another detail");
                let refused = refusal(world.now()).reason().clone();
                let beyond = Position::new(u64::MAX).unwrap();
                let past = world.ports.intake().read(&ci, beyond, 1).unwrap_err();
                assert_eq!(past.kind(), PortErrorKind::Refused, "a read after u64::MAX");
                assert_ne!(past.detail(), refused.detail(), "the intake's own detail");
                let unavailable = PortError::new(PortErrorKind::Unavailable, refused.detail());
                world.fail(&ci, &unavailable);
                let stored = Some(IntakeFailure::new(world.now(), unavailable));
                let held = world.cursor(&ci).last_failure;
                assert_eq!(held, stored, "the failure of the text under another kind");
                assert_eq!(world.kernel.intake(&ci, 0), Ok(none));
                let cleared = world.cursor(&ci).last_failure;
                assert_eq!(
                    cleared, None,
                    "a read of 0 clears the text under another kind"
                );
                world.fail(&ci, &refused);
                let failed = world.cursor(&ci);
                assert_eq!(failed.last_failure, Some(refusal(world.now())));
                world.advance(gap);
                let empty = world.kernel.intake(&ci, 0);
                assert_eq!(empty, Ok(IntakeOutcome::new(vec![], 0, Position::START)));
                let mut kept = failed;
                kept.checked_at = Some(world.now());
                assert_eq!(world.cursor(&ci), kept, "a read of 0 keeps the failure");
                assert_eq!(world.health(&ci).state, HealthState::Unreadable);
                let taken = world.kernel.intake(&ci, keys.len()).map(sorted);
                let all = IntakeOutcome::new(world.ids(&ci, &keys), 0, last);
                assert_eq!(taken, Ok(all));
                let cleared = world.cursor(&ci).last_failure;
                assert_eq!(cleared, None, "a read of one or more clears the failure");
                assert_eq!(world.health(&ci).state, HealthState::Busy);
                world.fail(&ci, &refused);
                let held = world.cursor(&ci).last_failure;
                assert_eq!(held, Some(refusal(world.now())), "the failure stored again");
                let drained = IntakeOutcome::new(vec![], 0, last);
                assert_eq!(world.kernel.intake(&ci, 1), Ok(drained));
                let cleared = world.cursor(&ci).last_failure;
                assert_eq!(cleared, None, "an empty read of one clears the failure");
            });
        }

        #[test]
        fn a_failed_read_cannot_clear_an_observed_head_refusal() {
            run(
                "a_failed_read_cannot_clear_an_observed_head_refusal",
                |stream| {
                    let (start, skew) = clocks(stream);
                    let world = World::new(start, skew);
                    let ci = source("ci");
                    world.register(&ci, BOUND);
                    world.push(&ci, oversized("refused", world.now()));
                    assert_eq!(world.kernel.intake(&ci, 1), Err(KernelError::TooLarge));
                    let error = port_error(stream, PortErrorKind::Unavailable, 1);

                    for width in [0, 1] {
                        world.advance(1);
                        let failed_at = world.now();
                        world.intake.fail_next_read(&ci, error.clone());
                        world.intake.forget_calls();
                        assert_eq!(
                            world.kernel.intake(&ci, width),
                            Err(KernelError::SourceUnreadable)
                        );
                        assert_eq!(world.intake.calls(), [read_at(&ci, Position::START, width)]);
                        world.advance(1);
                        let empty = IntakeOutcome::new(vec![], 0, Position::START);
                        assert_eq!(world.kernel.intake(&ci, 0), Ok(empty));
                        let health = world.health(&ci);
                        assert_eq!(health.checked_at, Some(world.now()));
                        assert_eq!(
                            health.state,
                            HealthState::Unreadable,
                            "failed width {width}"
                        );
                        assert_eq!(health.last_failure, Some(refusal(failed_at)));
                    }
                },
            );
        }

        #[test]
        fn repeats_ahead_of_a_refused_arrival() {
            run("repeats_ahead_of_a_refused_arrival", |stream| {
                let (start, skew) = clocks(stream);
                let keys = stream.keys("repeat", 2, 2);
                let refused = stream.keys("refused", 2, 2);
                let (ci, cd) = (source("ci"), source("cd"));

                let world = World::new(start, skew);
                world.register(&ci, BOUND);
                world.register(&cd, BOUND);
                world.push_keys(&ci, &keys[..1]);
                let twice = world.push_keys(&ci, &keys[..1])[0];
                world.push(&ci, oversized(&refused[0], world.now()));
                let held = world.push_keys(&cd, &keys[1..])[0];
                let earlier = world.kernel.intake(&cd, 1);
                let ids = world.ids(&cd, &keys[1..]);
                assert_eq!(earlier, Ok(IntakeOutcome::new(ids, 0, held)));
                let again = world.push(&cd, oversized(&keys[1], world.now()));
                world.push(&cd, oversized(&refused[1], world.now()));
                let at = world.now();

                let mut cursor = world.cursor(&ci);
                let commits = world.commits();
                world.intake.forget_calls();
                let first = world.kernel.intake(&ci, 2 * COMMIT);
                let narrow = read_at(&ci, Position::START, 2);
                let start_read = read_of(&ci, Position::START);
                let calls = [start_read, narrow, ack_of(&ci, twice), read_of(&ci, twice)];
                assert_eq!(world.intake.calls(), calls, "the width counts the repeat");
                let ids = world.ids(&ci, &keys[..1]);
                assert_eq!(
                    first,
                    Ok(IntakeOutcome::new(ids, 1, twice)),
                    "one event, one repeat"
                );
                assert_eq!(world.commits(), commits + 2, "the prefix and the refusal");
                (cursor.position, cursor.checked_at) = (twice, Some(at));
                cursor.last_failure = Some(refusal(at));
                assert_eq!(world.cursor(&ci), cursor, "the refusal behind the repeat");
                assert_eq!(world.acked(&ci), twice);
                assert_stamped(&world);

                let mut cursor = world.cursor(&cd);
                let commits = world.commits();
                world.intake.forget_calls();
                let second = world.kernel.intake(&cd, 2 * COMMIT);
                let narrow = read_at(&cd, held, 1);
                let calls = [
                    read_of(&cd, held),
                    narrow,
                    ack_of(&cd, again),
                    read_of(&cd, again),
                ];
                assert_eq!(
                    world.intake.calls(),
                    calls,
                    "the width counts the duplicate"
                );
                let duplicate = IntakeOutcome::new(vec![], 1, again);
                assert_eq!(second, Ok(duplicate), "the duplicate alone");
                assert_eq!(world.commits(), commits + 2, "the prefix and the refusal");
                (cursor.position, cursor.checked_at) = (again, Some(at));
                cursor.last_failure = Some(refusal(at));
                assert_eq!(
                    world.cursor(&cd),
                    cursor,
                    "the refusal behind the duplicate"
                );
                assert_eq!(world.deliveries(&cd, &keys[1]).len(), 1);
                assert_eq!(world.acked(&cd), again);
                let named = named(&[&earlier, &first, &second]);
                let mut all = [world.source_ids(&ci), world.source_ids(&cd)].concat();
                all.sort_unstable();
                assert_eq!(named, all, "each id in one answer");
            });
        }

        #[test]
        fn a_read_past_its_bound_ahead_of_a_refused_arrival() {
            run(
                "a_read_past_its_bound_ahead_of_a_refused_arrival",
                |stream| {
                    let (start, skew) = clocks(stream);
                    let keys = stream.keys("ahead", 1, COMMIT - 1);
                    let refused = stream.keys("refused", 1, 1).remove(0);
                    let fitting = stream.keys("fitting", 2, COMMIT);
                    let (ci, cd, ce) = (source("ci"), source("cd"), source("ce"));

                    let world = World::new(start, skew);
                    for source in [&ci, &cd, &ce] {
                        world.register(source, BOUND);
                    }
                    world.push_keys(&ci, &keys);
                    world.push(&ci, oversized(&refused, world.now()));
                    world.push_keys(&cd, &fitting);
                    world.push_keys(&ce, &fitting);
                    world.fail(&ce, refusal(world.now()).reason());
                    world.intake.ignore_max();
                    let legs = || {
                        [
                            (
                                &ci,
                                2 * COMMIT,
                                vec![read_of(&ci, Position::START)],
                                keys.len(),
                            ),
                            (&cd, 1, vec![], 1),
                            (&ce, 0, vec![], 0),
                        ]
                    };
                    for (source, max, mut calls, width) in legs() {
                        world.intake.forget_calls();
                        let (cursor, commits) = (world.cursor(source), world.commits());
                        let got = world.kernel.intake(source, max);
                        assert_eq!(got, Err(KernelError::Unavailable), "a read past its bound");
                        calls.push(read_at(source, Position::START, width));
                        assert_eq!(world.intake.calls(), calls, "no read after the long one");
                        assert_eq!(world.commits(), commits, "no commit");
                        assert_eq!(world.cursor(source), cursor, "the cursor as it stood");
                        assert_eq!(world.acked(source), Position::START);
                    }
                    assert!(world.events().is_empty(), "no event");
                    let kept = world.cursor(&ce).last_failure;
                    assert_eq!(kept, Some(refusal(world.now())), "the refusal stands");
                    let put = |key: &String| {
                        let hash = ContentHash::of(key.as_bytes());
                        world.blob(world.compartment, &hash).is_some()
                    };
                    assert!(!fitting.iter().any(put), "no payload put");
                    let wide = keys.iter().chain([&refused]);
                    let wide: Vec<DeliveryId> = wide
                        .map(|key| DeliveryId::new(ci.clone(), DeliveryKey::new(key).unwrap()))
                        .collect();
                    for (draw, (source, max, mut calls, width)) in (4..).zip(legs()) {
                        let narrowed = !calls.is_empty();
                        let wide = if narrowed { &wide[..] } else { &[][..] };
                        let store = world.hooked();
                        let armed = store.clone();
                        let arm = move || armed.before_read(|| {});
                        if narrowed {
                            let key = Key::SourceCursor(source.clone());
                            store.before_get(key.clone(), || {});
                            store.before_get(key, arm);
                        } else {
                            arm();
                        }
                        let (kernel, blobs) = world.counted_over(store.clone(), draw);
                        let cursor = world.cursor(source);
                        world.intake.forget_calls();
                        let got = kernel.intake(source, max);
                        assert_eq!(got, Err(KernelError::Unavailable), "a read past its bound");
                        calls.push(read_at(source, Position::START, width));
                        assert_eq!(world.intake.calls(), calls, "no read after the long one");
                        assert_eq!(
                            store.ran().before_get,
                            2 * usize::from(narrowed),
                            "the narrowed plan's read of the cursor queued the read hook"
                        );
                        assert_eq!(
                            store.ran().before_read,
                            0,
                            "no indexed read behind the long read"
                        );
                        assert_eq!(
                            store.lookups(),
                            wide,
                            "the wide plan's lookups alone, none behind the long read"
                        );
                        assert_eq!(
                            blobs.calls(),
                            wide.len(),
                            "the wide plan's payload puts alone, none behind the long read"
                        );
                        assert_eq!(store.commit_attempts(), [], "no commit attempt");
                        assert_eq!(world.cursor(source), cursor, "the cursor as it stood");
                        assert_eq!(world.acked(source), Position::START);
                    }
                    assert!(world.events().is_empty(), "no event");
                    assert!(!fitting.iter().any(put), "no payload put");
                },
            );
        }

        #[test]
        fn a_read_that_ends_behind_the_cursor() {
            run("a_read_that_ends_behind_the_cursor", |stream| {
                let (start, skew) = clocks(stream);
                let keys = stream.keys("stored", 2, 2);
                let stale = stream.keys("stale", 2, 2);
                let (ci, cd) = (source("ci"), source("cd"));

                let world = World::new(start, skew);
                world.register(&ci, BOUND);
                world.register(&cd, BOUND);
                world.push_keys(&ci, &keys);
                world.push_keys(&cd, &keys[..1]);
                let taken = world.kernel.intake(&ci, COMMIT);
                assert!(taken.is_ok(), "the stored arrivals of ci: {taken:?}");
                let taken = world.kernel.intake(&cd, COMMIT);
                assert!(taken.is_ok(), "the stored arrival of cd: {taken:?}");
                let first = Position::new(1).unwrap();
                let one = |key: &String| {
                    let arrivals = vec![(first, oversized(key, world.now()))];
                    Batch::new(Position::START, arrivals).unwrap()
                };
                let empty = || Batch::new(Position::START, vec![]).unwrap();
                let legs = [
                    (&ci, one(&stale[0]), COMMIT),
                    (&cd, one(&stale[1]), COMMIT),
                    (&ci, empty(), COMMIT),
                    (&cd, empty(), 0),
                ];
                for (draw, (source, batch, max)) in (4..).zip(legs) {
                    let (end, arrivals) = (batch.position(), batch.arrivals().len());
                    world.intake.reply_next_read(batch.clone());
                    let (cursor, commits) = (world.cursor(source), world.commits());
                    assert!(
                        end < cursor.position || (end == cursor.position && arrivals > 0),
                        "the reply ends behind the cursor, or at it with an arrival"
                    );
                    let (acked, events) = (world.acked(source), world.events());
                    world.intake.forget_calls();
                    let got = world.kernel.intake(source, max);
                    assert_eq!(
                        got,
                        Err(KernelError::Unavailable),
                        "a read of {arrivals} behind the cursor, asked for {max}"
                    );
                    let read = [read_at(source, cursor.position, max)];
                    assert_eq!(world.intake.calls(), read);
                    assert_eq!(world.commits(), commits, "no commit");
                    assert_eq!(world.cursor(source), cursor, "the cursor as it stood");
                    assert_eq!(world.acked(source), acked);
                    assert_eq!(world.events(), events, "no event more");

                    let store = world.hooked();
                    store.before_read(|| {});
                    let (kernel, blobs) = world.counted_over(store.clone(), draw);
                    world.intake.reply_next_read(batch);
                    world.intake.forget_calls();
                    let got = kernel.intake(source, max);
                    assert_eq!(
                        got,
                        Err(KernelError::Unavailable),
                        "the same reply through the hooked store"
                    );
                    assert_eq!(world.intake.calls(), read);
                    assert_eq!(store.ran().before_read, 0, "no indexed read");
                    assert_eq!(store.lookups(), [], "no delivery lookup");
                    assert_eq!(blobs.calls(), 0, "no payload put");
                    assert_eq!(store.commit_attempts(), [], "no commit attempt");
                    assert_eq!(world.cursor(source), cursor, "the cursor as it stood");
                    assert_eq!(world.acked(source), acked);
                    assert_eq!(world.events(), events, "no event more");
                }
                let payload = ContentHash::of(b"oversized");
                let put = world.blob(world.compartment, &payload);
                assert_eq!(put, None, "no payload put");
            });
        }

        #[test]
        fn a_check_of_0_inside_the_refusal_commit() {
            run("a_check_of_0_inside_the_refusal_commit", |stream| {
                let (start, skew) = clocks(stream);
                let refused = stream.keys("refused", 3, 3);
                let gap = stream.between(1, 30_000);
                let error = port_error(stream, PortErrorKind::Unavailable, 1);
                let (ci, cd, ce) = (source("ci"), source("cd"), source("ce"));

                let world = World::new(start, skew);
                for (source, key) in [(&cd, &refused[0]), (&ci, &refused[1]), (&ce, &refused[2])] {
                    world.register(source, BOUND);
                    world.push(source, oversized(key, world.now()));
                }
                let store = world.hooked();
                let kernel = world.kernel_over(store.clone(), 4);
                let legs = [
                    (5, &cd, 0, None),
                    (6, &ci, gap, None),
                    (7, &ce, gap, Some(&error)),
                ];
                for (draw, source, gap, fails) in legs {
                    let peer = world.kernel_over(world.no_scan(), draw);
                    let (clock, intake) =
                        (world.ports.record_store().worker(), world.intake.clone());
                    let checked = Arc::new(Mutex::new(None));
                    let (answer, at, fault) = (checked.clone(), source.clone(), fails.cloned());
                    store.before_commit(move || {
                        clock.advance(gap);
                        *lock(&answer) = Some(peer.intake(&at, 0));
                        if let Some(error) = fault {
                            intake.fail_next_read(&at, error);
                        }
                    });
                    let mut cursor = world.cursor(source);
                    let attempts = store.commit_attempts().len();
                    world.intake.forget_calls();
                    let got = kernel.intake(source, COMMIT);
                    let none = IntakeOutcome::new(vec![], 0, Position::START);
                    assert_eq!(lock(&checked).take(), Some(Ok(none)), "the peer's check");
                    let conflict = Err(CommitError::Conflict(Key::SourceCursor(source.clone())));
                    let tried = store.commit_attempts().split_off(attempts);
                    assert_eq!(tried, [conflict, Ok(())], "the refusal planned again");
                    let start_read = read_of(source, Position::START);
                    let check = read_at(source, Position::START, 0);
                    let acked = ack_of(source, Position::START);
                    let again = read_at(source, Position::START, 1);
                    let calls = [start_read, check, acked, again];
                    assert_eq!(world.intake.calls(), calls, "the head read again alone");
                    cursor.checked_at = Some(world.now());
                    cursor.last_failure = Some(match fails {
                        None => refusal(world.now()),
                        Some(error) => IntakeFailure::new(world.now(), error.clone()),
                    });
                    let answer = match fails {
                        None => KernelError::TooLarge,
                        Some(_) => KernelError::SourceUnreadable,
                    };
                    assert_eq!(got, Err(answer), "the refused head or the failed read");
                    assert_eq!(world.cursor(source), cursor, "the check and the failure");
                    let health = world.health(source);
                    let read = (health.state, health.last_failure);
                    let stored = (HealthState::Unreadable, cursor.last_failure);
                    assert_eq!(read, stored, "the failure reads Unreadable");
                }
                assert_eq!(store.ran().before_commit, 3);
            });
        }

        #[test]
        fn a_peer_takes_the_head_before_the_refusal_commits() {
            run(
                "a_peer_takes_the_head_before_the_refusal_commits",
                |stream| {
                    let skew = stream.between(1 << 22, 1 << 30);
                    let ci = source("ci");

                    for named in [false, true] {
                        let world = World::new(WIDER - 1, skew);
                        world.register(&ci, BOUND);
                        let before = world.now();
                        let mut head = at_limit(&world, &ci, "head-", before);
                        if named {
                            head = head.with_task(TaskId::mint(before, 9).unwrap());
                        }
                        let wider = Timestamp::from_millis(WIDER);
                        assert!(!fits(&world, &ci, &head, wider), "the head passes at WIDER");
                        let head_key = head.key().clone();
                        let end = world.push(&ci, head);
                        let store = world.hooked();
                        let kernel = world.kernel_over(store.clone(), 4);
                        let peer = world.kernel_over(world.no_scan(), 5);
                        let clock = world.ports.record_store().worker();
                        let taken = Arc::new(Mutex::new(None));
                        let (answer, at) = (taken.clone(), ci.clone());
                        store.after_read(move || {
                            *lock(&answer) = Some(peer.intake(&at, 1));
                            clock.set(wider);
                        });
                        world.intake.forget_calls();
                        let got = kernel.intake(&ci, COMMIT);
                        assert_eq!(store.ran().after_read, 1, "the peer ran in the lookup");
                        assert_eq!(world.now(), wider, "the clock crossed to WIDER");
                        let ids = world.source_ids(&ci);
                        let peer_took = Some(Ok(IntakeOutcome::new(ids.clone(), 0, end)));
                        assert_eq!(lock(&taken).take(), peer_took, "the peer takes the head");
                        assert_eq!(
                            world.keyed(&ids),
                            world.pushed(&ci, &[&head_key]),
                            "the peer's id stands under the pushed key"
                        );
                        assert_eq!(world.event(ids[0]).created_at, before);
                        assert_eq!(
                            world.event(ids[0]).delivered_by,
                            stamp(),
                            "the peer's row names the connection intake"
                        );
                        let past = IntakeOutcome::new(vec![], 0, end);
                        assert_eq!(got, Ok(past), "the call reads past the head");
                        let conflict = Err(CommitError::Conflict(Key::SourceCursor(ci.clone())));
                        assert_eq!(store.commit_attempts(), [conflict, Ok(())]);
                        let (start_read, one) =
                            (read_of(&ci, Position::START), read_at(&ci, end, 1));
                        let peer_read = read_at(&ci, Position::START, 1);
                        let calls = [
                            start_read,
                            peer_read,
                            ack_of(&ci, end),
                            one,
                            ack_of(&ci, end),
                        ];
                        assert_eq!(
                            world.intake.calls(),
                            calls,
                            "the refusal's plan read again alone"
                        );
                        let cursor = world.cursor(&ci);
                        let stands = (cursor.position, cursor.checked_at, cursor.last_failure);
                        assert_eq!(stands, (end, Some(wider), None), "no refusal stored");
                        let health = world.health(&ci);
                        let read = (health.state, health.position, health.last_failure);
                        assert_eq!(read, (HealthState::Busy, end, None));
                    }
                },
            );
        }

        #[test]
        fn a_narrowed_read_and_the_store_clock() {
            run("a_narrowed_read_and_the_store_clock", |stream| {
                let skew = stream.between(1 << 22, 1 << 30);
                let keys = stream.keys("small", 1, 1);
                let refused = stream.keys("refused", 2, 2);
                let ci = source("ci");
                let wider = Timestamp::from_millis(WIDER);

                let world = World::new(WIDER - 1, skew);
                world.register(&ci, BOUND);
                let before = world.now();
                let ahead = at_limit(&world, &ci, "ahead-", before);
                assert!(
                    !fits(&world, &ci, &ahead, wider),
                    "the arrival ahead passes at WIDER"
                );
                let ahead_key = ahead.key().clone();
                let ahead_end = world.push(&ci, ahead);
                world.push(&ci, oversized(&refused[0], before));
                let store = world.hooked();
                let kernel = world.kernel_over(store.clone(), 4);
                let clock = world.ports.record_store().worker();
                let key = Key::SourceCursor(ci.clone());
                store.before_get(key.clone(), || {});
                store.before_get(key, move || clock.set(wider));
                let mut cursor = world.cursor(&ci);
                world.intake.forget_calls();
                let got = kernel.intake(&ci, COMMIT);
                assert_eq!(
                    store.ran().before_get,
                    2,
                    "the clock moved between the plans"
                );
                let ids = world.source_ids(&ci);
                assert_eq!(got, Ok(IntakeOutcome::new(ids.clone(), 0, ahead_end)));
                assert_eq!(
                    world.keyed(&ids),
                    world.pushed(&ci, &[&ahead_key]),
                    "the returned id stands under the pushed key"
                );
                assert_eq!(
                    world.event(ids[0]).created_at,
                    before,
                    "dated by the wide plan"
                );
                let narrowed = read_at(&ci, Position::START, 1);
                let behind = read_at(&ci, ahead_end, COMMIT - 1);
                let calls = [
                    read_of(&ci, Position::START),
                    narrowed,
                    ack_of(&ci, ahead_end),
                    behind,
                ];
                assert_eq!(
                    world.intake.calls(),
                    calls,
                    "the prefix, then the refused head"
                );
                assert_eq!(store.commit_attempts(), [Ok(()), Ok(())]);
                (cursor.position, cursor.checked_at) = (ahead_end, Some(wider));
                cursor.last_failure = Some(refusal(wider));
                assert_eq!(world.cursor(&ci), cursor, "the refusal behind the prefix");
                assert_eq!(world.acked(&ci), ahead_end);
                assert_stamped(&world);
                world.intake.forget_calls();
                assert_eq!(kernel.intake(&ci, COMMIT), Err(KernelError::TooLarge));
                assert_eq!(world.intake.calls(), [read_of(&ci, ahead_end)]);

                let world = World::new(WIDER - 1, skew);
                world.register(&ci, BOUND);
                let small_end = world.push_keys(&ci, &keys)[0];
                world.push(&ci, at_limit(&world, &ci, "ahead-", before));
                world.push(&ci, oversized(&refused[1], before));
                let store = world.hooked();
                let kernel = world.kernel_over(store.clone(), 4);
                let (clock, moved) = (
                    world.ports.record_store().worker(),
                    world.peer_put_of_cursor(&ci),
                );
                let key = Key::SourceCursor(ci.clone());
                store.before_get(key.clone(), || {});
                store.before_get(key, move || {
                    moved();
                    clock.set(wider);
                });
                let mut cursor = world.cursor(&ci);
                world.intake.forget_calls();
                let got = kernel.intake(&ci, COMMIT);
                assert_eq!(store.ran().before_get, 2, "the peer moved the cursor");
                let ids = world.ids(&ci, &keys);
                assert_eq!(
                    got,
                    Ok(IntakeOutcome::new(ids, 0, small_end)),
                    "the small one alone"
                );
                let twice = read_at(&ci, Position::START, 2);
                let once = read_at(&ci, Position::START, 1);
                let behind = read_at(&ci, small_end, COMMIT - 1);
                let wide = read_of(&ci, Position::START);
                let calls = [wide, twice, once, ack_of(&ci, small_end), behind];
                assert_eq!(world.intake.calls(), calls, "narrowed to 2, then to 1");
                (cursor.position, cursor.checked_at) = (small_end, Some(wider));
                cursor.last_failure = Some(refusal(wider));
                assert_eq!(
                    world.cursor(&ci),
                    cursor,
                    "the refusal of the arrival ahead"
                );
                assert_eq!(world.events().len(), 1, "one event");
                assert_stamped(&world);
            });
        }

        #[test]
        fn a_refusal_is_dated_behind_its_payload_put() {
            run("a_refusal_is_dated_behind_its_payload_put", |stream| {
                let (start, skew) = clocks(stream);
                let refused = stream.keys("refused", 1, 1).remove(0);
                let gaps = [stream.between(1, 30_000), stream.between(1, 30_000)];
                let kind = KINDS[stream.count(0, 2)];
                let error = port_error(stream, kind, 1);
                let ci = source("ci");

                let world = World::new(start, skew);
                world.register(&ci, BOUND);
                let none = IntakeOutcome::new(vec![], 0, Position::START);
                assert_eq!(world.kernel.intake(&ci, 0), Ok(none), "a good check");
                world.advance(gaps[0]);
                world.fail(&ci, &error);
                world.push(&ci, oversized(&refused, world.now()));
                let failed_at = world.now();
                let mut cursor = world.cursor(&ci);
                let failed = Some(IntakeFailure::new(failed_at, error));
                assert_eq!(cursor.last_failure, failed, "the failed read's failure");
                let store = world.hooked();
                let kernel = world.kernel_with_slow_blobs(store.clone(), 4, gaps[1]);
                world.intake.forget_calls();
                let got = kernel.intake(&ci, COMMIT);
                assert_eq!(got, Err(KernelError::TooLarge));
                let put_at = Timestamp::from_millis(failed_at.as_millis() + gaps[1]);
                assert_eq!(world.now(), put_at, "one payload put moved the clock");
                cursor.last_failure = Some(refusal(put_at));
                assert_eq!(
                    world.cursor(&ci),
                    cursor,
                    "the refusal at the reading behind the payload put"
                );
                assert_eq!(store.ran().now, 2, "two readings of the store's clock");
                assert_eq!(store.commit_attempts(), [Ok(())]);
                assert_eq!(world.intake.calls(), [read_of(&ci, Position::START)]);
                let health = world.health(&ci);
                let read = (health.state, health.last_failure);
                assert_eq!(read, (HealthState::Unreadable, cursor.last_failure));
            });
        }

        #[test]
        fn a_refusal_whose_commit_fails() {
            run("a_refusal_whose_commit_fails", |stream| {
                let (start, skew) = clocks(stream);
                let keys = stream.keys("ahead", 1, COMMIT - 1);
                let refused = stream.keys("refused", 3, 3);
                let (ci, cd, ce) = (source("ci"), source("cd"), source("ce"));

                let world = World::new(start, skew);
                for source in [&ci, &cd, &ce] {
                    world.register(source, BOUND);
                }
                world.push(&ci, oversized(&refused[0], world.now()));
                world.push(&cd, oversized(&refused[1], world.now()));
                let kth = *world.push_keys(&ce, &keys).last().unwrap();
                world.push(&ce, oversized(&refused[2], world.now()));

                let store = world.hooked();
                store.records().kill_after(0);
                let kernel = world.kernel_over(store.clone(), 4);
                let cursor = world.cursor(&ci);
                world.intake.forget_calls();
                let got = kernel.intake(&ci, COMMIT);
                assert_eq!(got, Err(KernelError::Unavailable), "the store's fault");
                assert!(store.records().killed(), "the handle met the kill");
                assert_eq!(store.commit_attempts(), [Err(CommitError::Unavailable)]);
                assert_eq!(world.intake.calls(), [read_of(&ci, Position::START)]);
                assert_eq!(world.cursor(&ci), cursor, "no refusal behind the fault");
                assert_eq!(world.kernel.intake(&ci, COMMIT), Err(KernelError::TooLarge));
                let stored = world.cursor(&ci).last_failure;
                assert_eq!(
                    stored,
                    Some(refusal(world.now())),
                    "the next call stores it"
                );

                let store = world.hooked();
                let kernel = world.kernel_over(store.clone(), 5);
                for _ in 0..PLANS {
                    store.before_commit(world.peer_put_of_cursor(&cd));
                }
                let cursor = world.cursor(&cd);
                world.intake.forget_calls();
                let got = kernel.intake(&cd, COMMIT);
                assert_eq!(got, Err(KernelError::Contended), "the eighth conflict");
                let conflict = Err(CommitError::Conflict(Key::SourceCursor(cd.clone())));
                assert_eq!(store.commit_attempts(), vec![conflict; PLANS]);
                assert_eq!(store.ran().before_commit, PLANS);
                let mut calls = vec![read_of(&cd, Position::START)];
                calls.extend(vec![read_at(&cd, Position::START, 1); PLANS - 1]);
                assert_eq!(world.intake.calls(), calls, "the head alone, seven times");
                assert_eq!(world.cursor(&cd), cursor, "no refusal behind the conflicts");
                assert_eq!(kernel.intake(&cd, COMMIT), Err(KernelError::TooLarge));
                let stored = world.cursor(&cd).last_failure;
                assert_eq!(
                    stored,
                    Some(refusal(world.now())),
                    "the next call stores it"
                );

                let store = world.hooked();
                store.records().kill_after(1);
                let kernel = world.kernel_over(store.clone(), 6);
                let mut cursor = world.cursor(&ce);
                world.intake.forget_calls();
                let first = kernel.intake(&ce, 2 * COMMIT).map(sorted);
                let ahead = IntakeOutcome::new(world.ids(&ce, &keys), 0, kth);
                assert_eq!(first, Ok(ahead), "the fault changes no Ok");
                assert!(store.records().killed(), "the handle met the kill");
                let attempts = [Ok(()), Err(CommitError::Unavailable)];
                assert_eq!(store.commit_attempts(), attempts);
                let narrowed = read_at(&ce, Position::START, keys.len());
                let wide = read_of(&ce, Position::START);
                let calls = [wide, narrowed, ack_of(&ce, kth), read_of(&ce, kth)];
                assert_eq!(world.intake.calls(), calls);
                (cursor.position, cursor.checked_at) = (kth, Some(world.now()));
                assert_eq!(world.cursor(&ce), cursor, "the prefix and no refusal");
                assert_eq!(
                    world.events().len(),
                    keys.len(),
                    "the prefix's events alone"
                );
            });
        }

        #[test]
        fn a_narrowing_plan_counts_among_the_eight() {
            run("a_narrowing_plan_counts_among_the_eight", |stream| {
                let (start, skew) = clocks(stream);
                let keys = stream.keys("ahead", 1, COMMIT - 1);
                let refused = stream.keys("refused", 1, 1).remove(0);
                let ci = source("ci");

                let world = World::new(start, skew);
                world.register(&ci, BOUND);
                let kth = *world.push_keys(&ci, &keys).last().unwrap();
                world.push(&ci, oversized(&refused, world.now()));
                let store = world.hooked();
                let kernel = world.kernel_over(store.clone(), 4);
                for _ in 1..PLANS {
                    store.before_commit(world.peer_put_of_cursor(&ci));
                }
                let cursor = world.cursor(&ci);
                world.intake.forget_calls();
                let got = kernel.intake(&ci, 2 * COMMIT);
                assert_eq!(got, Err(KernelError::Contended), "the eighth plan");
                let conflict = Err(CommitError::Conflict(Key::SourceCursor(ci.clone())));
                let mut attempts = vec![conflict; PLANS - 1];
                assert_eq!(store.commit_attempts(), attempts, "seven narrowed plans");
                assert_eq!(store.ran().before_commit, PLANS - 1);
                let narrowed = read_at(&ci, Position::START, keys.len());
                let mut calls = vec![read_of(&ci, Position::START)];
                calls.extend(vec![narrowed.clone(); PLANS - 1]);
                assert_eq!(
                    world.intake.calls(),
                    calls,
                    "the width behind each conflict"
                );
                assert_eq!(world.cursor(&ci), cursor, "the cursor as it stood");
                assert!(world.events().is_empty(), "no event");
                assert_eq!(world.acked(&ci), Position::START);

                world.intake.forget_calls();
                let taken = kernel.intake(&ci, 2 * COMMIT).map(sorted);
                let ahead = IntakeOutcome::new(world.ids(&ci, &keys), 0, kth);
                assert_eq!(taken, Ok(ahead), "the prefix once the conflicts end");
                attempts.extend([Ok(()), Ok(())]);
                assert_eq!(store.commit_attempts(), attempts);
                let wide = read_of(&ci, Position::START);
                let calls = [wide, narrowed, ack_of(&ci, kth), read_of(&ci, kth)];
                assert_eq!(world.intake.calls(), calls);
                let stored = world.cursor(&ci).last_failure;
                assert_eq!(stored, Some(refusal(world.now())), "the refusal behind it");
                assert_stamped(&world);
            });
        }

        #[test]
        fn a_lost_acknowledgement_behind_a_refused_head() {
            run("a_lost_acknowledgement_behind_a_refused_head", |stream| {
                let (start, skew) = clocks(stream);
                let keys = stream.keys("ahead", 1, COMMIT - 1);
                let refused = stream.keys("refused", 1, 1).remove(0);
                let kind = KINDS[stream.count(0, 2)];
                let error = port_error(stream, kind, 1);
                let gap = stream.between(1, 30_000);
                let ci = source("ci");

                let world = World::new(start, skew);
                world.register(&ci, BOUND);
                let kth = *world.push_keys(&ci, &keys).last().unwrap();
                world.push(&ci, oversized(&refused, world.now()));
                world.intake.lose_next_ack(&ci, error);
                let first = world.kernel.intake(&ci, 2 * COMMIT).map(sorted);
                let ahead = IntakeOutcome::new(world.ids(&ci, &keys), 0, kth);
                assert_eq!(
                    first,
                    Ok(ahead),
                    "the prefix behind its lost acknowledgement"
                );
                assert_eq!(world.intake.faults(), 1, "the acknowledgement was lost");
                assert_eq!(world.positions(&ci), [kth, Position::START]);
                assert_stamped(&world);

                world.intake.forget_calls();
                let again = world.kernel.intake(&ci, 2 * COMMIT);
                assert_eq!(again, Err(KernelError::TooLarge));
                let calls = world.intake.calls();
                assert_eq!(
                    calls,
                    [read_of(&ci, kth)],
                    "the refused path acknowledges nothing"
                );
                assert_eq!(world.acked(&ci), Position::START);
                let mut cursor = world.cursor(&ci);
                assert_eq!(cursor.last_failure, Some(refusal(world.now())));

                world.advance(gap);
                world.intake.forget_calls();
                let commits = world.commits();
                let none = IntakeOutcome::new(vec![], 0, kth);
                assert_eq!(world.kernel.intake(&ci, 0), Ok(none));
                let calls = [read_at(&ci, kth, 0), ack_of(&ci, kth)];
                assert_eq!(world.intake.calls(), calls, "a read of 0 acknowledges");
                assert_eq!(world.commits(), commits + 1, "one commit of the check");
                assert_eq!(
                    world.acked(&ci),
                    kth,
                    "the lost acknowledgement is repaired"
                );
                cursor.checked_at = Some(world.now());
                assert_eq!(world.cursor(&ci), cursor, "a good check beside the refusal");
                assert_eq!(world.health(&ci).state, HealthState::Unreadable);
            });
        }

        /// If a chunk of repeats alone commits and the next read fails, `intake` returns `Ok` with no id, the
        /// chunk's duplicate count and end position.
        #[test]
        fn a_failed_read_behind_a_chunk_of_repeats_alone() {
            run("a_failed_read_behind_a_chunk_of_repeats_alone", |stream| {
                let (start, skew) = clocks(stream);
                let key = stream.keys("repeated", 1, 1).remove(0);
                let kind = KINDS[stream.count(0, 2)];
                let error = port_error(stream, kind, 1);
                let ci = source("ci");

                let world = World::new(start, skew);
                world.register(&ci, BOUND);
                let taken = world.push(&ci, arrival(&key, key.as_bytes()));
                world.kernel.intake(&ci, COMMIT).unwrap();
                let stored = world.source_ids(&ci);
                assert_eq!(stored.len(), 1, "the repeated key's one event");
                let ends = world.push_keys(&ci, &vec![key.clone(); COMMIT + 1]);
                let (chunk_end, last) = (ends[COMMIT - 1], *ends.last().unwrap());
                let (events, faults) = (world.events(), world.intake.faults());
                world.intake.forget_calls();
                world.intake.fail_second_read(&ci, error.clone());
                let first = world.kernel.intake(&ci, 2 * COMMIT);
                assert_eq!(first, Ok(IntakeOutcome::new(vec![], COMMIT, chunk_end)));
                assert_eq!(world.intake.faults(), faults + 1, "the second read failed");
                let calls = [
                    read_of(&ci, taken),
                    ack_of(&ci, chunk_end),
                    read_of(&ci, chunk_end),
                ];
                assert_eq!(world.intake.calls(), calls);
                assert_eq!(world.events(), events, "a repeat stores nothing");
                assert_eq!(world.positions(&ci), [chunk_end; 2]);
                let failure = IntakeFailure::new(world.now(), error);
                assert_eq!(world.cursor(&ci).last_failure, Some(failure));

                world.intake.forget_calls();
                let rest = world.kernel.intake(&ci, 2 * COMMIT);
                assert_eq!(rest, Ok(IntakeOutcome::new(vec![], 1, last)));
                assert_eq!(world.intake.calls(), drained(&ci, chunk_end, last));
                assert_eq!(world.positions(&ci), [last; 2]);
                assert_eq!(world.events(), events);
                assert_eq!(world.source_ids(&ci), stored, "no event behind a repeat");
            });
        }

        /// When the commit that stores a failed read fails, `intake` returns `Contended` after `PLANS` cursor
        /// conflicts or `Unavailable` on `CommitError::Unavailable`, and the cursor keeps its fields.
        #[test]
        fn a_failed_read_whose_storing_commit_fails() {
            run("a_failed_read_whose_storing_commit_fails", |stream| {
                let (start, skew) = clocks(stream);
                let keys = stream.keys("unread", 1, COMMIT);
                let kind = KINDS[stream.count(0, 2)];
                let error = port_error(stream, kind, 1);
                let ci = source("ci");

                let world = World::new(start, skew);
                world.register(&ci, BOUND);
                let last = *world.push_keys(&ci, &keys).last().unwrap();
                let before = world.cursor(&ci);
                let store = world.hooked();
                let kernel = world.kernel_over(store.clone(), 4);
                for _ in 0..PLANS {
                    store.before_commit(world.peer_put_of_cursor(&ci));
                }
                world.intake.fail_next_read(&ci, error.clone());
                let contended = kernel.intake(&ci, 2 * COMMIT);
                assert_eq!(contended, Err(KernelError::Contended));
                assert_eq!(world.intake.faults(), 1, "the read failed");
                assert_eq!(store.ran().before_commit, PLANS);
                let conflict = Err(CommitError::Conflict(Key::SourceCursor(ci.clone())));
                let mut attempts = vec![conflict; PLANS];
                assert_eq!(store.commit_attempts(), attempts);
                let failed_read = [read_of(&ci, Position::START)];
                assert_eq!(world.intake.calls(), failed_read, "one read");
                assert_eq!(world.cursor(&ci), before, "the failure is not stored");

                world.intake.forget_calls();
                store.records().kill_after(0);
                world.intake.fail_next_read(&ci, error);
                let unavailable = kernel.intake(&ci, 2 * COMMIT);
                assert_eq!(unavailable, Err(KernelError::Unavailable));
                assert_eq!(world.intake.faults(), 2, "the read failed again");
                assert!(store.records().killed(), "the handle met the kill");
                attempts.push(Err(CommitError::Unavailable));
                assert_eq!(store.commit_attempts(), attempts);
                assert_eq!(world.intake.calls(), failed_read, "one read");
                assert_eq!(world.cursor(&ci), before, "the failure is not stored");
                assert_eq!(world.events(), []);
                assert_eq!(world.acked(&ci), Position::START);

                world.intake.forget_calls();
                let rest = world.kernel.intake(&ci, 2 * COMMIT).map(sorted);
                assert_eq!(rest, Ok(IntakeOutcome::new(world.ids(&ci, &keys), 0, last)));
                assert_eq!(world.intake.calls(), drained(&ci, Position::START, last));
                let named = named(&[&contended, &unavailable, &rest]);
                assert_eq!(named, world.source_ids(&ci), "each id in one answer");
            });
        }

        #[test]
        fn pending_events_lists_what_a_dropped_answer_stored() {
            run(
                "pending_events_lists_what_a_dropped_answer_stored",
                |stream| {
                    let (start, skew) = clocks(stream);
                    let keys = stream.keys("dropped", 1, COMMIT);
                    let peer_keys = stream.keys("peer", 1, 4);
                    let later = stream.keys("later", 1, 4);
                    let bound = stream.count(1, keys.len());
                    let kind = KINDS[stream.count(0, 2)];
                    let error = port_error(stream, kind, 1);
                    let (ci, peer, unknown) =
                        (source("ci"), source("ci-peer"), source("ci-unknown"));

                    let world = World::new(start, skew);
                    world.register(&ci, BOUND);
                    world.register(&peer, BOUND);
                    world.push_keys(&peer, &peer_keys);
                    world.kernel.intake(&peer, COMMIT).unwrap();
                    let ends = world.push_keys(&ci, &keys);
                    world.intake.lose_next_ack(&ci, error);
                    drop(world.kernel.intake(&ci, COMMIT));
                    assert_eq!(world.intake.faults(), 1, "the acknowledgement was lost");
                    let stored = world.ids(&ci, &keys);
                    assert_eq!(world.cursor(&ci).position, *ends.last().unwrap());
                    assert_eq!(world.acked(&ci), Position::START);
                    assert_eq!(world.events().len(), keys.len() + peer_keys.len());

                    let reader = world.kernel_over(world.no_scan(), 4);
                    assert_eq!(reader.pending_events(&ci), Ok(stored.clone()));
                    assert_eq!(
                        reader.pending_events(&peer),
                        Ok(world.ids(&peer, &peer_keys))
                    );
                    for id in &stored[..bound] {
                        let task = reader.bind(*id).unwrap().expect("a new task");
                        assert_eq!(world.event(*id).task, Some(task));
                    }
                    assert_eq!(
                        reader.pending_events(&ci),
                        Ok(stored.clone()),
                        "bound events stay listed"
                    );

                    let through = *world.push_keys(&ci, &later).last().unwrap();
                    let next = reader.intake(&ci, COMMIT).map(sorted);
                    let behind = world.ids(&ci, &later);
                    assert_eq!(next, Ok(IntakeOutcome::new(behind.clone(), 0, through)));
                    assert_eq!(world.acked(&ci), through);
                    let mut owed = [stored, behind].concat();
                    owed.sort_unstable();
                    assert_eq!(world.source_ids(&ci), owed, "no event outside the answers");
                    let missing = KernelError::NotFound(Key::SourceCursor(unknown.clone()));
                    assert_eq!(reader.pending_events(&unknown), Err(missing));
                },
            );
        }

        #[test]
        fn dated_prefix_survives_a_duplicate_guard_conflict() {
            run(
                "dated_prefix_survives_a_duplicate_guard_conflict",
                |stream| {
                    let world = World::new(WIDER - 1, stream.between(1 << 22, 1 << 30));
                    let ci = source("ci");
                    world.register(&ci, BOUND);
                    let repeat = arrival("repeat", b"repeat");
                    world.push(&ci, repeat.clone());
                    let prior = world.kernel.intake(&ci, 1).unwrap().stored[0];
                    let before = world.now();
                    world.push(&ci, repeat);
                    let edge = at_limit(&world, &ci, "edge-", before);
                    let edge_key = edge.key().clone();
                    let end = world.push(&ci, edge);
                    world.push(&ci, oversized("refused", before));

                    let store = world.hooked();
                    let kernel = world.kernel_over(store.clone(), 4);
                    let peer = world.kernel_over(world.no_scan(), 5);
                    let clock = world.ports.record_store().worker();
                    store.before_commit(move || {
                        assert!(peer.bind(prior).unwrap().is_some());
                        clock.set(Timestamp::from_millis(WIDER));
                    });
                    let got = kernel.intake(&ci, COMMIT).unwrap();
                    assert_eq!(
                        store.commit_attempts()[0],
                        Err(CommitError::Conflict(Key::Event(prior)))
                    );
                    assert_eq!(
                        got.position, end,
                        "retry commits the entire admitted prefix"
                    );
                    assert_eq!(got.duplicates, 1);
                    assert_eq!(
                        world.keyed(&got.stored),
                        world.pushed(&ci, &[&edge_key]),
                        "the retried plan returns the id stored under the pushed key"
                    );
                    assert_eq!(world.event(got.stored[0]).created_at, before);
                    assert_stamped(&world);
                    assert_eq!(world.positions(&ci), [end; 2]);
                    assert_eq!(world.cursor(&ci).last_failure, Some(refusal(world.now())));
                },
            );
        }

        #[test]
        fn dated_prefix_survives_a_short_narrowed_read() {
            run("dated_prefix_survives_a_short_narrowed_read", |stream| {
                let skew = stream.between(1 << 22, 1 << 30);
                for peer_writes in [false, true] {
                    let world = World::new(WIDER - 1, skew);
                    let ci = source("ci");
                    world.register(&ci, BOUND);
                    let before = world.now();
                    let first = world.push(&ci, arrival("small", b"small"));
                    let edge = at_limit(&world, &ci, "edge-", before);
                    let pages = [DeliveryKey::new("small").unwrap(), edge.key().clone()];
                    let end = world.push(&ci, edge);
                    world.push(&ci, oversized("refused", before));

                    let short = world.ports.intake().read(&ci, Position::START, 1).unwrap();
                    let store = world.hooked();
                    let kernel = world.kernel_over(store.clone(), 4);
                    let clock = world.ports.record_store().worker();
                    let intake = world.intake.clone();
                    let key = Key::SourceCursor(ci.clone());
                    store.before_get(key.clone(), || {});
                    store.before_get(key.clone(), move || {
                        intake.reply_next_read(short);
                        clock.set(Timestamp::from_millis(WIDER));
                    });
                    if peer_writes {
                        store.before_get(key, world.peer_put_of_cursor(&ci));
                    }
                    let got = kernel.intake(&ci, COMMIT).unwrap();
                    let expected = if peer_writes { first } else { end };
                    assert_eq!(
                        got.position, expected,
                        "only an unbroken prefix keeps its date"
                    );
                    let committed = if peer_writes { 1 } else { 2 };
                    assert_eq!(got.stored.len(), committed);
                    let pages: Vec<&DeliveryKey> = pages.iter().take(committed).collect();
                    assert_eq!(
                        world.keyed(&got.stored),
                        world.pushed(&ci, &pages),
                        "each page's id stands under its pushed key"
                    );
                    assert!(
                        got.stored
                            .iter()
                            .all(|id| world.event(*id).created_at == before)
                    );
                    assert_stamped(&world);
                    let mut calls = vec![
                        read_of(&ci, Position::START),
                        read_at(&ci, Position::START, 2),
                        ack_of(&ci, first),
                    ];
                    if peer_writes {
                        calls.push(read_at(&ci, first, COMMIT - 1));
                    } else {
                        calls.extend([
                            read_at(&ci, first, 1),
                            ack_of(&ci, end),
                            read_at(&ci, end, COMMIT - 2),
                        ]);
                    }
                    assert_eq!(world.intake.calls(), calls);
                    assert_eq!(world.cursor(&ci).last_failure, Some(refusal(world.now())));
                }
            });
        }

        /// When a peer commits between two pages, `pending_events` lists each id pending through the call once, in
        /// ascending order, through record-store reads alone. If a page read fails, `pending_events` returns
        /// `Unavailable`.
        #[test]
        fn pending_events_pages_beside_a_peers_commits() {
            run("pending_events_pages_beside_a_peers_commits", |stream| {
                let (start, skew) = clocks(stream);
                let page = PageLimit::MAX.get();
                let keys = stream.keys("paged", page + 1, 2 * page);
                let [early, late] = [start, start + skew + 1].map(|at| {
                    let at = Timestamp::from_millis(at);
                    EventId::mint(at, u128::from(stream.draw())).unwrap()
                });
                let handled = stream.count(0, keys.len() - 1);
                let gap = stream.between(1, 1_000);
                let ci = source("ci");

                let world = World::new(start, skew);
                world.register(&ci, BOUND);
                assert_eq!(
                    world.kernel.pending_events(&ci),
                    Ok(vec![]),
                    "nothing pending"
                );
                let last = *world.push_keys(&ci, &keys).last().unwrap();
                let taken = world.kernel.intake(&ci, keys.len()).unwrap();
                assert_eq!(taken.stored.len(), keys.len());
                let stored = world.source_ids(&ci);
                assert_eq!(
                    sorted(taken),
                    IntakeOutcome::new(stored.clone(), 0, last),
                    "the intake names each stored event once"
                );
                assert_eq!(
                    world.ids(&ci, &keys),
                    stored,
                    "one stored event for each pushed key"
                );
                assert!(early < stored[0] && stored[keys.len() - 1] < late);
                world.advance(gap);

                // Between the read's first page and its second, a peer puts the cursor and stores two events of
                // the source: `early` sorts ahead of the first page, and `late` behind every stored id.
                let store = world.hooked();
                let (reader, blobs) = world.counted_over(store.clone(), 4);
                let peer = world.ports.record_store().worker();
                let moved = world.peer_put_of_cursor(&ci);
                let first_page_id = stored[usize::from(handled == 0)];
                let mut first_page_event = world.event(first_page_id);
                first_page_event.status = EventStatus::Handled;
                let version = peer
                    .get(&Key::Event(first_page_id))
                    .unwrap()
                    .unwrap()
                    .version();
                let events = [(early, "early"), (late, "late")].map(|(id, key)| {
                    let delivery = DeliveryId::new(ci.clone(), DeliveryKey::new(key).unwrap());
                    let kind = EventKind::new("build").unwrap();
                    let hash = ContentHash::of(key.as_bytes());
                    let (scope, compartment) = (world.scope, world.compartment);
                    Event::new(id, delivery, kind, hash, scope, compartment, world.now())
                });
                store.after_read(move || {
                    moved();
                    let put = Transaction::new()
                        .put(Record::Event(first_page_event), Expect::Version(version));
                    let put = events.into_iter().fold(put, |put, event| {
                        put.put(Record::Event(event), Expect::Absent)
                    });
                    assert_eq!(peer.commit(put), Ok(()));
                });
                let calls = world.intake.calls();
                let cursor = Key::SourceCursor(ci.clone());
                let point_reads = |reads: usize| vec![cursor.clone(); reads];
                let listed = reader.pending_events(&ci);
                assert_eq!(store.gets(), point_reads(1), "one point read, the cursor's");
                assert_eq!(
                    store.ran().after_read,
                    1,
                    "the peer committed inside the read"
                );
                let through = [stored.clone(), vec![late]].concat();
                assert_eq!(
                    listed,
                    Ok(through),
                    "each id pending through the call, once"
                );
                assert_eq!(world.event(first_page_id).status, EventStatus::Handled);

                // A later read lists the event stored behind the first read's cursor, and a handled event leaves
                // the list.
                let mut event = world.event(stored[handled]);
                event.status = EventStatus::Handled;
                world.put(Record::Event(event));
                let mut pending = [vec![early], stored.clone(), vec![late]].concat();
                pending.retain(|id| *id != stored[handled] && *id != first_page_id);
                assert_eq!(reader.pending_events(&ci), Ok(pending));
                assert_eq!(store.gets(), point_reads(2));

                let entry = IndexEntry::PendingSource(ci.clone());
                let (faults, failing) = (store.clone(), entry.clone());
                store.after_read(move || faults.fail_read_of(failing, PortErrorKind::Unavailable));
                assert_eq!(reader.pending_events(&ci), Err(KernelError::Unavailable));
                assert_eq!(
                    store.ran().after_read,
                    2,
                    "the fault was queued behind a page"
                );
                assert_eq!(store.faults_at(), [(entry, PortErrorKind::Unavailable)]);
                assert_eq!(store.commit_attempts(), [], "the reads commit nothing");
                assert_eq!(world.intake.calls(), calls, "the reads call no source");
                assert_eq!(
                    store.gets(),
                    point_reads(3),
                    "each read's one point read is the cursor's"
                );
                assert_eq!(blobs.calls(), 0, "the reads call no blob port");
                world.push(&ci, arrival("counted", b"counted"));
                reader.intake(&ci, 1).unwrap();
                assert_eq!(blobs.calls(), 1, "the reader's blob calls are counted");
            });
        }
    }
}
