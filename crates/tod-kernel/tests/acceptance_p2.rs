//! Package 2's kernel cases: the failure bundle's arrival and the intake rules of deduplication, stored failures,
//! health and the empty read, as eight graded cases over the core's in-memory adapters.
//!
//! The kernel reads its intake through `Scripted`, a wrapper of the in-memory intake that returns a chosen
//! `PortError` for the next read of a named source and logs every call. The worker's clock is set apart from the
//! store's, so a record dated from the worker's clock fails the case that reads its time.
//!
//! `TOD_SEED` (decimal, 0 when unset) picks each case's workload from a stream of the seed and the case's name.
//! Each case draws its whole workload before its first write, runs every variant on every seed, and on a failure
//! names itself and the seed on standard error, so it replays:
//! `TOD_SEED=<seed> cargo test -p tod-kernel --test acceptance_p2 -- acceptance::p2::<case name> --exact`.

mod acceptance {
    mod p2 {
        use std::collections::BTreeMap;
        use std::panic::{self, AssertUnwindSafe};
        use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

        use tod_core::port_error::{PortError, PortErrorKind};
        use tod_core::ports::failure_bundles::{
            BundleKey, FailureBundle, MAX_ARTIFACTS, MAX_BUILD_LEN, MAX_INVARIANT_LEN,
        };
        use tod_core::ports::intake::{Arrival, Batch, Intake};
        use tod_core::ports::record_store::{
            Expect, Record, RecordKind, RecordStore, Transaction, Versioned,
        };
        use tod_core::ports::wiring::InMemoryPorts;
        use tod_core::records::{
            Authority, Budget, CompartmentId, ContentHash, Cost, DeliveryId, DeliveryKey, Event,
            EventId, EventKind, EventStatus, IntakeFailure, Key, Locator, Position, Scope, ScopeId,
            Serves, SourceCursor, SourceId, Task, TaskId, Timestamp, WorkerId,
        };
        use tod_core::verbs::{HealthState, IntakeHealth, IntakeOutcome};
        use tod_kernel::{Kernel, KernelError};

        /// `TOD_SEED` as a decimal unsigned 64-bit value, 0 when unset. A set value that does not parse fails
        /// the case that reads it.
        fn tod_seed() -> u64 {
            let Some(text) = std::env::var_os("TOD_SEED") else {
                return 0;
            };
            let text = text.to_string_lossy();
            let digits = text.bytes().all(|byte| byte.is_ascii_digit());
            match text.parse::<u64>() {
                Ok(seed) if digits => seed,
                _ => panic!("TOD_SEED={text:?} is not a decimal unsigned 64-bit value"),
            }
        }

        /// A case's own stream of choices: SplitMix64 over the seed and the case's name.
        struct Stream {
            state: u64,
        }

        impl Stream {
            fn new(seed: u64, label: &str) -> Self {
                let label = label.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
                    (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
                });
                Self {
                    state: seed ^ label,
                }
            }

            fn draw(&mut self) -> u64 {
                self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
                let mut mixed = self.state;
                mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
                mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
                mixed ^ (mixed >> 31)
            }

            /// A value in `low..=high`, from one draw. The full range of `u64` is the draw itself.
            fn between(&mut self, low: u64, high: u64) -> u64 {
                assert!(low <= high, "the range {low}..={high} is inverted");
                let draw = self.draw();
                match (high - low).checked_add(1) {
                    Some(span) => low + draw % span,
                    None => draw,
                }
            }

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

        /// The wiring's own intake behind a script: the next read of a source named in `failures` returns the
        /// error held for it, once, whatever the read's `after`, and every read and acknowledgement is logged.
        /// A `Refused` error that a read inside the source's log returns is a reply the `Intake` contract never
        /// gives; the cases use it because the kernel stores every returned error alike (EX-FAIL).
        struct Scripted {
            inner: Arc<dyn Intake>,
            failures: Mutex<BTreeMap<SourceId, PortError>>,
            calls: Mutex<Vec<Call>>,
        }

        fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
            mutex.lock().unwrap_or_else(PoisonError::into_inner)
        }

        impl Scripted {
            fn new(inner: Arc<dyn Intake>) -> Self {
                Self {
                    inner,
                    failures: Mutex::default(),
                    calls: Mutex::default(),
                }
            }

            fn fail_next_read(&self, source: &SourceId, error: PortError) {
                lock(&self.failures).insert(source.clone(), error);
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
                match lock(&self.failures).remove(source) {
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
                self.inner.ack(source, through)
            }
        }

        /// One scope with its compartment, a kernel over the first worker's ports with the scripted intake, and
        /// the store's clock at `start` with the worker's clock `skew` milliseconds past it.
        struct World {
            ports: InMemoryPorts,
            intake: Arc<Scripted>,
            kernel: Kernel,
            scope: ScopeId,
            compartment: CompartmentId,
            /// The worker's clock reading, which no store time reaches.
            worker_at: u64,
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
                let kernel = Kernel::new(wired, WorkerId::mint(at, 1).unwrap());
                let scope = ScopeId::mint(at, 2).unwrap();
                let compartment = CompartmentId::of(scope);
                let budget = Budget::capped_at(Cost::from_billionths(1));
                let scope_record = Scope::new(scope, Authority::empty(), budget, compartment, at);
                let world = Self {
                    ports,
                    intake,
                    kernel,
                    scope,
                    compartment,
                    worker_at: start + skew,
                };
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

            fn clocks_apart(&self) {
                let store = self.now().as_millis();
                assert!(
                    store < self.worker_at,
                    "the store's clock stays below the worker's"
                );
            }

            fn commits(&self) -> u64 {
                self.ports.record_store().commits()
            }

            fn push(&self, source: &SourceId, arrival: Arrival) -> Position {
                self.ports.intake().push(source, arrival)
            }

            /// One arrival of `source` for each of `keys`, in order, each with its key's text as the payload.
            fn push_keys(&self, source: &SourceId, keys: &[String]) {
                for key in keys {
                    self.push(source, arrival(key, key.as_bytes()));
                }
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
                self.kernel.intake_health(source).unwrap()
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
                let mut tasks = Vec::new();
                let mut ids = Vec::new();
                for (key, bundle) in keys.iter().zip(&bundles) {
                    // Each key's one event, matched by its delivery id: the outcome's order is unspecified.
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
                let keys = stream.keys("delivery", 8, 8);
                let (repeated, others) = (keys[0].clone(), &keys[1..]);
                // The first read holds the original, other keys around it and the repeat; the later call holds
                // a repeat and a new key; the last holds a repeat after every event is handled.
                let before = stream.count(0, 3);
                let between = stream.count(0, 3);
                let bytes: Vec<Vec<u8>> = (0..4)
                    .map(|nth| format!("{nth}-{}", stream.draw()).into_bytes())
                    .collect();
                // The last repeat comes after the source's own staleness bound has passed since the original.
                let aged = stream.between(BOUND + 1, 2 * BOUND);
                let ci = source("ci");

                let world = World::new(start, skew);
                world.register(&ci, BOUND);
                world.push_keys(&ci, &others[..before]);
                world.push(&ci, arrival(&repeated, &bytes[0]));
                world.push_keys(&ci, &others[before..before + between]);
                world.push(&ci, arrival(&repeated, &bytes[1]));
                let first = world.kernel.intake(&ci, COMMIT).unwrap();
                let distinct = before + between + 1;
                assert_eq!(
                    (first.stored.len(), first.duplicates),
                    (distinct, 1),
                    "a repeat inside one read"
                );
                let fresh = &others[before + between];
                world.push(&ci, arrival(&repeated, &bytes[2]));
                world.push(&ci, arrival(fresh, fresh.as_bytes()));
                let later = world.kernel.intake(&ci, COMMIT).unwrap();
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
                world.push(&ci, arrival(&repeated, &bytes[3]));
                let handled = world.kernel.intake(&ci, COMMIT).unwrap();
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
                        (start, skew, taken, waiting, gap, error)
                    })
                    .collect();
                for (start, skew, taken, waiting, gap, error) in plans {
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
                    assert_eq!((source, *after), (&ci, before.position));
                    assert!((1..=COMMIT).contains(max), "a read of at most one chunk");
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
                        (HealthState::Unreadable, Some(stored))
                    );

                    let good = world.kernel.intake(&ci, COMMIT).unwrap();
                    assert_eq!(good.stored.len(), waiting.len());
                    assert_eq!(
                        world.cursor(&ci).last_failure,
                        None,
                        "a good read clears the failure"
                    );
                    assert_eq!(world.health(&ci).last_failure, None);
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
                let (ci, peer) = (source("ci"), source("ci-peer"));

                let world = World::new(start, skew);
                world.register(&ci, BOUND);
                world.register(&peer, BOUND);
                world.push_keys(&ci, &unread);
                world.push_keys(&peer, &taken);
                world.kernel.intake(&peer, COMMIT).unwrap();
                world.push_keys(&peer, &held);
                world.advance(gap);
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
                assert_eq!(
                    (answers[0].state, answers[0].pending),
                    (HealthState::Quiet, 0)
                );
                assert_eq!(
                    answers[0].position,
                    Position::START,
                    "unread deliveries stay unread"
                );
                assert_eq!(
                    (answers[1].state, answers[1].pending),
                    (HealthState::Busy, taken.len())
                );
                assert_eq!(answers[1].position, world.cursor(&peer).position);
                for answer in answers {
                    assert_eq!(answer.last_failure, None);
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
                        world.kernel.intake(source, COMMIT).unwrap();
                    }
                    let failures = [0, 1].map(|nth| {
                        world.advance(gaps[nth]);
                        world.fail(&sources[nth], &errors[nth]);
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
                let (ci, peer) = (source("ci"), source("ci-peer"));

                let world = World::new(start, skew);
                world.register(&ci, BOUND);
                world.register(&peer, BOUND);
                // The peer's delivery under the shared key carries the same bytes, so the source alone tells the
                // two deliveries apart.
                world.push(&peer, arrival(&keys[shared], &payloads[shared]));
                let taken = world.kernel.intake(&peer, COMMIT).unwrap();
                assert_eq!(taken.stored.len(), 1);
                world.push(&peer, arrival(&peer_key, b"a further delivery"));
                let peer_acked = world.acked(&peer);
                let ends: Vec<Position> = keys
                    .iter()
                    .zip(&payloads)
                    .map(|(key, payload)| world.push(&ci, arrival(key, payload)))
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
                let now = world.now();
                let mut ids = Vec::new();
                for (key, payload) in keys.iter().zip(&payloads) {
                    // Each key's one event, matched by its delivery id: the outcome's order is unspecified.
                    let events = world.deliveries(&ci, key);
                    let [event] = &events[..] else {
                        panic!("one event under {key}: {events:?}");
                    };
                    let id = &event.id;
                    ids.push(*id);
                    let delivery = DeliveryId::new(ci.clone(), DeliveryKey::new(key).unwrap());
                    let kind = EventKind::new("build").unwrap();
                    let expected = Event::new(
                        *id,
                        delivery,
                        kind,
                        ContentHash::of(payload),
                        world.scope,
                        world.compartment,
                        now,
                    );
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
                    both.map(|events| events.len()),
                    [1, 1],
                    "the shared key gives two events"
                );
                assert_eq!(world.events().len(), count + 1);
                assert_eq!(
                    world.acked(&peer),
                    peer_acked,
                    "the peer's acknowledged position stays"
                );
                assert_eq!(world.cursor(&peer).position, peer_acked);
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

                    world.push_keys(&ci, &taken);
                    let position = world.kernel.intake(&ci, COMMIT).unwrap().position;
                    world.push_keys(&ci, &waiting);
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
                },
            );
        }
    }
}
