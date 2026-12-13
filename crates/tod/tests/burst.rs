mod burst {
    use std::cell::Cell;
    use std::collections::BTreeSet;
    use std::time::Duration;

    use tod::burst::{
        self, DISTINCT, DUPLICATES, Error, INVARIANTS, Reading, SLOTS, SOURCES, Workload,
    };
    use tod_core::port_error::{PortError, PortErrorKind};
    use tod_core::ports::failure_bundles::{BundleKey, FAILURE_BUNDLE_KIND, FailureBundle};
    use tod_core::ports::intake::{Arrival, COMMIT_BOUND};
    use tod_core::ports::record_store::{Record, RecordKind, RecordStore};
    use tod_core::ports::wiring::InMemoryPorts;
    use tod_core::records::{ContentHash, Key, Locator, Position, SourceId};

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
                let Some(at) = delivery.repeats else {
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
                    assert!((2..=5).contains(&fields.artifacts.len()));
                    for artifact in &fields.artifacts {
                        assert!((60..=120).contains(&artifact.len()), "{artifact:?}");
                    }
                    let bundle = fields.bundle().expect("the fields build a bundle");
                    let arrival = &delivery.arrival;
                    assert_eq!(arrival, &bundle.arrival().expect("an arrival"));
                    assert_eq!(arrival.key().as_str(), fields.key);
                    assert_eq!(arrival.kind().as_str(), FAILURE_BUNDLE_KIND);
                    let key = BundleKey::new(&fields.key);
                    assert_eq!(FailureBundle::decode(key, arrival.payload()), Ok(built));
                    assert!(keys.insert(fields.key.clone()), "a distinct key repeats");
                    assert!(
                        payloads.insert(arrival.payload().to_vec()),
                        "a distinct payload repeats"
                    );
                    continue;
                };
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

    #[test]
    fn driver_over_the_in_memory_ports() {
        let workload = workload();
        let memory = InMemoryPorts::new(burst::SEED);
        let (calls, pushed) = (Cell::new(0_u64), Cell::new(0_u64));
        let host = || {
            calls.set(calls.get() + 1);
            memory.record_store().advance(15);
            Duration::from_millis(10 * calls.get() + pushed.get())
        };
        let push = |source: &SourceId, arrival: &Arrival| {
            pushed.set(pushed.get() + 1);
            Ok(memory.intake().push(source, arrival.clone()))
        };
        let reading = burst::drive(&memory.ports(), &workload, &push, &host);
        let whole = Reading {
            stored: 1_920,
            duplicates: 640,
            burst_intake: 96_000.0,
            oldest_pending_age: 0.015,
        };
        assert_eq!(
            reading,
            Ok(whole),
            "1,920 events over 20 ms of the host, and 15 ms of the store"
        );
        assert_eq!(calls.get(), 3, "the host's clock reads h0, h1 and h2");
        let store = memory.record_store();
        let events = store.scan(RecordKind::Event).expect("the events read");
        assert_eq!(events.len(), 1_920);
        for (source, id) in workload.sources.iter().enumerate() {
            let cursor = store
                .get(&Key::SourceCursor(id.clone()))
                .expect("the cursor reads");
            let Some(Record::SourceCursor(cursor)) = cursor.map(|row| row.into_record()) else {
                panic!("source {source} has a cursor");
            };
            assert_eq!(cursor.scope, workload.scopes[source / 2]);
            assert_eq!(cursor.stale_after_ms, 3_600_000);
            assert_eq!(
                memory.intake().acked(id),
                Position::new(320).expect("a position")
            );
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

    #[cfg(all(
        feature = "intake-spool",
        feature = "store-sqlite",
        feature = "blob-fs"
    ))]
    #[test]
    fn a_prefix_over_the_three_real_adapters() {
        use std::fs::DirBuilder;
        use std::os::unix::fs::DirBuilderExt;
        use std::path::Path;
        use std::time::{SystemTime, UNIX_EPOCH};

        let mut prefix = workload();
        prefix.deliveries.truncate(64);
        assert!(
            prefix
                .deliveries
                .iter()
                .all(|delivery| delivery.source == 0)
        );
        let since = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("the host's time");
        let name = format!("burst-prefix-{}-{}", std::process::id(), since.as_millis());
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .expect("the case's directory is new");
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
        burst::remove(&dir, &prefix).expect("the case's files are removed by name");
        assert!(!dir.exists(), "the case's directory is gone");
    }
}
