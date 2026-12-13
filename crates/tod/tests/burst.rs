mod burst {
    use std::cell::Cell;
    use std::collections::{BTreeMap, BTreeSet};
    use std::time::Duration;

    use tod::burst::{
        self, DISTINCT, DUPLICATES, Error, INVARIANTS, Reading, SLOTS, SOURCES, Workload,
    };
    use tod_core::port_error::{PortError, PortErrorKind};
    use tod_core::ports::failure_bundles::{BundleKey, FAILURE_BUNDLE_KIND, FailureBundle};
    use tod_core::ports::intake::{Arrival, COMMIT_BOUND};
    use tod_core::ports::record_store::{CommitError, Record, RecordKind, RecordStore};
    use tod_core::ports::wiring::InMemoryPorts;
    use tod_core::records::{CompartmentId, ContentHash, Key, Locator, Position, SourceId};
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
    }

    fn timed(
        memory: &InMemoryPorts,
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
            pushed.set(pushed.get() + 1);
            Ok(memory.intake().push(source, arrival.clone()))
        };
        let reading = burst::drive(&memory.ports(), workload, &push, &host);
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
        let memory = InMemoryPorts::new(burst::SEED);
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
                _ => {}
            }
        };
        let hosts = millis([0, 1_500, 2_500]);
        let reading = timed(&memory, &workload, hosts, [15, 1_118, 15], 1, &probe);
        let whole = Reading {
            stored: 1_920,
            duplicates: 640,
            burst_intake: 768.0,
            oldest_pending_age: 1.118,
        };
        assert_eq!(
            reading,
            Ok(whole),
            "1,920 events over 2.5 s of the host, and 1,118 ms of the store"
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
        let mut empty = whole;
        empty.deliveries.clear();
        let cases = [
            (far, Error::Source { delivery: 1 }),
            (late, Error::Start),
            (empty, Error::Start),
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
        let clock = PortError::new(PortErrorKind::Unavailable, "a clock");
        assert_ne!(
            Error::Clock(clock.clone()).to_string(),
            Error::End(clock).to_string()
        );
        #[cfg(feature = "intake-spool")]
        {
            let kind = std::io::ErrorKind::NotADirectory;
            assert_ne!(
                Error::Dir(kind).to_string(),
                Error::Cleanup(kind).to_string()
            );
        }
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
        use std::fs::{self, DirBuilder, Permissions};
        use std::io::ErrorKind;
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};
        use std::path::{Path, PathBuf};
        use std::process::ExitCode;

        use tod::burst::{self, Error};
        use tod_core::ports::blob_store::BlobStore;
        use tod_core::ports::record_store::{Record, RecordKind, RecordStore};
        use tod_core::records::{CompartmentId, ContentHash};
        use tod_intake_spool::IntakeSpool;

        use super::workload;

        fn new_dir(label: &str) -> PathBuf {
            let millis = tod_store_sqlite::system_clock().as_millis();
            let name = format!("{label}-{}-{millis}", std::process::id());
            let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
            DirBuilder::new()
                .mode(0o700)
                .create(&dir)
                .expect("the case's directory is new");
            fs::set_permissions(&dir, Permissions::from_mode(0o700)).expect("the mode is 0700");
            dir
        }

        #[test]
        fn a_prefix_over_the_three_real_adapters() {
            let mut prefix = workload();
            prefix.deliveries.truncate(64);
            assert!(
                prefix
                    .deliveries
                    .iter()
                    .all(|delivery| delivery.source == 0)
            );
            let dir = new_dir("burst-prefix");
            let reading =
                burst::on_disk(&dir, &prefix).expect("the prefix's take-in passes the checks");
            assert_eq!(
                (reading.stored, reading.duplicates),
                (prefix.distinct(), prefix.duplicates())
            );
            assert!(prefix.duplicates() > 0, "the prefix holds a duplicate");
            for measure in burst::MEASURES {
                assert_eq!(
                    burst::line(measure, &reading),
                    None,
                    "a prefix prints no {measure}"
                );
            }
            {
                let stores = tod::stores::open(&dir.join("stores"))
                    .expect("the stores reopen with the blob store at Durability::Full");
                let events = stores
                    .records
                    .scan(RecordKind::Event)
                    .expect("the events read");
                assert_eq!(events.len(), prefix.distinct());
                let compartment = CompartmentId::of(prefix.scopes[0]);
                for row in events {
                    let Record::Event(event) = row.into_record() else {
                        panic!("an event scan returns events");
                    };
                    let delivery = prefix
                        .deliveries
                        .iter()
                        .find(|d| ContentHash::of(d.arrival.payload()) == event.payload_hash)
                        .expect("each event's payload is a payload of the prefix");
                    let bytes = stores.blobs.get(compartment, &event.payload_hash);
                    let bytes = bytes.expect("the blob store reads");
                    assert_eq!(bytes.as_deref(), Some(delivery.arrival.payload()));
                }
                let spool = IntakeSpool::open(&dir.join("spool")).expect("the spool reopens");
                let base = spool
                    .last(&prefix.sources[1])
                    .expect("an untouched source reads");
                let source = &prefix.sources[0];
                let last = spool.last(source).expect("source 0's last position reads");
                assert_eq!(last.get(), base.get() + 64, "the spool took 64 appends");
                assert_eq!(
                    spool.acked(source),
                    Ok(last),
                    "the take-in acknowledged all 64"
                );
            }
            burst::remove(&dir, &prefix).expect("the case's files are removed by name");
            assert!(!dir.exists(), "the case's directory is gone");
        }

        #[test]
        fn a_bench_refuses_a_name_outside_the_burst() {
            let case = new_dir("burst-refusal");
            let scratch = case.join("scratch");
            fs::create_dir(&scratch).expect("the scratch directory is new");
            for name in ["", "burst", "burst_intakes", "hot_bytes", "../burst_intake"] {
                assert_eq!(burst::bench(name, &scratch), ExitCode::FAILURE, "{name:?}");
            }
            let names = |dir: &Path| -> Vec<_> {
                let entries = fs::read_dir(dir).expect("the directory lists");
                entries
                    .map(|entry| entry.expect("an entry").file_name())
                    .collect()
            };
            assert!(
                names(&scratch).is_empty(),
                "a refused bench made no directory"
            );
            assert_eq!(
                names(&case),
                ["scratch"],
                "a refused bench made nothing beside"
            );
            fs::remove_dir(&scratch).expect("the scratch directory is removed");
            fs::remove_dir(&case).expect("the case's directory is removed");
        }

        #[test]
        fn remove_refuses_a_linked_run_or_spool_directory() {
            let workload = workload();
            let case = new_dir("burst-links");
            let target = case.join("target");
            let spool = target.join("spool");
            fs::create_dir(&target).expect("the target is new");
            fs::create_dir(&spool).expect("the target's spool is new");
            let sentinel = spool.join(tod_intake_spool::FILE_NAME);
            fs::write(&sentinel, b"sentinel").expect("the sentinel is written");
            let run = case.join("run");
            fs::create_dir(&run).expect("the run is new");
            symlink(&spool, run.join("spool")).expect("the spool link is made");
            let linked = case.join("linked");
            symlink(&target, &linked).expect("the run link is made");
            let trailing = PathBuf::from(format!("{}/", linked.display()));
            for dir in [&run, &linked, &trailing] {
                let refused = Error::Cleanup(ErrorKind::NotADirectory);
                assert_eq!(burst::remove(dir, &workload), Err(refused), "{dir:?}");
                assert_eq!(
                    fs::read(&sentinel).expect("the sentinel reads"),
                    b"sentinel"
                );
            }
            fs::remove_file(run.join("spool")).expect("the spool link is removed");
            fs::remove_dir(&run).expect("the run is removed");
            fs::remove_file(&linked).expect("the run link is removed");
            fs::remove_file(&sentinel).expect("the sentinel is removed");
            fs::remove_dir(&spool).expect("the target's spool is removed");
            fs::remove_dir(&target).expect("the target is removed");
            fs::remove_dir(&case).expect("the case's directory is removed");
        }
    }
}
