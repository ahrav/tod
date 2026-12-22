mod burst {
    use std::cell::Cell;
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use tod::burst::{
        self, DISTINCT, DUPLICATES, Error, INVARIANTS, Reading, SLOTS, SOURCES, Workload,
    };
    use tod_core::port_error::{PortError, PortErrorKind};
    use tod_core::ports::failure_bundles::{BundleKey, FAILURE_BUNDLE_KIND, FailureBundle};
    use tod_core::ports::intake::{Arrival, Batch, COMMIT_BOUND, Intake};
    use tod_core::ports::record_store::{
        CommitError, Expect, Record, RecordKind, RecordStore, Transaction,
    };
    use tod_core::ports::wiring::{InMemoryPorts, Ports};
    use tod_core::records::{
        CompartmentId, ContentHash, DeliveryId, DeliveryKey, Event, EventId, EventKind, Key,
        Locator, Position, SourceCursor, SourceId, TaskId, Timestamp,
    };
    use tod_kernel::KernelError;

    fn workload() -> Workload {
        Workload::new(burst::SEED).expect("the workload builds at seed 0")
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    fn lower_hex(text: &str) -> bool {
        text.bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    }

    #[test]
    fn workload_is_pinned() {
        let workload = workload();
        assert_eq!(workload.deliveries.len(), SOURCES * SLOTS);
        assert_eq!((workload.distinct(), workload.duplicates()), (1_920, 640));
        assert_eq!(
            BTreeSet::from(INVARIANTS).len(),
            6,
            "six distinct invariant labels"
        );
        let scopes: BTreeSet<_> = workload.scopes.iter().collect();
        assert_eq!(scopes.len(), 4, "four distinct scopes");
        let mut keys = BTreeSet::new();
        let mut payloads = BTreeSet::new();
        for (source, slots) in workload.deliveries.chunks(SLOTS).enumerate() {
            assert_eq!(
                workload.sources[source].as_str(),
                format!("burst-source-{source}")
            );
            let (mut own, mut later) = (0, 0);
            for (slot, delivery) in slots.iter().enumerate() {
                assert_eq!(
                    delivery.source, source,
                    "the list holds each source's slots in turn"
                );
                if let Some(at) = delivery.repeats {
                    let original = &slots[at];
                    assert!(at < slot && original.repeats.is_none());
                    assert_eq!(
                        (&delivery.fields, &delivery.arrival),
                        (&original.fields, &original.arrival)
                    );
                    if at / COMMIT_BOUND == slot / COMMIT_BOUND {
                        own += 1;
                    } else {
                        later += 1;
                    }
                    continue;
                }
                let fields = &delivery.fields;
                let parts: Vec<&str> = fields.key.split('-').collect();
                assert_eq!(
                    parts.iter().map(|part| part.len()).collect::<Vec<_>>(),
                    [8, 4, 4, 4, 12]
                );
                assert!(parts.iter().all(|part| lower_hex(part)), "{:?}", fields.key);
                assert_eq!(fields.build.len(), 40);
                assert!(lower_hex(&fields.build), "{:?}", fields.build);
                assert!(INVARIANTS.contains(&fields.invariant));
                assert!((2..=5).contains(&fields.artifacts.len()));
                for artifact in &fields.artifacts {
                    assert!((60..=120).contains(&artifact.len()), "{artifact:?}");
                }
                let artifacts = fields
                    .artifacts
                    .iter()
                    .map(|text| Locator::new(text).expect("a locator"));
                let built = FailureBundle::new(
                    BundleKey::new(&fields.key),
                    fields.build.clone(),
                    fields.seed,
                    fields.invariant.to_owned(),
                    artifacts.collect(),
                );
                let arrival = &delivery.arrival;
                assert_eq!(arrival, &built.arrival().expect("an arrival"));
                assert_eq!(arrival.key().as_str(), fields.key);
                assert_eq!(arrival.kind().as_str(), FAILURE_BUNDLE_KIND);
                let key = BundleKey::new(&fields.key);
                assert_eq!(FailureBundle::decode(key, arrival.payload()), Ok(built));
                assert!(keys.insert(fields.key.clone()), "a distinct key repeats");
                assert!(
                    payloads.insert(arrival.payload().to_vec()),
                    "a distinct payload repeats"
                );
            }
            assert_eq!(own + later, DUPLICATES, "source {source}");
            let distinct = slots.iter().filter(|d| d.repeats.is_none()).count();
            assert_eq!(distinct, DISTINCT, "source {source}");
            assert!(
                own > 0 && later > 0,
                "source {source}: {own} in the original's chunk, {later} later"
            );
        }
        let mut list = Vec::new();
        for delivery in &workload.deliveries {
            let (key, payload) = (delivery.arrival.key().as_str(), delivery.arrival.payload());
            list.push(u8::try_from(delivery.source).expect("a source fits a byte"));
            list.extend(u16::try_from(key.len()).expect("a short key").to_le_bytes());
            list.extend(key.as_bytes());
            list.extend(
                u32::try_from(payload.len())
                    .expect("a short payload")
                    .to_le_bytes(),
            );
            list.extend(payload);
        }
        let bytes: usize = workload
            .deliveries
            .iter()
            .map(|d| d.arrival.payload().len())
            .sum();
        assert_eq!(
            (
                hex(ContentHash::of(&list).as_bytes()),
                bytes,
                bytes / workload.deliveries.len()
            ),
            (
                String::from("163479542a1439f33cd670e368ba2d45e0e24ccaa15815d6a5a905d730c515de"),
                980_945,
                383
            ),
            "the digest of the delivery list and the payloads' sum and mean, pinned from the first run"
        );
        assert_eq!(
            workload.scopes.map(|scope| hex(&scope.to_bytes())),
            SCOPES,
            "the four scope ids, pinned from the first run"
        );
        assert_eq!(
            Workload::new(burst::SEED).as_ref(),
            Ok(&workload),
            "seed 0 builds one workload"
        );
        let other = Workload::new(1).expect("the workload builds at seed 1");
        assert_eq!((other.distinct(), other.duplicates()), (1_920, 640));
        for delivery in &other.deliveries {
            let key = &delivery.fields.key;
            assert!(!keys.contains(key), "seeds 0 and 1 share the key {key}");
        }
        for scope in other.scopes {
            assert!(
                !workload.scopes.contains(&scope),
                "seeds 0 and 1 share a scope"
            );
        }
    }

    const SCOPES: [&str; 4] = [
        "01a3185c5000bad06579dfacd69e4802",
        "01a3185c50009ee9467799d60938603b",
        "01a3185c5000e8d827eac1d02b37a9fb",
        "01a3185c5000a9b76bcccd17bd30eda9",
    ];

    /// `rule` gives the position at which an acknowledgement reaches the in-memory intake, or `None` for a lost
    /// one. Each acknowledgement moves the store's clock on by `tick` ms.
    struct Acks<F> {
        memory: Arc<InMemoryPorts>,
        tick: u64,
        rule: F,
    }

    impl<F> Intake for Acks<F>
    where
        F: Fn(&SourceId, Position) -> Option<Position> + Send + Sync,
    {
        fn read(&self, source: &SourceId, after: Position, max: usize) -> Result<Batch, PortError> {
            self.memory.intake().read(source, after, max)
        }

        fn ack(&self, source: &SourceId, through: Position) -> Result<(), PortError> {
            self.memory.record_store().advance(self.tick);
            match (self.rule)(source, through) {
                Some(through) => self.memory.intake().ack(source, through),
                None => Ok(()),
            }
        }

        fn last(&self, source: &SourceId) -> Result<Position, PortError> {
            self.memory.intake().last(source)
        }
    }

    fn acks<F>(memory: &Arc<InMemoryPorts>, tick: u64, rule: F) -> Ports
    where
        F: Fn(&SourceId, Position) -> Option<Position> + Send + Sync + 'static,
    {
        let intake = Acks {
            memory: Arc::clone(memory),
            tick,
            rule,
        };
        Ports {
            intake: Arc::new(intake),
            ..memory.ports()
        }
    }

    fn timed(
        memory: &InMemoryPorts,
        workload: &Workload,
        hosts: [Duration; 3],
        steps: [u64; 3],
        per_push: u64,
        probe: &dyn Fn(usize),
    ) -> Result<Reading, Error> {
        let ports = memory.ports();
        timed_over(memory, &ports, workload, hosts, steps, per_push, probe)
    }

    /// Each push must be the next delivery of `workload`, under its source's id.
    fn timed_over(
        memory: &InMemoryPorts,
        ports: &Ports,
        workload: &Workload,
        hosts: [Duration; 3],
        steps: [u64; 3],
        per_push: u64,
        probe: &dyn Fn(usize),
    ) -> Result<Reading, Error> {
        let (calls, pushed) = (Cell::new(0_usize), Cell::new(0_u64));
        let host = || {
            let call = calls.get();
            calls.set(call + 1);
            probe(call);
            memory.record_store().advance(steps[call]);
            hosts[call].saturating_add(Duration::from_millis(per_push * pushed.get()))
        };
        let push = |source: &SourceId, arrival: &Arrival| {
            let nth = usize::try_from(pushed.get()).expect("a push count fits usize");
            let listed = &workload.deliveries[nth];
            assert_eq!(
                (source, arrival),
                (&workload.sources[listed.source], &listed.arrival),
                "push {nth} is delivery {nth} of the list"
            );
            pushed.set(pushed.get() + 1);
            Ok(memory.intake().push(source, arrival.clone()))
        };
        let reading = burst::drive(ports, workload, &push, &host);
        if reading.is_ok() {
            assert_eq!(calls.get(), 3, "the host's clock reads h0, h1 and h2");
        }
        reading
    }

    fn millis(values: [u64; 3]) -> [Duration; 3] {
        values.map(Duration::from_millis)
    }

    #[test]
    fn driver_over_the_in_memory_ports() {
        let workload = workload();
        let memory = Arc::new(InMemoryPorts::new(burst::SEED));
        let (order, last) = (workload.sources.clone(), AtomicUsize::new(0));
        let ports = acks(&memory, 1, move |source, through| {
            let at = order.iter().position(|id| id == source);
            let at = at.expect("an acknowledgement names a source of the workload");
            let before = last.swap(at, Ordering::Relaxed);
            assert!(
                before <= at,
                "the take-in reaches source {at} after source {before}"
            );
            Some(through)
        });
        let thirty = Position::new(30).expect("a position");
        let probe = |call: usize| {
            let acked: Vec<Position> = workload
                .sources
                .iter()
                .map(|id| memory.intake().acked(id))
                .collect();
            let commits = memory.record_store().commits();
            match call {
                0 => {
                    assert_eq!(commits, 1, "h0 follows the cursors' commit alone");
                    assert!(acked.iter().all(|&at| at == Position::START), "{acked:?}");
                }
                1 => {
                    assert_eq!(commits, 2, "h1 follows source 0's first chunk alone");
                    assert_eq!(acked[0], thirty, "the first chunk takes 30");
                    assert!(
                        acked[1..].iter().all(|&at| at == Position::START),
                        "{acked:?}"
                    );
                }
                _ => {
                    assert_eq!(commits, 97, "h2 follows every drain");
                    let end = Position::new(320).expect("a position");
                    assert!(acked.iter().all(|&at| at == end), "{acked:?}");
                }
            }
        };
        let hosts = millis([0, 1_500, 2_500]);
        let steps = [15, 1_022, 15];
        let reading = timed_over(&memory, &ports, &workload, hosts, steps, 1, &probe);
        let whole = Reading {
            stored: 1_920,
            duplicates: 640,
            burst_intake: 768.0,
            oldest_pending_age: 1.118,
        };
        assert_eq!(
            reading,
            Ok(whole),
            "1,920 events over 2.5 s of the host, and 1,118 ms of the store: 1,022 at h1 and 1 at each of the \
             96 acknowledgements"
        );
        let store = memory.record_store();
        assert_eq!(
            store.commits(),
            97,
            "one cursor commit and twelve chunks a source, each ending with one empty chunk"
        );
        let events = store.scan(RecordKind::Event).expect("the events read");
        assert_eq!(events.len(), 1_920);
        let mut placed: BTreeMap<CompartmentId, usize> = BTreeMap::new();
        for row in events {
            let Record::Event(event) = row.into_record() else {
                panic!("an event scan returns events");
            };
            *placed.entry(event.compartment).or_default() += 1;
        }
        let expected: BTreeMap<CompartmentId, usize> = workload
            .scopes
            .iter()
            .map(|&scope| (CompartmentId::of(scope), 480))
            .collect();
        assert_eq!(
            placed, expected,
            "each compartment holds two sources' events"
        );
        for (source, id) in workload.sources.iter().enumerate() {
            let cursor = store
                .get(&Key::SourceCursor(id.clone()))
                .expect("the cursor reads");
            let Some(Record::SourceCursor(cursor)) = cursor.map(|row| row.into_record()) else {
                panic!("source {source} has a cursor");
            };
            let scope = workload.scopes[source / 2];
            assert_eq!(cursor.scope, scope);
            assert_eq!(cursor.compartment, CompartmentId::of(scope));
            assert_eq!(cursor.stale_after_ms, 3_600_000);
            assert_eq!(
                memory.intake().acked(id),
                Position::new(320).expect("a position")
            );
        }
    }

    #[test]
    fn the_age_stays_inside_the_host_bounds() {
        let cases = [
            (millis([0, 10, 50]), [1, 20, 1], 20),
            (millis([0, 10, 50]), [1, 37, 1], 37),
            (millis([0, 10, 50]), [1, 53, 1], 53),
            (millis([0, 10, 50]), [1, 60, 1], 60),
        ];
        for (hosts, steps, age) in cases {
            let memory = InMemoryPorts::new(burst::SEED);
            let reading = timed(&memory, &workload(), hosts, steps, 0, &|_| {});
            let refused = Error::Age {
                age: Duration::from_millis(age),
                low: Duration::from_millis(38),
                high: Duration::from_millis(52),
            };
            assert_eq!(reading, Err(refused), "an age of {age} ms");
        }
        let accepted = [
            (millis([0, 10, 50]), [1, 38, 1], 0.038),
            (millis([0, 10, 50]), [1, 52, 1], 0.052),
            (millis([0, 0, 50]), [1, 50, 1], 0.05),
            (millis([0, 50, 50]), [1, 20, 1], 0.02),
        ];
        for (hosts, steps, age) in accepted {
            let memory = InMemoryPorts::new(burst::SEED);
            let reading = timed(&memory, &workload(), hosts, steps, 0, &|_| {});
            let reading = reading.expect("an age on or inside the bounds gives a reading");
            assert_eq!(reading.oldest_pending_age, age, "{hosts:?} and {steps:?}");
        }
    }

    #[test]
    fn the_host_readings_span_time_in_order() {
        for hosts in [millis([5, 5, 5]), millis([5, 4, 6]), millis([5, 6, 4])] {
            let memory = InMemoryPorts::new(burst::SEED);
            let reading = timed(&memory, &workload(), hosts, [1, 1, 1], 0, &|_| {});
            assert_eq!(reading, Err(Error::Interval), "{hosts:?}");
        }
        let wide = [
            Duration::ZERO,
            Duration::MAX - Duration::from_millis(1),
            Duration::MAX,
        ];
        let memory = InMemoryPorts::new(burst::SEED);
        let reading = timed(&memory, &workload(), wide, [1, 1, 1], 0, &|_| {})
            .expect("the widest host interval gives a reading");
        assert!(reading.burst_intake.is_finite() && reading.burst_intake > 0.0);
        assert_eq!(reading.oldest_pending_age, 0.001);
    }

    #[test]
    fn a_workload_outside_the_driver_shape_makes_no_push() {
        let whole = workload();
        let mut far = whole.clone();
        far.deliveries[1].source = SOURCES;
        let mut late = whole.clone();
        late.deliveries.retain(|delivery| delivery.source != 0);
        let mut empty = whole.clone();
        empty.deliveries.clear();
        let mut alias = whole.clone();
        alias.sources[7] = alias.sources[6].clone();
        let mut apart = whole;
        apart.sources[6] = apart.sources[3].clone();
        let cases = [
            (far, Error::Source { delivery: 1 }),
            (late, Error::Start),
            (empty, Error::Start),
            (alias, Error::Alias { slot: 7 }),
            (apart, Error::Alias { slot: 6 }),
        ];
        for (workload, refused) in cases {
            let memory = InMemoryPorts::new(burst::SEED);
            let pushes = Cell::new(0_usize);
            let push = |source: &SourceId, arrival: &Arrival| {
                pushes.set(pushes.get() + 1);
                Ok(memory.intake().push(source, arrival.clone()))
            };
            let reading = burst::drive(&memory.ports(), &workload, &push, &Duration::default);
            assert_eq!(reading, Err(refused.clone()));
            assert_eq!(pushes.get(), 0, "{refused:?} comes before the first push");
        }
    }

    #[test]
    fn a_push_that_fails_once_gives_no_reading() {
        let workload = workload();
        let memory = InMemoryPorts::new(burst::SEED);
        let pushes = Cell::new(0_usize);
        let refused = PortError::new(PortErrorKind::Unavailable, "the push failed once");
        let push = |source: &SourceId, arrival: &Arrival| {
            pushes.set(pushes.get() + 1);
            if pushes.get() == 1_000 {
                return Err(refused.clone());
            }
            Ok(memory.intake().push(source, arrival.clone()))
        };
        let reading = burst::drive(&memory.ports(), &workload, &push, &Duration::default);
        assert_eq!(reading, Err(Error::Push(refused.clone())));
        assert_eq!(pushes.get(), 1_000, "the run ends at the failed push");
        let store = memory.record_store();
        for kind in [RecordKind::Event, RecordKind::SourceCursor] {
            let rows = store.scan(kind).expect("the store reads");
            assert!(
                rows.is_empty(),
                "the run wrote no {kind:?} after the failed push"
            );
        }
    }

    #[test]
    fn error_texts_name_their_call_and_hold_no_key() {
        let source = SourceId::new("burst-sentinel-7f3a").expect("a source id");
        let key = Key::SourceCursor(source);
        let texts = [
            Error::Cursors(CommitError::Conflict(key.clone())).to_string(),
            Error::Intake(KernelError::NotFound(key.clone())).to_string(),
            Error::Health(KernelError::NotFound(key)).to_string(),
        ];
        for text in &texts {
            assert!(!text.contains("sentinel"), "{text}");
        }
        assert_ne!(texts[1], texts[2], "intake and health print apart");
        assert!(texts[1].starts_with("an intake call"), "{}", texts[1]);
        assert!(texts[2].starts_with("a health call"), "{}", texts[2]);
        assert_eq!(
            texts,
            [
                "the commit of the cursors met a conflict",
                "an intake call found a record of the source absent",
                "a health call found a record of the source absent",
            ],
            "each text names its call and its kind alone"
        );
        let at = Timestamp::from_millis(1_700_000_000_123);
        let absent = [
            Key::Task(TaskId::mint(at, 0x5e17_1e7a).expect("a task id")),
            Key::Event(EventId::mint(at, 0x5e17_1e7b).expect("an event id")),
            Key::SourceCursor(SourceId::new("another-source-91c4").expect("a source id")),
        ];
        for key in absent {
            for (error, exact) in [
                (
                    Error::Intake(KernelError::NotFound(key.clone())),
                    "an intake call found a record of the source absent",
                ),
                (
                    Error::Health(KernelError::NotFound(key.clone())),
                    "a health call found a record of the source absent",
                ),
            ] {
                assert_eq!(error.to_string(), exact, "an absent {key:?}");
            }
        }
        let fenced = TaskId::mint(Timestamp::from_millis(1_800_000_000_000), 7).expect("a task id");
        let later = TaskId::mint(at, u128::MAX).expect("a task id");
        let first = TaskId::mint(Timestamp::from_millis(0), 0).expect("a task id");
        for (error, exact) in [
            (CommitError::Fenced(fenced), "a fence"),
            (CommitError::Fenced(later), "a fence"),
            (CommitError::Fenced(first), "a fence"),
            (CommitError::Invalid, "an invalid transaction"),
            (CommitError::Unavailable, "an unavailable store"),
        ] {
            let text = Error::Cursors(error).to_string();
            assert_eq!(text, format!("the commit of the cursors met {exact}"));
        }
        for (error, exact) in [
            (
                Error::Intake(KernelError::Unavailable),
                "an intake call failed",
            ),
            (
                Error::Health(KernelError::Unavailable),
                "a health call failed",
            ),
        ] {
            assert_eq!(error.to_string(), format!("{exact}: a port is unavailable"));
        }
        let kinds = [
            (PortErrorKind::Unavailable, "unavailable"),
            (PortErrorKind::Refused, "refused"),
            (PortErrorKind::OutcomeUnknown, "outcome unknown"),
        ];
        let long = "spool.db: disk I/O error at /srv/private/".repeat(40);
        let details = [
            "burst-sentinel-7f3a",
            "",
            "/srv/private/spool.db",
            "a detail\nof two lines",
            long.as_str(),
        ];
        let cases = kinds
            .iter()
            .flat_map(|&kind| details.iter().map(move |&detail| (kind, detail)));
        for ((kind, named), detail) in cases {
            let port = PortError::new(kind, detail);
            for (error, call, exact) in [
                (Error::Push(port.clone()), "a push failed", "a push failed"),
                (
                    Error::Clock(port.clone()),
                    "before the cursors' commit",
                    "the store's clock failed before the cursors' commit",
                ),
                (
                    Error::Read(port.clone()),
                    "read of an acknowledgement",
                    "the read of an acknowledgement failed",
                ),
                (
                    Error::End(port),
                    "after the last intake",
                    "the store's clock failed after the last intake",
                ),
            ] {
                let text = error.to_string();
                assert!(text.contains(call) && !text.contains("sentinel"), "{text}");
                assert_eq!(
                    text,
                    format!("{exact}: {named}"),
                    "the call and the kind alone, whatever the detail: {detail:?}"
                );
            }
        }
    }

    fn pushing(
        memory: &InMemoryPorts,
        lift: u64,
    ) -> impl Fn(&SourceId, &Arrival) -> Result<Position, PortError> {
        move |source: &SourceId, arrival: &Arrival| {
            let at = memory.intake().push(source, arrival.clone());
            Ok(Position::new(at.get() + lift).expect("a position"))
        }
    }

    /// The push of delivery `at` reaches the intake `copies` times; every other push reaches it once.
    fn copying(
        memory: &InMemoryPorts,
        at: usize,
        copies: usize,
    ) -> impl Fn(&SourceId, &Arrival) -> Result<Position, PortError> {
        let calls = Cell::new(0_usize);
        move |source: &SourceId, arrival: &Arrival| {
            let copies = if calls.replace(calls.get() + 1) == at {
                copies
            } else {
                1
            };
            let mut last = Position::START;
            for _ in 0..copies {
                last = memory.intake().push(source, arrival.clone());
            }
            Ok(last)
        }
    }

    /// `unrepeated` returns the first slot in `1..end - 1` that holds a distinct delivery which no delivery
    /// before `end` repeats.
    fn unrepeated(workload: &Workload, end: usize) -> usize {
        assert!(end <= SLOTS, "the slots before {end} are source 0's");
        let slots = &workload.deliveries[..end];
        (1..end - 1)
            .find(|&slot| {
                slots[slot].repeats.is_none() && slots.iter().all(|d| d.repeats != Some(slot))
            })
            .expect("source 0 holds a distinct slot with no repeat")
    }

    #[test]
    fn each_check_refuses_a_reading() {
        let host = Cell::new(0_u64);
        let tick = || {
            host.set(host.get() + 10);
            Duration::from_millis(host.get())
        };

        let whole = workload();
        let lost = unrepeated(&whole, SLOTS);
        for (at, copies, stored, duplicates) in [(1, 2, 1_920, 641), (lost, 0, 1_919, 640)] {
            let memory = InMemoryPorts::new(burst::SEED);
            let push = copying(&memory, at, copies);
            let reading = burst::drive(&memory.ports(), &whole, &push, &tick);
            let counts = Error::Counts { stored, duplicates };
            assert_eq!(reading, Err(counts), "delivery {at} pushed {copies} times");
        }

        let mut prefix = workload();
        prefix.deliveries.truncate(64);
        let astray = unrepeated(&prefix, 64);
        let memory = InMemoryPorts::new(burst::SEED);
        let calls = Cell::new(0_usize);
        let push = |source: &SourceId, arrival: &Arrival| {
            let source = if calls.replace(calls.get() + 1) == astray {
                &prefix.sources[5]
            } else {
                source
            };
            Ok(memory.intake().push(source, arrival.clone()))
        };
        let reading = burst::drive(&memory.ports(), &prefix, &push, &tick);
        assert_eq!(
            reading,
            Err(Error::Undelivered { source: 5 }),
            "delivery {astray} of a prefix in source 0 went to source 5"
        );

        let memory = InMemoryPorts::new(burst::SEED);
        let late = |call: usize| {
            if call == 2 {
                let arrival = prefix.deliveries[astray].arrival.clone();
                memory.intake().push(&prefix.sources[5], arrival);
            }
        };
        let reading = timed(&memory, &prefix, millis([0, 10, 50]), [1, 45, 1], 0, &late);
        assert_eq!(
            reading,
            Err(Error::Undelivered { source: 5 }),
            "a push reached source 5 at h2, after its take-in"
        );

        let mut miscounted = workload();
        let slot = (1..SLOTS)
            .find(|&slot| miscounted.deliveries[slot].repeats.is_none())
            .expect("source 0 holds a second distinct slot");
        miscounted.deliveries[slot].repeats = Some(0);
        let memory = InMemoryPorts::new(burst::SEED);
        let reading = burst::drive(&memory.ports(), &miscounted, &pushing(&memory, 0), &tick);
        let counts = Error::Counts {
            stored: 1_920,
            duplicates: 640,
        };
        assert_eq!(reading, Err(counts));

        let memory = InMemoryPorts::new(burst::SEED);
        let reading = burst::drive(&memory.ports(), &workload(), &pushing(&memory, 1), &tick);
        assert_eq!(reading, Err(Error::Position { source: 0 }));

        let whole = workload();
        let memory = InMemoryPorts::new(burst::SEED);
        let id = whole.sources[3].clone();
        let scope = whole.scopes[1];
        let at = Timestamp::from_millis(1_800_000_000_000);
        let cursor = SourceCursor::new(id.clone(), 1, scope, CompartmentId::of(scope), at);
        let early = Transaction::new().put(Record::SourceCursor(cursor), Expect::Absent);
        memory
            .record_store()
            .commit(early)
            .expect("the early cursor commits");
        let reading = burst::drive(&memory.ports(), &whole, &pushing(&memory, 0), &tick);
        let conflict = Error::Cursors(CommitError::Conflict(Key::SourceCursor(id)));
        assert_eq!(reading, Err(conflict));
    }

    #[test]
    fn an_acknowledgement_that_goes_astray_refuses_a_reading() {
        type Rule = Box<dyn Fn(&SourceId, Position) -> Option<Position> + Send + Sync>;
        let whole = workload();
        let [short, end, past] = [319, 320, 321].map(|at| Position::new(at).expect("a position"));
        let [lost, behind, ahead] = [3, 5, 6].map(|source| whole.sources[source].clone());
        let ends = AtomicUsize::new(0);
        let rules: [(usize, &str, Rule); 3] = [
            (
                3,
                "every acknowledgement is lost",
                Box::new(move |source, through| (*source != lost).then_some(through)),
            ),
            (
                5,
                "the acknowledgements stop one position short of the last push",
                Box::new(move |source, through| {
                    let last = *source == behind && through == end;
                    Some(if last { short } else { through })
                }),
            ),
            (
                6,
                "the acknowledgement behind the empty chunk runs one position past the last push",
                Box::new(move |source, through| {
                    let last = *source == ahead
                        && through == end
                        && ends.fetch_add(1, Ordering::Relaxed) == 1;
                    Some(if last { past } else { through })
                }),
            ),
        ];
        for (source, what, rule) in rules {
            let memory = Arc::new(InMemoryPorts::new(burst::SEED));
            let ports = acks(&memory, 0, rule);
            let hosts = millis([0, 10, 50]);
            let reading = timed_over(&memory, &ports, &whole, hosts, [1, 45, 1], 0, &|_| {});
            assert_eq!(
                reading,
                Err(Error::Unacknowledged { source }),
                "source {source}: {what}"
            );
        }
    }

    fn stray(whole: &Workload) -> Transaction {
        let at = Timestamp::from_millis(1_800_000_000_000);
        let key = DeliveryKey::new("burst-earlier-delivery").expect("a delivery key");
        let event = Event::new(
            EventId::mint(at, 7).expect("an event id"),
            DeliveryId::new(whole.sources[0].clone(), key),
            EventKind::new("earlier").expect("an event kind"),
            ContentHash::of(b"earlier"),
            whole.scopes[0],
            CompartmentId::of(whole.scopes[0]),
            at,
        );
        Transaction::new().put(Record::Event(event), Expect::Absent)
    }

    #[test]
    fn an_earlier_pending_event_refuses_a_reading() {
        let whole = workload();
        let memory = InMemoryPorts::new(burst::SEED);
        memory
            .record_store()
            .commit(stray(&whole))
            .expect("the earlier event commits");
        let reading = timed(&memory, &whole, millis([0, 10, 50]), [1, 45, 1], 0, &|_| {});
        let refused = Error::Pending {
            source: 0,
            pending: 241,
            stored: 240,
        };
        assert_eq!(reading, Err(refused));
    }

    #[test]
    fn the_health_answers_follow_the_last_host_reading() {
        let whole = workload();
        let memory = InMemoryPorts::new(burst::SEED);
        let at_h2 = |call: usize| {
            if call == 2 {
                let late = memory.record_store().commit(stray(&whole));
                late.expect("the event commits at h2");
            }
        };
        let reading = timed(&memory, &whole, millis([0, 10, 50]), [1, 45, 1], 0, &at_h2);
        let refused = Error::Pending {
            source: 0,
            pending: 241,
            stored: 240,
        };
        assert_eq!(
            reading,
            Err(refused),
            "a health answer read after h2 counts an event committed at h2"
        );
    }

    #[test]
    fn line_prints_a_whole_burst_alone() {
        let whole = Reading {
            stored: 1_920,
            duplicates: 640,
            burst_intake: 533.25,
            oldest_pending_age: 3.541,
        };
        assert_eq!(
            burst::line("burst_intake", &whole).as_deref(),
            Some(r#"tod-measure {"measure": "burst_intake", "value": 533.25}"#)
        );
        assert_eq!(
            burst::line("oldest_pending_age", &whole).as_deref(),
            Some(r#"tod-measure {"measure": "oldest_pending_age", "value": 3.541}"#)
        );
        assert_eq!(burst::line("hot_bytes", &whole), None);
        for value in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            let readings = [
                Reading {
                    burst_intake: value,
                    ..whole
                },
                Reading {
                    oldest_pending_age: value,
                    ..whole
                },
            ];
            for (measure, reading) in burst::MEASURES.into_iter().zip(readings) {
                assert_eq!(burst::line(measure, &reading), None, "{measure} at {value}");
            }
        }
        let part = [
            Reading {
                stored: 1_919,
                ..whole
            },
            Reading {
                duplicates: 639,
                ..whole
            },
            Reading {
                stored: 1_921,
                ..whole
            },
            Reading {
                duplicates: 641,
                ..whole
            },
        ];
        for reading in part {
            for measure in burst::MEASURES {
                assert_eq!(
                    burst::line(measure, &reading),
                    None,
                    "{measure} of {reading:?}"
                );
            }
        }
    }

    #[cfg(feature = "intake-spool")]
    mod disk {
        use std::collections::BTreeMap;
        use std::ffi::OsString;
        use std::fs::{self, DirBuilder, File, Permissions};
        use std::io::{self, ErrorKind, Write};
        use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, symlink};
        use std::path::{Path, PathBuf};
        use std::process::{Command, ExitCode};
        use std::time::{Duration, SystemTime, UNIX_EPOCH};

        use tod::burst::{self, Error, Filled, Workload};
        use tod::stores::{Place, Scratch, Unremoved};
        use tod_core::ports::blob_store::BlobStore;
        use tod_core::ports::intake::Intake;
        use tod_core::ports::record_store::{Record, RecordKind, RecordStore};
        use tod_core::records::{CompartmentId, ContentHash, Key, Position, SourceId};
        use tod_intake_spool::{IntakeSpool, OpenError};
        use tod_kernel::KernelError;

        use super::{hex, workload};

        /// `burst::remove` reports the failing path's `Place` in `Unremoved`.
        const RECORD_FILE: Place = Place::Named(4);
        const LAYOUT_FILE: Place = Place::Named(5);
        const SPOOL_DIR: Place = Place::Named(7);

        const PREFIX_STORED: usize = 54;
        const PREFIX_REPEATED: usize = 10;

        fn prefix() -> Workload {
            let mut prefix = workload();
            prefix.deliveries.truncate(64);
            prefix
        }

        /// `unfill` removes the spool and stores that `burst::on_disk` created under `run` for `workload`.
        fn unfill(scratch: &Scratch, run: &Path, workload: &Workload) {
            let spool = run.join("spool");
            let base = tod_intake_spool::FILE_NAME;
            let mut files = vec![spool.join(base)];
            files
                .extend(["-wal", "-shm", "-journal"].map(|end| spool.join(format!("{base}{end}"))));
            files.push(spool.join(tod_intake_spool::LOCK_FILE));
            scratch
                .remove(&files, &[spool])
                .expect("the spool's names are removed");
            let compartments = workload.scopes.map(CompartmentId::of);
            scratch
                .remove_stores(&run.join("stores"), &compartments)
                .expect("the stores' names are removed");
        }

        /// `emptied` returns the prefix's `Filled` with `run`'s directory empty.
        fn emptied(run: Scratch, prefix: &Workload) -> Filled {
            let (_, filled) =
                burst::on_disk(run, prefix).expect("the prefix's take-in passes the checks");
            let run = filled.scratch();
            unfill(run, run.path(), prefix);
            assert!(
                names(run.path()).is_empty(),
                "the run's directory holds nothing"
            );
            filled
        }

        fn private(dir: &Path) {
            DirBuilder::new()
                .mode(0o700)
                .create(dir)
                .expect("the directory is new");
            fs::set_permissions(dir, Permissions::from_mode(0o700)).expect("the mode is 0700");
        }

        fn scratch(label: &str) -> Scratch {
            Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), label)
                .expect("a new scratch directory")
        }

        fn run_in(case: &Scratch, name: &str) -> (Scratch, PathBuf) {
            let run = Scratch::new(case.path(), name).expect("a new run directory");
            let dir = run.path().to_path_buf();
            (run, dir)
        }

        /// `close` removes the case's own directory after the case has removed its contents by name.
        fn close(case: &Scratch) {
            let dir = case.path().to_path_buf();
            case.remove(&[], std::slice::from_ref(&dir))
                .expect("the case's directory is removed");
            assert!(!dir.exists(), "the case's directory is gone");
        }

        fn plant(file: &Path) {
            fs::write(file, b"sentinel").expect("the sentinel is written");
            fs::set_permissions(file, Permissions::from_mode(0o600)).expect("the mode is 0600");
        }

        fn planted(file: &Path) -> bool {
            fs::read(file).is_ok_and(|bytes| bytes == b"sentinel")
        }

        fn names(dir: &Path) -> Vec<OsString> {
            let entries = fs::read_dir(dir).expect("the directory lists");
            entries
                .map(|entry| entry.expect("an entry").file_name())
                .collect()
        }

        fn sorted(dir: &Path) -> Vec<OsString> {
            let mut found = names(dir);
            found.sort();
            found
        }

        fn mode(path: &Path) -> u32 {
            let found = fs::symlink_metadata(path).expect("the name reads");
            found.permissions().mode() & 0o7777
        }

        fn tree(run: &Path) -> Vec<(PathBuf, u32, Option<Vec<u8>>)> {
            let stores = run.join("stores");
            let dirs = [
                run.to_path_buf(),
                run.join("spool"),
                stores.join("records"),
                stores.join("blobs"),
                stores,
            ];
            let mut found = vec![(run.to_path_buf(), mode(run), None)];
            for dir in dirs.iter().filter(|dir| dir.is_dir()) {
                for name in sorted(dir) {
                    let path = dir.join(name);
                    let (mode, bytes) = (mode(&path), fs::read(&path).ok());
                    found.push((path, mode, bytes));
                }
            }
            found
        }

        /// Creating or removing an entry in `dir` advances its modification time beyond the timestamp `aged`
        /// returns.
        fn aged(dir: &Path) -> SystemTime {
            let past = UNIX_EPOCH + Duration::from_secs(1_000_000_000);
            let handle = File::open(dir).expect("the directory opens");
            handle
                .set_modified(past)
                .expect("the directory's time is set");
            past
        }

        fn modified(dir: &Path) -> SystemTime {
            let found = fs::symlink_metadata(dir).expect("the directory reads");
            found.modified().expect("the directory's time reads")
        }

        /// `Looking` observes the run directory before cleanup, while the benchmark writes the measurement line.
        /// `Looking` skips the scratch entry named by `held`.
        struct Looking<'a> {
            scratch: &'a Path,
            held: Option<&'a str>,
            runs: Vec<(String, u32, Vec<OsString>)>,
            stamps: Option<Stamps>,
            bytes: Vec<u8>,
        }

        impl<'a> Looking<'a> {
            fn new(scratch: &'a Path, held: Option<&'a str>) -> Self {
                Self {
                    scratch,
                    held,
                    runs: Vec::new(),
                    stamps: None,
                    bytes: Vec::new(),
                }
            }
        }

        impl Write for Looking<'_> {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                for name in names(self.scratch) {
                    if self.held.is_some_and(|held| name == held) {
                        continue;
                    }
                    let run = self.scratch.join(&name);
                    let mode = fs::symlink_metadata(&run)?.permissions().mode() & 0o7777;
                    let mut blobs = names(&run.join("stores").join("blobs"));
                    blobs.sort();
                    let seen = (name.to_string_lossy().into_owned(), mode, blobs);
                    if !self.runs.contains(&seen) {
                        self.runs.push(seen);
                    }
                    if self.stamps.is_none() {
                        self.stamps = Some(stamps(&run));
                    }
                }
                self.bytes.extend_from_slice(bytes);
                Ok(bytes.len())
            }

            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }

        /// `Stamps` captures record-store timestamps in milliseconds during the measurement write: the cursors'
        /// earliest creation time, the oldest event time, the latest cursor check, and the store's `now`.
        #[derive(Debug, Clone, Copy)]
        struct Stamps {
            created: u64,
            oldest: u64,
            checked: u64,
            now: u64,
        }

        fn stamps(run: &Path) -> Stamps {
            let stores = tod::stores::open(&run.join("stores"))
                .expect("the run's stores reopen at the write of the line");
            let records = &stores.records;
            let events = records.scan(RecordKind::Event).expect("the events read");
            assert_eq!(
                events.len(),
                burst::STORED,
                "the run stored the whole burst"
            );
            let mut oldest = u64::MAX;
            for row in events {
                let Record::Event(event) = row.into_record() else {
                    panic!("an event scan returns events");
                };
                oldest = oldest.min(event.created_at.as_millis());
            }
            let cursors = records
                .scan(RecordKind::SourceCursor)
                .expect("the cursors read");
            assert_eq!(cursors.len(), burst::SOURCES, "one cursor a source");
            let (mut created, mut checked) = (u64::MAX, 0);
            for row in cursors {
                let Record::SourceCursor(cursor) = row.into_record() else {
                    panic!("a cursor scan returns cursors");
                };
                created = created.min(cursor.created_at.as_millis());
                let at = cursor.checked_at.expect("the take-in checked each cursor");
                checked = checked.max(at.as_millis());
            }
            let now = records.now().expect("the store's clock reads").as_millis();
            Stamps {
                created,
                oldest,
                checked,
                now,
            }
        }

        fn hold(measure: &str, value: f64, at: Stamps) {
            match measure {
                "oldest_pending_age" => {
                    let age = value * 1_000.0;
                    assert!(
                        (age - age.round()).abs() < 1e-6,
                        "the age counts whole milliseconds: {value}"
                    );
                    let (low, high) = (at.checked - at.oldest, at.now - at.oldest);
                    assert!(
                        (low as f64..=high as f64).contains(&age.round()),
                        "the printed age of {age} ms lies outside the run's {low} to {high} ms: {at:?}"
                    );
                }
                "burst_intake" => {
                    let interval = burst::STORED as f64 * 1_000.0 / value;
                    let low = (at.checked - at.oldest) as f64 - 2.0;
                    let high = (at.now - at.created) as f64 + 2.0;
                    assert!(
                        (low..=high).contains(&interval),
                        "the printed rate gives {interval} ms for the take-in, outside the run's {low} to {high} \
                         ms: {at:?}"
                    );
                }
                _ => panic!("a measure of the burst: {measure}"),
            }
        }

        fn one_line(bytes: Vec<u8>, measure: &str) -> f64 {
            let text = String::from_utf8(bytes).expect("the line is text");
            let head = format!(r#"tod-measure {{"measure": "{measure}", "value": "#);
            let value = text
                .strip_prefix(&head)
                .and_then(|rest| rest.strip_suffix("}\n"))
                .unwrap_or_else(|| panic!("one line of the measure: {text:?}"));
            let value: f64 = value.parse().expect("the value is a number");
            assert!(value.is_finite() && value > 0.0, "{value}");
            value
        }

        #[test]
        fn a_whole_burst_under_an_empty_root_writes_beside_its_one_run() {
            let case = scratch("burst-alone");
            let mut out = Looking::new(case.path(), None);
            let exit = burst::bench_into("oldest_pending_age", case.path(), &mut out);
            assert_eq!(exit, ExitCode::SUCCESS);
            let value = one_line(out.bytes, "oldest_pending_age");
            let stamps = out.stamps.expect("the line is written beside the run");
            hold("oldest_pending_age", value, stamps);
            let [(name, mode, blobs)] = &out.runs[..] else {
                panic!(
                    "the line is written beside one run directory: {:?}",
                    out.runs
                );
            };
            let head = format!("oldest_pending_age-0-{}-", std::process::id());
            let tail = name.strip_prefix(&head).unwrap_or_else(|| {
                panic!("the measure, the seed and the process id name the run: {name}")
            });
            let parts: Vec<&str> = tail.split('-').collect();
            assert!(
                parts.len() == 2
                    && parts
                        .iter()
                        .all(|part| !part.is_empty()
                            && part.bytes().all(|byte| byte.is_ascii_digit())),
                "the time in nanoseconds and a count end the name: {name}"
            );
            assert_eq!(*mode, 0o700, "the run's directory is its owner's alone");
            for scope in workload().scopes {
                let file = OsString::from(format!("{}.db", hex(&scope.to_bytes())));
                assert!(
                    blobs.contains(&file),
                    "the blob store holds seed 0's compartment {file:?}: {blobs:?}"
                );
            }
            assert!(
                names(case.path()).is_empty(),
                "the bench removed the run it made"
            );
            close(&case);
        }

        #[test]
        fn a_whole_burst_writes_one_line_and_removes_its_run() {
            let case = scratch("burst-whole");
            let prefix = prefix();
            let beside =
                Scratch::new(case.path(), "oldest_pending_age-0").expect("a new run directory");
            let (_, beside) =
                burst::on_disk(beside, &prefix).expect("the prefix's take-in passes the checks");
            let earlier = beside.scratch().path();
            let earlier_name = earlier.file_name().expect("the run's name");
            let earlier_name = earlier_name.to_string_lossy().into_owned();
            let mut out = Looking::new(case.path(), Some(&earlier_name));
            let exit = burst::bench_into("oldest_pending_age", case.path(), &mut out);
            assert_eq!(exit, ExitCode::SUCCESS);
            let value = one_line(out.bytes, "oldest_pending_age");
            let stamps = out.stamps.expect("the line is written beside the run");
            hold("oldest_pending_age", value, stamps);
            let [(name, mode, blobs)] = &out.runs[..] else {
                panic!(
                    "the line is written beside one run directory: {:?}",
                    out.runs
                );
            };
            let head = format!("oldest_pending_age-0-{}-", std::process::id());
            let tail = name.strip_prefix(&head).unwrap_or_else(|| {
                panic!("the measure, the seed and the process id name the run: {name}")
            });
            let parts: Vec<&str> = tail.split('-').collect();
            assert!(
                parts.len() == 2
                    && parts
                        .iter()
                        .all(|part| !part.is_empty()
                            && part.bytes().all(|byte| byte.is_ascii_digit())),
                "the time in nanoseconds and a count end the name: {name}"
            );
            assert_eq!(*mode, 0o700, "the run's directory is its owner's alone");
            for scope in workload().scopes {
                let file = OsString::from(format!("{}.db", hex(&scope.to_bytes())));
                assert!(
                    blobs.contains(&file),
                    "the blob store holds seed 0's compartment {file:?}: {blobs:?}"
                );
            }
            assert_eq!(
                names(case.path()),
                [earlier_name.as_str()],
                "the bench removed the run it made and no other"
            );
            holds(earlier, &prefix);
            burst::remove(&beside).expect("the earlier run is removed by its own value");
            assert!(
                names(case.path()).is_empty(),
                "the bench removed the run it made"
            );
            close(&case);
        }

        #[test]
        fn a_bench_refuses_a_run_directory_it_cannot_make_new() {
            let case = scratch("burst-unmade");
            let root = case.path().join("scratch");
            plant(&root);
            let past = aged(case.path());
            let mut out = Vec::new();
            let exit = burst::bench_into("burst_intake", &root, &mut out);
            assert_eq!(exit, ExitCode::FAILURE);
            assert!(out.is_empty(), "a refused bench writes no line");
            assert_eq!(
                names(case.path()),
                ["scratch"],
                "the bench made nothing beside the file"
            );
            assert_eq!(
                modified(case.path()),
                past,
                "the bench made and removed no name beside the file"
            );
            assert!(
                planted(&root),
                "the file at the scratch root keeps its bytes"
            );
            assert_eq!(mode(&root), 0o600, "the file keeps its mode");
            let made = Scratch::new(&case.path().join("absent"), "burst_intake-0");
            assert_eq!(
                made.err().map(|error| error.kind()),
                Some(ErrorKind::NotFound),
                "a run directory is made by a call that makes no directory above it"
            );
            assert_eq!(
                (names(case.path()), modified(case.path())),
                (vec![OsString::from("scratch")], past),
                "the refused creation made nothing"
            );
            case.remove(&[root], &[]).expect("the file is removed");
            close(&case);
        }

        /// The test pads the parent path to exercise a drive failure after spool and record-store setup.
        #[test]
        fn a_bench_whose_drive_fails_writes_no_line_and_keeps_its_run() {
            const RUN: usize = 470;
            let workload = workload();
            let case = scratch("burst-failed");
            let resolved = fs::canonicalize(case.path()).expect("the case's directory resolves");
            let named = case.path().file_name().expect("the case's name").len();
            let fill = (RUN - 1 - (named + 2))
                .checked_sub(resolved.as_os_str().len())
                .filter(|fill| (4..=500).contains(fill))
                .unwrap_or_else(|| panic!("the case's directory leaves no room: {resolved:?}"));
            let outer = case.path().join("d".repeat(fill / 2 - 1));
            let root = outer.join("d".repeat(fill - fill / 2 - 1));
            for dir in [&outer, &root] {
                private(dir);
            }
            let mut out = Vec::new();
            let exit = burst::bench_into("burst_intake", &root, &mut out);
            assert_eq!(exit, ExitCode::FAILURE, "a failed drive fails the bench");
            assert!(out.is_empty(), "a failed drive writes no line");
            let [name] = &names(&root)[..] else {
                panic!("the bench made one run directory");
            };
            let run = root.join(name);
            let length = fs::canonicalize(&run).expect("the run resolves");
            let length = length.as_os_str().len();
            assert!(
                (463..=478).contains(&length),
                "the run's resolved path holds {length} bytes"
            );
            let head = format!("burst_intake-0-{}-", std::process::id());
            assert!(name.to_string_lossy().starts_with(&head), "{name:?}");
            stopped(&run, &workload);
            unfill(&case, &run, &workload);
            case.remove(&[], &[run])
                .expect("the bench's run directory is removed");

            let again = Scratch::new(&root, "burst_intake-0").expect("a new run directory");
            let run = again.path().to_path_buf();
            let length = fs::canonicalize(&run).expect("the run resolves");
            let length = length.as_os_str().len();
            assert!(
                (463..=478).contains(&length),
                "the second run's resolved path holds {length} bytes"
            );
            assert_eq!(
                burst::on_disk(again, &workload).err(),
                Some(Error::Intake(KernelError::Unavailable)),
                "the drive fails at the first chunk's intake call"
            );
            stopped(&run, &workload);
            unfill(&case, &run, &workload);
            case.remove(&[], &[run, root, outer])
                .expect("the run's directory and the case's root are removed");
            close(&case);
        }

        fn stopped(run: &Path, workload: &Workload) {
            assert_eq!(sorted(run), ["spool", "stores"], "the failed run stays");
            let stores = run.join("stores");
            let compartment = format!("{}.db", hex(&workload.scopes[0].to_bytes()));
            assert_eq!(
                sorted(&stores.join("blobs")),
                [OsString::from(compartment), OsString::from("LAYOUT")],
                "the take-in reached compartment 0's file"
            );
            let opened = tod::stores::open(&stores).expect("the failed run's stores reopen");
            let events = opened.records.scan(RecordKind::Event);
            assert_eq!(events.map(|rows| rows.len()), Ok(0), "no chunk committed");
            let cursors = opened.records.scan(RecordKind::SourceCursor);
            let cursors = cursors.map(|rows| rows.len());
            assert_eq!(cursors, Ok(burst::SOURCES), "the cursors' commit stands");
            let spool = IntakeSpool::open(&run.join("spool")).expect("the spool reopens");
            let apart = SourceId::new("burst-source-apart").expect("a source id");
            let base = spool.last(&apart).expect("a source with no append reads");
            for source in &workload.sources {
                let acked = spool.acked(source).expect("the acknowledgement reads");
                let last = spool.last(source).expect("the last position reads");
                assert_eq!(
                    last.get(),
                    acked.get() + 320,
                    "{source:?}: 320 appends, none acknowledged"
                );
                assert_eq!(
                    acked, base,
                    "{source:?}: the acknowledgement stands where a source with no append stands"
                );
            }
        }

        #[test]
        fn a_bench_leaves_a_directory_at_its_name_and_makes_a_new_one() {
            let case = scratch("burst-exists");
            let held = case.path().join("burst_intake-0");
            private(&held);
            let sentinel = held.join("sentinel");
            plant(&sentinel);
            let mut out = Looking::new(case.path(), Some("burst_intake-0"));
            let exit = burst::bench_into("burst_intake", case.path(), &mut out);
            assert_eq!(exit, ExitCode::SUCCESS);
            let value = one_line(out.bytes, "burst_intake");
            let stamps = out.stamps.expect("the line is written beside the run");
            hold("burst_intake", value, stamps);
            assert_eq!(
                out.runs.len(),
                1,
                "one run beside the directory: {:?}",
                out.runs
            );
            assert_eq!(
                names(case.path()),
                ["burst_intake-0"],
                "the bench removed its own run and left the directory it met"
            );
            assert_eq!(
                names(&held),
                ["sentinel"],
                "the bench made nothing in the directory"
            );
            assert!(planted(&sentinel), "the file keeps its bytes");
            case.remove(&[sentinel], &[held])
                .expect("the directory at the name is removed");
            close(&case);
        }

        #[test]
        fn remove_takes_the_listed_names_and_leaves_any_other() {
            let run = scratch("burst-by-name");
            let (_, filled) =
                burst::on_disk(run, &prefix()).expect("the prefix's take-in passes the checks");
            let run = filled.scratch();
            let spool = run.path().join("spool");
            let main = spool.join(tod_intake_spool::FILE_NAME);
            let log = spool.join(format!("{}-wal", tod_intake_spool::FILE_NAME));
            let inner = spool.join("unlisted");
            let outer = run.path().join("unlisted");
            for file in [&main, &log, &inner, &outer] {
                plant(file);
            }
            let stores = run.path().join("stores");
            let (records, blobs) = (stores.join("records"), stores.join("blobs"));
            let (record, marker) = (tod_store_sqlite::FILE_NAME, "LAYOUT");
            let rest = |dir: &Path, listed: &str| {
                let unlisted = sorted(dir).into_iter().filter(|name| name != listed);
                let read = |name: OsString| (fs::read(dir.join(&name)).ok(), name);
                unlisted.map(read).collect::<Vec<_>>()
            };
            let before = (rest(&records, record), rest(&blobs, marker));
            let compartment = format!("{}.db", hex(&prefix().scopes[0].to_bytes()));
            assert!(
                before.1.iter().any(|(bytes, name)| {
                    *name == OsString::from(&compartment)
                        && bytes.as_ref().is_some_and(|b| !b.is_empty())
                }),
                "the blob store holds compartment 0's file: {:?}",
                sorted(&blobs)
            );
            assert!(records.join(record).is_file() && blobs.join(marker).is_file());
            let refused = |place: Place| {
                let unremoved = Unremoved(place, ErrorKind::DirectoryNotEmpty);
                Err(Error::Cleanup(unremoved))
            };
            assert_eq!(burst::remove(&filled), refused(SPOOL_DIR));
            assert_eq!(
                names(&spool),
                ["unlisted"],
                "the refused place is the spool's directory, which holds its unlisted file alone"
            );
            assert!(
                !records.join(record).exists() && !blobs.join(marker).exists(),
                "the record store's file and the blob store's marker, listed ahead of the spool's directory, \
                 are gone"
            );
            assert_eq!(
                (rest(&records, record), rest(&blobs, marker)),
                before,
                "every other name of the stores stands with its bytes behind the refusal at the spool"
            );
            assert!(
                !main.exists() && !log.exists(),
                "the spool's file and its log are gone"
            );
            assert!(planted(&inner) && planted(&outer));
            run.remove(&[inner], &[])
                .expect("the spool's unlisted file is removed");
            assert_eq!(burst::remove(&filled), refused(Place::Run));
            assert!(!spool.exists(), "the empty spool directory is gone");
            assert!(planted(&outer));
            assert_eq!(
                names(run.path()),
                ["unlisted"],
                "the refused place is the run's directory, which holds its unlisted file alone"
            );
            run.remove(&[outer], &[])
                .expect("the run's unlisted file is removed");
            assert_eq!(burst::remove(&filled), Ok(()));
            assert!(!run.path().exists(), "the run's directory is gone");
        }

        /// `holds` checks that each `(source, key)` pair of the workload has one stored event whose payload
        /// matches its arrival in the source's compartment, that each source's cursor names its slot's scope,
        /// and that the spool acknowledges every append of each source.
        fn holds(dir: &Path, workload: &Workload) {
            let stores = tod::stores::open(&dir.join("stores"))
                .expect("the stores reopen with the blob store at Durability::Full");
            let events = stores
                .records
                .scan(RecordKind::Event)
                .expect("the events read");
            let scope = |source: usize| workload.scopes[source / burst::PER_COMPARTMENT];
            let mut appended = [0_u64; burst::SOURCES];
            let mut expected: [BTreeMap<&str, &[u8]>; burst::SOURCES] = Default::default();
            for delivery in &workload.deliveries {
                appended[delivery.source] += 1;
                if delivery.repeats.is_none() {
                    let arrival = &delivery.arrival;
                    expected[delivery.source].insert(arrival.key().as_str(), arrival.payload());
                }
            }
            for row in events {
                let Record::Event(event) = row.into_record() else {
                    panic!("an event scan returns events");
                };
                let id = event.delivery_id.source();
                let source = workload.sources.iter().position(|listed| listed == id);
                let source = source.expect("each event names a source of the workload");
                let compartment = CompartmentId::of(scope(source));
                assert_eq!(event.compartment, compartment);
                let key = event.delivery_id.key().as_str();
                let payload = expected[source]
                    .remove(key)
                    .expect("one event for each distinct key");
                assert_eq!(event.payload_hash, ContentHash::of(payload));
                let bytes = stores.blobs.get(compartment, &event.payload_hash);
                let bytes = bytes.expect("the blob store reads");
                assert_eq!(bytes.as_deref(), Some(payload));
            }
            assert!(
                expected.iter().all(BTreeMap::is_empty),
                "each distinct key has its event"
            );
            let cursors = stores.records.scan(RecordKind::SourceCursor);
            let cursors = cursors.expect("the cursors read").len();
            assert_eq!(cursors, burst::SOURCES, "one cursor a source");
            for (source, id) in workload.sources.iter().enumerate() {
                let cursor = stores.records.get(&Key::SourceCursor(id.clone()));
                let cursor = cursor.expect("the cursor reads");
                let Some(Record::SourceCursor(cursor)) = cursor.map(|row| row.into_record()) else {
                    panic!("source {source} has a cursor");
                };
                assert_eq!(
                    (cursor.scope, cursor.compartment),
                    (scope(source), CompartmentId::of(scope(source))),
                    "source {source}'s cursor names the scope of its slot in the workload"
                );
            }
            let spool = IntakeSpool::open(&dir.join("spool")).expect("the spool reopens");
            let apart = SourceId::new("burst-source-apart").expect("a source id");
            let base = spool.last(&apart).expect("a source with no append reads");
            for (source, id) in workload.sources.iter().enumerate() {
                let last = spool.last(id).expect("the source's last position reads");
                assert_eq!(
                    last.get(),
                    base.get() + appended[source],
                    "the spool took source {source}'s appends"
                );
                assert_eq!(
                    spool.acked(id),
                    Ok(last),
                    "the take-in acknowledged every append of source {source}"
                );
            }
        }

        #[test]
        fn a_prefix_over_the_three_real_adapters() {
            let mut prefix = prefix();
            let other = Workload::new(burst::SEED + 1).expect("another seed's workload builds");
            prefix.scopes = other.scopes;
            assert!(
                !workload().scopes.contains(&prefix.scopes[0]),
                "the prefix's compartment is none of seed 0's"
            );
            assert!(
                prefix
                    .deliveries
                    .iter()
                    .all(|delivery| delivery.source == 0)
            );
            let run = scratch("burst-prefix");
            let dir = run.path().to_path_buf();
            let (reading, filled) =
                burst::on_disk(run, &prefix).expect("the prefix's take-in passes the checks");
            assert_eq!(
                filled.scratch().path(),
                dir,
                "the value holds the run directory that the call took"
            );
            assert_eq!(
                (reading.stored, reading.duplicates),
                (PREFIX_STORED, PREFIX_REPEATED)
            );
            for measure in burst::MEASURES {
                assert_eq!(
                    burst::line(measure, &reading),
                    None,
                    "a prefix prints no {measure}"
                );
            }
            holds(&dir, &prefix);
            burst::remove(&filled).expect("the case's files are removed by name");
            assert!(!dir.exists(), "the case's directory is gone");
        }

        #[test]
        fn a_take_in_of_four_compartments_reads_back_and_is_removed() {
            const EACH: usize = 32;
            let listed = workload().deliveries;
            let other = Workload::new(burst::SEED + 1).expect("another seed's workload builds");
            let mut spread = workload();
            spread.scopes = other.scopes;
            spread.deliveries = [0, 3, 4, 7]
                .into_iter()
                .flat_map(|source| listed[source * burst::SLOTS..][..EACH].to_vec())
                .collect();
            let stored = spread.distinct();
            assert!(stored > 0 && stored < spread.deliveries.len());
            let run = scratch("burst-spread");
            let dir = run.path().to_path_buf();
            let (reading, filled) =
                burst::on_disk(run, &spread).expect("the spread take-in passes the checks");
            assert_eq!(filled.scratch().path(), dir);
            assert_eq!(
                (reading.stored, reading.duplicates),
                (stored, 4 * EACH - stored)
            );
            let blobs = sorted(&dir.join("stores").join("blobs"));
            for scope in spread.scopes {
                let file = OsString::from(format!("{}.db", hex(&scope.to_bytes())));
                assert!(
                    blobs.contains(&file),
                    "the blob store holds the other seed's compartment {file:?}: {blobs:?}"
                );
            }
            holds(&dir, &spread);
            burst::remove(&filled).expect("the four compartments' files are removed by name");
            assert!(!dir.exists(), "the run's directory is gone");
        }

        #[test]
        fn a_take_in_on_disk_mints_event_ids_that_rise_in_the_order_of_its_deliveries() {
            const EACH: usize = 40;
            let listed = workload().deliveries;
            let other = Workload::new(burst::SEED + 1).expect("another seed's workload builds");
            let mut two = workload();
            two.scopes = other.scopes;
            two.deliveries = [0, 3]
                .into_iter()
                .flat_map(|source| listed[source * burst::SLOTS..][..EACH].to_vec())
                .collect();
            let run = scratch("burst-rising");
            let dir = run.path().to_path_buf();
            let (_, filled) = burst::on_disk(run, &two).expect("the take-in passes the checks");
            let stores = tod::stores::open(&dir.join("stores")).expect("the stores reopen");
            let events = stores.records.scan(RecordKind::Event);
            let place = |source: &SourceId, key: &str| {
                two.deliveries.iter().position(|delivery| {
                    &two.sources[delivery.source] == source
                        && delivery.arrival.key().as_str() == key
                })
            };
            let mut placed = BTreeMap::new();
            for row in events.expect("the events read") {
                let Record::Event(event) = row.into_record() else {
                    panic!("an event scan returns events");
                };
                let delivery = &event.delivery_id;
                let at = place(delivery.source(), delivery.key().as_str());
                let at = at.expect("each event's delivery stands in the workload");
                assert!(
                    placed.insert(at, event.id).is_none(),
                    "delivery {at} has two events"
                );
            }
            drop(stores);
            let distinct =
                (0..two.deliveries.len()).filter(|&at| two.deliveries[at].repeats.is_none());
            assert_eq!(
                placed.keys().copied().collect::<Vec<_>>(),
                distinct.collect::<Vec<_>>(),
                "one event for each distinct delivery"
            );
            let ids: Vec<_> = placed.into_iter().collect();
            for pair in ids.windows(2) {
                assert!(
                    pair[0].1 < pair[1].1,
                    "the event of delivery {} sorts below the event of delivery {}",
                    pair[1].0,
                    pair[0].0
                );
            }
            burst::remove(&filled).expect("the run's files are removed by name");
            assert!(!dir.exists(), "the run's directory is gone");
        }

        #[test]
        fn on_disk_refuses_an_empty_spool_and_the_one_fill_leaves_at_its_retry() {
            let prefix = prefix();
            let case = scratch("burst-once");
            let (spooled, dir) = run_in(&case, "spooled");
            let spool = dir.join("spool");
            let made = IntakeSpool::create(&spool, tod_store_sqlite::system_clock());
            drop(made.expect("a spool is made at the run's name"));
            assert_eq!(
                burst::on_disk(spooled, &prefix).err(),
                Some(Error::Spool(OpenError::PathExists)),
                "a spool stands at the run's name"
            );
            assert_eq!(names(&dir), ["spool"], "the refused call made no stores");
            IntakeSpool::open(&spool).expect("the spool at the run's name reopens");
            unfill(&case, &dir, &prefix);
            case.remove(&[], &[dir])
                .expect("the spooled run's directory is removed");

            let (run, _) = run_in(&case, "run");
            let (_, filled) =
                burst::on_disk(run, &prefix).expect("the prefix's take-in passes the checks");
            let run = filled.scratch();
            holds(run.path(), &prefix);
            let stray = run.path().join("stray");
            plant(&stray);
            let refused = Error::Cleanup(Unremoved(Place::Run, ErrorKind::DirectoryNotEmpty));
            assert_eq!(burst::remove(&filled), Err(refused));
            assert_eq!(
                names(run.path()),
                ["stray"],
                "the refused removal took the spool and the stores"
            );

            let (kept, dir) = run_in(&case, "kept");
            let mut empty = workload();
            empty.deliveries.clear();
            assert_eq!(
                burst::on_disk(kept, &empty).err(),
                Some(Error::Start),
                "a drive that fails returns no value"
            );
            let stores = dir.join("stores");
            let listed = [
                dir.join("spool").join(tod_intake_spool::FILE_NAME),
                dir.join("spool").join(tod_intake_spool::LOCK_FILE),
                stores.join("records").join(tod_store_sqlite::FILE_NAME),
                stores.join("blobs").join("LAYOUT"),
            ];
            let read = || listed.each_ref().map(|file| fs::read(file).ok());
            let before = read();
            assert!(
                before.iter().all(Option::is_some),
                "the failed call left its spool and its stores"
            );

            assert!(planted(&stray), "the stray file keeps its bytes");
            run.remove(&[stray], &[])
                .expect("the stray file is removed");
            assert_eq!(
                burst::remove(&filled),
                Ok(()),
                "the same value removes its run"
            );
            assert!(!run.path().exists(), "the run's directory is gone");
            assert_eq!(read(), before, "each listed file keeps its bytes");
            tod::stores::open(&stores).expect("the kept run's stores reopen");
            IntakeSpool::open(&dir.join("spool")).expect("the kept run's spool reopens");
            unfill(&case, &dir, &empty);
            case.remove(&[], &[dir])
                .expect("the kept run's directory is removed");
            close(&case);
        }

        #[test]
        fn a_refused_on_disk_returns_no_value_and_keeps_the_run() {
            let prefix = prefix();
            let case = scratch("burst-twice");
            let (spooled, dir) = run_in(&case, "spooled");
            let spool = dir.join("spool");
            let made = IntakeSpool::create(&spool, tod_store_sqlite::system_clock());
            let made = made.expect("a spool is made at the run's name");
            let (apart, arrival) = (&prefix.sources[5], &prefix.deliveries[0].arrival);
            let appended = made.append(apart, arrival);
            let appended = appended.expect("the spool takes one append");
            drop(made);
            let files = |dir: &Path| {
                let read = |name: OsString| {
                    let path = dir.join(&name);
                    let found = fs::symlink_metadata(&path).expect("the name reads");
                    (name, found.ino(), fs::read(&path).ok())
                };
                sorted(dir).into_iter().map(read).collect::<Vec<_>>()
            };
            let before = files(&spool);
            assert_eq!(
                burst::on_disk(spooled, &prefix).err(),
                Some(Error::Spool(OpenError::PathExists)),
                "a spool stands at the run's name"
            );
            assert_eq!(names(&dir), ["spool"], "the refused call made no stores");
            assert_eq!(
                files(&spool),
                before,
                "each file of the spool at the run's name is the file the case made, with its bytes"
            );
            let reopened = IntakeSpool::open(&spool).expect("the spool at the run's name reopens");
            let read = reopened.read(apart, Position::START, 2);
            let read = read.expect("the spool reads");
            assert_eq!(
                (read.arrivals(), read.position()),
                (std::slice::from_ref(arrival), appended),
                "the spool holds the case's one append"
            );
            drop(reopened);
            unfill(&case, &dir, &prefix);
            case.remove(&[], &[dir])
                .expect("the spooled run's directory is removed");

            let fill = |name: &str| {
                let filled = burst::on_disk(run_in(&case, name).0, &prefix);
                filled.expect("the prefix's take-in passes the checks").1
            };
            let elder = fill("elder");
            let filled = fill("run");
            let younger = fill("younger");
            let beside = |when: &str| {
                for other in [&elder, &younger] {
                    let dir = other.scratch().path();
                    assert_eq!(sorted(dir), ["spool", "stores"], "{dir:?} {when}");
                    holds(dir, &prefix);
                }
            };
            let run = filled.scratch();
            holds(run.path(), &prefix);
            let stray = run.path().join("stray");
            plant(&stray);
            let refused = Error::Cleanup(Unremoved(Place::Run, ErrorKind::DirectoryNotEmpty));
            assert_eq!(burst::remove(&filled), Err(refused));
            assert_eq!(
                names(run.path()),
                ["stray"],
                "the refused removal took the spool and the stores"
            );
            beside("after the refused removal of the run filled between them");

            let (kept, dir) = run_in(&case, "kept");
            let mut empty = workload();
            empty.deliveries.clear();
            assert_eq!(
                burst::on_disk(kept, &empty).err(),
                Some(Error::Start),
                "a drive that fails returns no value"
            );
            let stores = dir.join("stores");
            let listed = [
                dir.join("spool").join(tod_intake_spool::FILE_NAME),
                dir.join("spool").join(tod_intake_spool::LOCK_FILE),
                stores.join("records").join(tod_store_sqlite::FILE_NAME),
                stores.join("blobs").join("LAYOUT"),
            ];
            let read = || listed.each_ref().map(|file| fs::read(file).ok());
            let before = read();
            assert!(
                before.iter().all(Option::is_some),
                "the failed call left its spool and its stores"
            );
            let whole = tree(&dir);

            assert!(planted(&stray), "the stray file keeps its bytes");
            run.remove(&[stray], &[])
                .expect("the stray file is removed");
            assert_eq!(
                burst::remove(&filled),
                Ok(()),
                "the same value removes its run"
            );
            assert!(!run.path().exists(), "the run's directory is gone");
            assert_eq!(read(), before, "each listed file keeps its bytes");
            assert_eq!(
                tree(&dir),
                whole,
                "each name of the kept run keeps its mode and its bytes"
            );
            beside("after the removal of the run filled between them");
            tod::stores::open(&stores).expect("the kept run's stores reopen");
            IntakeSpool::open(&dir.join("spool")).expect("the kept run's spool reopens");
            unfill(&case, &dir, &empty);
            case.remove(&[], &[dir])
                .expect("the kept run's directory is removed");
            burst::remove(&younger).expect("the later run is removed by its own value");
            assert!(!younger.scratch().path().exists());
            holds(elder.scratch().path(), &prefix);
            burst::remove(&elder).expect("the earlier run is removed by its own value");
            assert!(!elder.scratch().path().exists());
            close(&case);
        }

        #[test]
        fn on_disk_refuses_a_linked_run_directory() {
            let prefix = prefix();
            let case = scratch("burst-linked-run");
            let target = case.path().join("target");
            private(&target);
            fs::set_permissions(&target, Permissions::from_mode(0o750)).expect("the mode is set");
            let (run, linked) = run_in(&case, "linked");
            fs::remove_dir(&linked).expect("the new run directory is removed");
            symlink(&target, &linked).expect("the run link is made at its name");
            let refused = Error::Run(ErrorKind::NotADirectory);
            assert_eq!(burst::on_disk(run, &prefix).err(), Some(refused.clone()));
            let spelled = PathBuf::from(format!("{}/", case.path().display()));
            let run = Scratch::new(&spelled, "trailing").expect("a new run directory");
            let made = sorted(case.path());
            let made = made
                .iter()
                .find(|name| name.to_string_lossy().starts_with("trailing-"));
            let trailing = case.path().join(made.expect("the run directory is made"));
            assert_eq!(run.path(), trailing);
            fs::remove_dir(&trailing).expect("the new run directory is removed");
            symlink(&target, &trailing).expect("the run link is made at its name");
            assert_eq!(
                burst::on_disk(run, &prefix).err(),
                Some(refused),
                "a run beneath a root spelled with a trailing separator"
            );
            let entries = fs::read_dir(&target).expect("the target lists");
            assert_eq!(
                entries.count(),
                0,
                "the target holds no spool and no stores"
            );
            assert_eq!(mode(&target), 0o750, "the target keeps its mode");
            let named = Scratch::new(case.path(), "linked/");
            assert_eq!(
                named.err().map(|error| error.kind()),
                Some(ErrorKind::InvalidInput),
                "a run's name spelled with a trailing separator makes no run"
            );
            assert_eq!(
                sorted(case.path()).len(),
                3,
                "the refused name made nothing"
            );
            case.remove(&[linked, trailing], &[target])
                .expect("the run links and the target are removed");
            close(&case);
        }

        #[test]
        fn on_disk_refuses_a_shared_run_directory_or_a_file() {
            let prefix = prefix();
            let case = scratch("burst-shared-run");
            let mut dirs = Vec::new();
            let shared = [("group", 0o770), ("group-write", 0o720), ("other", 0o702)];
            for (name, mode) in shared {
                let (run, dir) = run_in(&case, name);
                fs::set_permissions(&dir, Permissions::from_mode(mode)).expect("the mode is set");
                let refused = Error::Run(ErrorKind::PermissionDenied);
                assert_eq!(
                    burst::on_disk(run, &prefix).err(),
                    Some(refused),
                    "{mode:o}"
                );
                assert!(
                    names(&dir).is_empty(),
                    "{mode:o}: the directory holds no spool and no stores"
                );
                fs::set_permissions(&dir, Permissions::from_mode(0o700)).expect("the mode is set");
                dirs.push(dir);
            }
            let (run, file) = run_in(&case, "file");
            fs::remove_dir(&file).expect("the new run directory is removed");
            plant(&file);
            let refused = Error::Run(ErrorKind::NotADirectory);
            assert_eq!(burst::on_disk(run, &prefix).err(), Some(refused));
            assert!(planted(&file), "the file keeps its bytes");
            assert_eq!(mode(&file), 0o600, "the file keeps its mode");
            let found = names(case.path());
            let mut found: Vec<PathBuf> = found.iter().map(|name| case.path().join(name)).collect();
            found.sort();
            let made = [std::slice::from_ref(&file), &dirs[..]].concat();
            assert_eq!(found, made, "nothing is made beside the file");
            let (run, read) = run_in(&case, "read");
            fs::set_permissions(&read, Permissions::from_mode(0o755)).expect("the mode is set");
            let (_, filled) = burst::on_disk(run, &prefix)
                .expect("a run directory that its owner alone can write is filled");
            assert_eq!(
                mode(&read),
                0o755,
                "the call leaves the run directory's mode"
            );
            holds(&read, &prefix);
            burst::remove(&filled).expect("the run is removed by name");
            assert!(!read.exists(), "the run's directory is gone");
            case.remove(&[file], &dirs)
                .expect("the file and the directories are removed");
            close(&case);
        }

        #[test]
        fn a_bench_refuses_a_name_outside_the_burst() {
            let case = scratch("burst-refusal");
            let root = case.path().join("scratch");
            private(&root);
            for name in ["", "burst", "burst_intakes", "hot_bytes", "../burst_intake"] {
                let mut out = Vec::new();
                let exit = burst::bench_into(name, &root, &mut out);
                assert_eq!(exit, ExitCode::FAILURE, "{name:?}");
                assert!(out.is_empty(), "a refused bench writes no line: {name:?}");
            }
            assert_eq!(burst::bench("burst", &root), ExitCode::FAILURE);
            assert!(names(&root).is_empty(), "a refused bench made no directory");
            assert_eq!(
                names(case.path()),
                ["scratch"],
                "a refused bench made nothing beside"
            );
            case.remove(&[], &[root])
                .expect("the scratch directory is removed");
            close(&case);
        }

        #[test]
        fn remove_beneath_a_group_writable_directory_removes_nothing() {
            let case = scratch("burst-exposed");
            let open = case.path().join("open");
            private(&open);
            fs::set_permissions(&open, Permissions::from_mode(0o770)).expect("the mode is set");
            let past = aged(&open);
            let mut out = Vec::new();
            assert_eq!(
                burst::bench_into("burst_intake", &open, &mut out),
                ExitCode::FAILURE
            );
            assert!(
                out.is_empty(),
                "a refused scratch root published a measurement"
            );
            assert!(
                names(&open).is_empty(),
                "a refused scratch root holds a run"
            );
            assert_eq!(
                modified(&open),
                past,
                "the refused bench made and removed no name under the root"
            );
            assert_eq!(
                names(case.path()),
                ["open"],
                "the refused bench made nothing beside the root"
            );
            let run = Scratch::new(&open, "run")
                .expect("a new run directory under a root that its group can write");
            fs::set_permissions(&open, Permissions::from_mode(0o700)).expect("the mode is set");
            let (_, filled) =
                burst::on_disk(run, &prefix()).expect("the prefix's take-in passes the checks");
            let run = filled.scratch();
            fs::set_permissions(&open, Permissions::from_mode(0o770)).expect("the mode is set");
            let main = run.path().join("spool").join(tod_intake_spool::FILE_NAME);
            plant(&main);
            let whole = tree(run.path());
            let refused = |place| Error::Cleanup(Unremoved(place, ErrorKind::PermissionDenied));
            assert_eq!(burst::remove(&filled), Err(refused(Place::Root)));
            assert!(planted(&main), "the spool's file keeps its bytes");
            assert_eq!(
                tree(run.path()),
                whole,
                "each name of the run stands with its mode and its bytes"
            );
            fs::set_permissions(&open, Permissions::from_mode(0o700)).expect("the mode is set");
            let stores = run.path().join("stores");
            let places = [
                (run.path().to_path_buf(), Place::Run),
                (run.path().join("spool"), SPOOL_DIR),
                (stores.join("blobs"), Place::Above),
                (stores, Place::Above),
            ];
            for (dir, place) in places {
                fs::set_permissions(&dir, Permissions::from_mode(0o770)).expect("the mode is set");
                assert_eq!(
                    burst::remove(&filled),
                    Err(refused(place)),
                    "a group can write {dir:?} alone"
                );
                fs::set_permissions(&dir, Permissions::from_mode(0o700)).expect("the mode is set");
                assert_eq!(
                    tree(run.path()),
                    whole,
                    "each name of the run stands after the refusal at {place:?}"
                );
            }
            burst::remove(&filled).expect("the run is removed by name");
            assert!(!run.path().exists(), "the run's directory is gone");
            case.remove(&[], &[open])
                .expect("the root of the run is removed");
            close(&case);
        }

        #[test]
        fn remove_refuses_a_linked_run_or_spool_directory() {
            let prefix = prefix();
            let case = scratch("burst-links");
            let store = |run: &Path| run.join("stores").join("records");
            let blobs = |run: &Path| run.join("stores").join("blobs");
            let spooled = |run: &Path| run.join("spool").join(tod_intake_spool::FILE_NAME);
            let recorded = |run: &Path| store(run).join(tod_store_sqlite::FILE_NAME);
            let target = case.path().join("target");
            for dir in [
                target.clone(),
                target.join("spool"),
                target.join("stores"),
                store(&target),
                blobs(&target),
            ] {
                private(&dir);
            }
            plant(&spooled(&target));
            plant(&recorded(&target));
            plant(&blobs(&target).join("LAYOUT"));
            let made = |name: &str| emptied(run_in(&case, name).0, &prefix);
            let of_blobbed = made("blobbed");
            let blobbed = of_blobbed.scratch();
            for dir in [
                blobbed.path().join("spool"),
                blobbed.path().join("stores"),
                store(blobbed.path()),
            ] {
                private(&dir);
            }
            plant(&spooled(blobbed.path()));
            plant(&recorded(blobbed.path()));
            symlink(blobs(&target), blobs(blobbed.path())).expect("the blobs link is made");
            let of_run = made("run");
            let run = of_run.scratch();
            for dir in [run.path().join("stores"), store(run.path())] {
                private(&dir);
            }
            plant(&recorded(run.path()));
            symlink(target.join("spool"), run.path().join("spool"))
                .expect("the spool link is made");
            let of_other = made("other");
            let other = of_other.scratch();
            private(&other.path().join("spool"));
            plant(&spooled(other.path()));
            symlink(target.join("stores"), other.path().join("stores"))
                .expect("the store link is made");
            let of_linked = made("linked");
            let linked = of_linked.scratch();
            fs::remove_dir(linked.path()).expect("the new run directory is removed");
            symlink(&target, linked.path()).expect("the run link is made at its name");
            let sentinels = [
                spooled(&target),
                recorded(&target),
                blobs(&target).join("LAYOUT"),
                spooled(blobbed.path()),
                recorded(blobbed.path()),
                recorded(run.path()),
                spooled(other.path()),
            ];
            let refusals = [
                (&of_blobbed, Place::Above, blobs(blobbed.path())),
                (&of_run, SPOOL_DIR, run.path().join("spool")),
                (&of_other, Place::Above, other.path().join("stores")),
                (&of_linked, Place::Run, linked.path().to_path_buf()),
            ];
            let trees = || [target.as_path(), blobbed.path(), run.path(), other.path()].map(tree);
            let whole = trees();
            for (filled, at, _) in &refusals {
                let dir = filled.scratch().path();
                let removed = burst::remove(filled);
                for sentinel in &sentinels {
                    assert!(
                        planted(sentinel),
                        "{sentinel:?} keeps its bytes after {dir:?}"
                    );
                }
                let refused = Error::Cleanup(Unremoved(*at, ErrorKind::NotADirectory));
                assert_eq!(removed, Err(refused), "{dir:?}");
                assert_eq!(
                    trees(),
                    whole,
                    "each name stands with its mode and its bytes after {dir:?}"
                );
            }
            for (filled, at, link) in refusals {
                let dir = filled.scratch().path();
                case.remove(std::slice::from_ref(&link), &[])
                    .expect("the link is removed");
                if at == Place::Run {
                    // The link stood at the run's own name, so its removal leaves that name absent.
                    let left = (tree(&target), sorted(case.path()));
                    let absent = Error::Cleanup(Unremoved(Place::Run, ErrorKind::NotFound));
                    assert_eq!(
                        burst::remove(filled),
                        Err(absent),
                        "the run's directory is absent at {dir:?}"
                    );
                    assert_eq!(
                        fs::symlink_metadata(dir).err().map(|error| error.kind()),
                        Some(ErrorKind::NotFound),
                        "the refused removal made nothing at {dir:?}"
                    );
                    assert_eq!(
                        (tree(&target), sorted(case.path())),
                        left,
                        "the refused removal changed no name of the target or of the case"
                    );
                    private(dir);
                }
                assert_eq!(
                    burst::remove(filled),
                    Ok(()),
                    "{at:?} stood for the link at {link:?}: with that link gone, the same value removes its \
                     run"
                );
                assert!(!dir.exists(), "{dir:?} is gone");
                for sentinel in &sentinels[..3] {
                    assert!(
                        planted(sentinel),
                        "the target's {sentinel:?} keeps its bytes after the removal of {dir:?}"
                    );
                }
            }
            let dirs = [
                store(&target),
                blobs(&target),
                target.join("stores"),
                target.join("spool"),
                target,
            ];
            case.remove(&sentinels[..3], &dirs)
                .expect("the target's sentinels and directories are removed");
            close(&case);
        }

        #[test]
        fn a_refused_removal_prints_its_place_and_its_kind() {
            let places = [
                (Place::Root, "Root"),
                (Place::Run, "Run"),
                (Place::Records, "Records"),
                (Place::Blobs, "Blobs"),
                (Place::Compartment(2), "Compartment(2)"),
                (Place::Stores, "Stores"),
                (RECORD_FILE, "Named(4)"),
                (LAYOUT_FILE, "Named(5)"),
                (SPOOL_DIR, "Named(7)"),
            ];
            let kinds = [
                ErrorKind::NotADirectory,
                ErrorKind::PermissionDenied,
                ErrorKind::DirectoryNotEmpty,
                ErrorKind::IsADirectory,
                ErrorKind::InvalidInput,
            ];
            let mut texts = Vec::new();
            for (place, label) in places {
                for kind in kinds {
                    let text = Error::Cleanup(Unremoved(place, kind)).to_string();
                    assert_eq!(text, format!("removing the run's files at {label}: {kind}"));
                    texts.push(text);
                }
            }
            for kind in kinds {
                let text = Error::Run(kind).to_string();
                assert_eq!(text, format!("the run's directory: {kind}"));
                texts.push(text);
            }
            let printed = texts.len();
            texts.sort();
            texts.dedup();
            assert_eq!(
                texts.len(),
                printed,
                "each place and each kind prints a text of its own"
            );
        }

        const BENCH_ROOT: &str = "TOD_BURST_BENCH_ROOT";
        const BENCH_CASE: &str = "burst::disk::a_bench_process_writes_its_lines_to_standard_output";
        const HEADER: &str = "\nrunning 1 test\n";

        fn bench_process(root: &Path) -> std::process::Output {
            let binary = std::env::current_exe().expect("the test binary");
            let mut again = Command::new(binary);
            again.args([BENCH_CASE, "--exact", "--quiet"]);
            // libtest's 60 s notice needs 2+ threads, and --nocapture sends print-macro lines to the pipes.
            again.args(["--nocapture", "--test-threads=1"]);
            again.env(BENCH_ROOT, root);
            again.output().expect("the test binary runs again")
        }

        #[test]
        fn a_bench_process_writes_its_lines_to_standard_output() {
            if let Some(root) = std::env::var_os(BENCH_ROOT) {
                let root = PathBuf::from(root);
                let mut measures = burst::MEASURES.iter();
                let failed =
                    measures.any(|measure| burst::bench(measure, &root) != ExitCode::SUCCESS);
                std::process::exit(i32::from(failed));
            }
            let case = scratch("burst-process");
            let root = case.path().join("scratch");
            private(&root);
            let clock = || tod_store_sqlite::system_clock().as_millis();
            let start = clock();
            let ran = bench_process(&root);
            let lived = clock().checked_sub(start);
            let lived = lived.expect("the system clock moved on") as f64;
            let errors = String::from_utf8(ran.stderr).expect("the errors are text");
            assert_eq!(
                (ran.status.code(), errors.as_str()),
                (Some(0), ""),
                "both benches succeed and write no error"
            );
            let text = String::from_utf8(ran.stdout).expect("the output is text");
            let lines = text
                .strip_prefix(HEADER)
                .map(|lines| lines.split_inclusive('\n'));
            let lines: Vec<&str> = lines.map(Iterator::collect).unwrap_or_default();
            let [rate, age] = &lines[..] else {
                panic!("the harness's header, then one line a bench: {text:?}");
            };
            let rate = one_line(rate.as_bytes().to_vec(), "burst_intake");
            let age = one_line(age.as_bytes().to_vec(), "oldest_pending_age") * 1_000.0;
            let interval = burst::STORED as f64 * 1_000.0 / rate;
            assert!(
                interval <= lived + 2.0,
                "the printed rate gives {interval} ms for a take-in of a process that lived {lived} ms"
            );
            assert!(
                (age - age.round()).abs() < 1e-6 && age <= lived,
                "the printed age of {age} ms counts whole milliseconds within the process's {lived} ms"
            );
            assert!(
                names(&root).is_empty(),
                "each bench of the process removed the run it made"
            );

            let closed = case.path().join("closed");
            private(&closed);
            fs::set_permissions(&closed, Permissions::from_mode(0o500)).expect("the mode is set");
            let probe = closed.join("probe");
            let writes_anyway = fs::create_dir(&probe).is_ok();
            let ran = (!writes_anyway).then(|| bench_process(&closed));
            fs::set_permissions(&closed, Permissions::from_mode(0o700)).expect("the mode is set");
            if let Some(ran) = ran {
                let kind = ErrorKind::PermissionDenied;
                assert_eq!(
                    (
                        ran.status.code(),
                        String::from_utf8_lossy(&ran.stdout).as_ref(),
                        String::from_utf8_lossy(&ran.stderr).as_ref(),
                    ),
                    (
                        Some(1),
                        HEADER,
                        format!("the burst bench failed: making the run's directory: {kind}\n")
                            .as_str(),
                    ),
                    "a bench that cannot make its run directory fails with its own text and no line"
                );
                assert!(names(&closed).is_empty(), "the bench made nothing");
            } else {
                case.remove(&[], &[probe]).expect("the probe is removed");
            }
            case.remove(&[], &[closed, root])
                .expect("the two scratch roots are removed");
            close(&case);
        }
    }
}
