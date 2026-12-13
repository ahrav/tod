mod mix {
    use std::collections::{BTreeMap, BTreeSet};

    use tod::mix::{self, SIZE_TABLE, Stream, events, payload, word, zipf};
    use tod::{Footprint, measured_line};
    use tod_core::records::ContentHash;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    fn hash_hex(bytes: &[u8]) -> String {
        hex(ContentHash::of(bytes).as_bytes())
    }

    #[test]
    fn size_table_sums_to_1024000() {
        let sum: u64 = SIZE_TABLE.iter().map(|&size| u64::from(size)).sum();
        assert_eq!(sum, 1_024_000);
        assert_eq!(sum * 300, mix::DISTINCT_BYTES);
    }

    #[test]
    fn events_and_first_payloads_hash_to_the_pinned_digest() {
        let events = events(0);
        let mut input = Vec::new();
        for event in &events {
            let line = format!(
                "{} {} {} {} {} {} {} {} {}\n",
                event.compartment,
                event.source,
                event.task,
                event.subject,
                event.kind,
                u8::from(event.correlated),
                event.delivery_key,
                event.payload,
                event.len
            );
            input.extend_from_slice(line.as_bytes());
        }
        let first = input
            .iter()
            .position(|&byte| byte == b'\n')
            .expect("a line");
        assert_eq!(
            &input[..first],
            b"3 6 295 225 6 0 e6fd83e2-5250-13e7-8cbf-05879bc6d793 0 3770"
        );
        let mut sizes = BTreeMap::new();
        for event in &events {
            sizes.entry(event.payload).or_insert(event.len);
        }
        for index in 0..256 {
            input.extend_from_slice(&payload(0, index, sizes[&index]));
        }
        assert_eq!(input.len(), 7_254_474);
        assert_eq!(
            hash_hex(&input),
            "b258138eacbb252f146d29e8e2bd0747dd30f56cfb05605ccab2e587bc873bcd"
        );
    }

    #[test]
    fn vectors_hold_layer_by_layer() {
        let mut payload_draws = Stream::keyed(0, 0x0070_6179_6C6F_6164, 0);
        let draws = [
            payload_draws.draw(),
            payload_draws.draw(),
            payload_draws.draw(),
        ];
        assert_eq!(
            draws,
            [
                0x8f42_2037_f527_2979,
                0x6435_af4d_1f6e_189e,
                0xa5cf_9645_3a17_9b25
            ]
        );
        assert_eq!(
            Stream::keyed(1, 0x776F_7264, 5).draw(),
            0xe731_46da_3d4a_0dc5
        );

        assert_eq!(zipf(0xffff_0000_0000_1234, 12), 11);
        assert_eq!(zipf(0, 12), 0);
        assert_eq!(zipf(0x000b_0000_0000_ffff, 12), 4094);

        for (rank, text) in [
            (0, "vj"),
            (1, "ghed"),
            (2, "uljllcx"),
            (3, "udrbeimw"),
            (4094, "sjkwshry"),
        ] {
            assert_eq!(word(0, rank), text, "word(0, {rank})");
        }

        for (seed, index, text) in [
            (0, 0, "00000000\ninindq 50629 epehti"),
            (0, 1, "00000001\nbu sxdcazo fen vj v"),
            (0, 74_999, "000124f7\nku eo eenqei uljllc"),
            (1, 0, "00000000\nwinmn nt ml my yney"),
        ] {
            assert_eq!(
                payload(seed, index, 28),
                text.as_bytes(),
                "payload({seed}, {index}, 28)"
            );
        }
        for (seed, index, len, head, digest) in [
            (
                0,
                42,
                5000,
                "0000002a\nclgbwnd tc 7317",
                "e6811db1b8ac78db13d5f2057a00e3d74a080c8981b7e1279dfd06bb07be6697",
            ),
            (
                0,
                74_999,
                88_383,
                "000124f7\nku eo eenqei ul",
                "f86cdea35d413477793336a95f124f3a5d4417d554a69d882ed2980dbdddf3ab",
            ),
            (
                7,
                123_456,
                4096,
                "0001e240\ntiqagla tijag i",
                "42a2e42fc630adc4762b1dc13f7d08ed17bb8f3456344a4f4ade467a94366b6e",
            ),
        ] {
            let bytes = payload(seed, index, len);
            assert_eq!(bytes.len(), len);
            assert!(
                bytes.starts_with(head.as_bytes()),
                "payload({seed}, {index}, {len})"
            );
            assert_eq!(hash_hex(&bytes), digest, "payload({seed}, {index}, {len})");
        }
        let short: BTreeSet<Vec<u8>> = (0..2_000).map(|index| payload(0, index, 28)).collect();
        assert_eq!(
            short.len(),
            2_000,
            "payloads of 28 bytes with different indexes differ"
        );

        let events = events(0);
        for (at, compartment, source, task, index, len) in [
            (0, 3, 6, 295, 0, 3770),
            (4, 0, 0, 424, 4, 413),
            (5, 0, 0, 208, 4, 413),
            (9, 3, 6, 359, 5, 9305),
        ] {
            let event = &events[at];
            assert_eq!(
                (
                    event.compartment,
                    event.source,
                    event.task,
                    event.payload,
                    event.len
                ),
                (compartment, source, task, index, len),
                "event {at}"
            );
        }
        let first = &events[0];
        assert_eq!(
            (first.subject, first.kind, first.correlated),
            (225, 6, false)
        );
        assert_eq!(first.delivery_key, "e6fd83e2-5250-13e7-8cbf-05879bc6d793");
    }

    /// Each repeat names the payload of an earlier event of its own compartment, every other event takes the
    /// next unused payload index, and each entry of the size table is the length of 300 distinct payloads.
    #[test]
    fn seeds_0_to_3_each_give_25000_repeats() {
        for seed in 0..4 {
            let events = events(seed);
            assert_eq!(events.len() as u64, mix::EVENTS);
            let mut held: [BTreeSet<u32>; 4] = Default::default();
            let mut lengths = BTreeMap::new();
            let mut repeats = 0;
            for event in &events {
                assert_eq!(event.compartment, event.task % 4);
                assert_eq!(event.source / 2, event.compartment);
                assert!(
                    event.task < mix::TASKS
                        && event.subject < mix::SUBJECTS
                        && event.kind < mix::KINDS
                );
                let own = &mut held[event.compartment as usize];
                if own.contains(&event.payload) {
                    repeats += 1;
                    assert_eq!(
                        lengths[&event.payload], event.len,
                        "a repeat keeps its length"
                    );
                } else {
                    assert_eq!(
                        event.payload as usize,
                        lengths.len(),
                        "the next unused index"
                    );
                    lengths.insert(event.payload, event.len);
                    own.insert(event.payload);
                }
            }
            assert_eq!(repeats, mix::REPEATS, "seed {seed}");
            assert_eq!(lengths.len(), mix::DISTINCT as usize, "seed {seed}");
            let mut counts = BTreeMap::new();
            for len in lengths.values() {
                *counts.entry(*len).or_insert(0) += 1;
            }
            let table: BTreeSet<usize> = SIZE_TABLE.iter().map(|&size| size as usize).collect();
            assert_eq!(counts.keys().copied().collect::<BTreeSet<_>>(), table);
            assert!(counts.values().all(|&count| count == 300), "seed {seed}");
            let sum: u64 = lengths.values().map(|&len| len as u64).sum();
            assert_eq!(sum, mix::DISTINCT_BYTES);
        }
    }

    #[test]
    fn the_line_function_takes_only_a_whole_footprint() {
        let full = Footprint {
            events: 100_000,
            writes: 75_000,
            distinct_bytes: 307_200_000,
            bytes: 400_012_345,
        };
        assert_eq!(
            measured_line("hot_bytes", &full).as_deref(),
            Some(r#"tod-measure {"measure": "hot_bytes", "value": 400012345}"#)
        );
        assert_eq!(
            measured_line("bytes_per_event", &full).as_deref(),
            Some(r#"tod-measure {"measure": "bytes_per_event", "value": 4000.12345}"#)
        );
        for (bytes, value) in [
            (409_600_000, "4096"),
            (307_200_100, "3072.001"),
            (400_010_000, "4000.1"),
        ] {
            let footprint = Footprint { bytes, ..full };
            let line = format!(r#"tod-measure {{"measure": "bytes_per_event", "value": {value}}}"#);
            assert_eq!(measured_line("bytes_per_event", &footprint), Some(line));
        }
        let at_floor = Footprint {
            bytes: full.distinct_bytes,
            ..full
        };
        assert!(measured_line("hot_bytes", &at_floor).is_some());
        let above = Footprint {
            distinct_bytes: full.distinct_bytes + 1,
            ..full
        };
        assert!(
            measured_line("hot_bytes", &above).is_some(),
            "a distinct sum above the floor"
        );
        for short in [
            Footprint {
                events: full.events - 1,
                ..full
            },
            Footprint {
                events: full.events + 1,
                ..full
            },
            Footprint {
                writes: full.writes - 1,
                ..full
            },
            Footprint {
                writes: full.writes + 1,
                ..full
            },
            Footprint {
                distinct_bytes: full.distinct_bytes - 1,
                ..full
            },
            Footprint {
                bytes: full.distinct_bytes - 1,
                ..full
            },
        ] {
            for measure in tod::MEASURED {
                assert_eq!(measured_line(measure, &short), None, "{measure}: {short:?}");
            }
        }
        for other in ["burst_intake", "", "hot-bytes", "Hot_Bytes"] {
            assert_eq!(measured_line(other, &full), None, "{other:?}");
        }
    }

    #[cfg(all(feature = "store-sqlite", feature = "blob-fs"))]
    mod on_disk {
        use std::collections::{BTreeMap, BTreeSet};
        use std::fs;
        use std::os::unix::fs::MetadataExt;
        use std::path::{Path, PathBuf};
        use std::sync::Arc;

        use rusqlite::{Connection, OpenFlags};
        pub(super) use tod::footprint::{self, Error as FootprintError};
        use tod::mix::{self, Stream, payload};
        pub(super) use tod::stores::{self, BLOBS, Error, RECORDS};
        use tod_blob_fs::{Durability, FsBlobStore};
        use tod_core::ports::blob_store::BlobStore;
        use tod_core::ports::record_store::{Record, RecordKind, RecordStore, Versioned};
        use tod_core::records::{
            CompartmentId, ContentHash, CorrelationId, DeliveryId, DeliveryKey, Event, EventId,
            EventKind, ScopeId, SourceCursor, SourceId, SubjectId, TaskId, Timestamp,
        };
        use tod_store_sqlite::SqliteStore;

        pub(super) fn scratch(case: &str, compartments: &[CompartmentId]) -> PathBuf {
            let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("mix-{case}"));
            stores::remove(&dir, compartments).expect("an earlier run's files are removed by name");
            dir
        }

        pub(super) fn compartments() -> [CompartmentId; 4] {
            footprint::scopes()
                .expect("the scopes mint")
                .map(CompartmentId::of)
        }

        fn clock() -> tod_store_sqlite::HostClock {
            Arc::new(tod_store_sqlite::system_clock)
        }

        fn empty(dir: &Path) -> bool {
            fs::read_dir(dir)
                .expect("the directory reads")
                .next()
                .is_none()
        }

        #[test]
        fn stores_create_and_open_both_and_refuse_one_of_two() {
            let root = scratch("stores", &[]);
            let made = stores::create(&root).expect("both stores are made");
            assert_eq!(made.blobs.durability(), Durability::Full);
            assert_eq!(fs::metadata(&root).expect("the root").mode() & 0o777, 0o700);
            drop(made);
            let opened = stores::open(&root).expect("both stores open again");
            assert_eq!(opened.blobs.durability(), Durability::Full);
            drop(opened);
            assert!(
                matches!(stores::create(&root), Err(Error::Records(_))),
                "create refuses existing stores"
            );
            stores::remove(&root, &[]).expect("the stores are removed by name");

            let root = scratch("stores-empty", &[]);
            fs::create_dir(&root).expect("an empty root");
            assert!(
                matches!(stores::open(&root), Err(Error::Blobs(_))),
                "open refuses an empty root"
            );
            assert!(empty(&root), "open on an empty root creates nothing");
            stores::remove(&root, &[]).expect("the root is removed");

            let root = scratch("stores-records-only", &[]);
            fs::create_dir(&root).expect("a root");
            drop(SqliteStore::create(&root.join(RECORDS), clock()).expect("a record store"));
            assert_eq!(stores::create(&root).err(), Some(Error::OneOfTwo));
            assert_eq!(stores::open(&root).err(), Some(Error::OneOfTwo));
            assert!(!root.join(BLOBS).exists(), "a refusal makes no blob store");
            stores::remove(&root, &[]).expect("the root is removed");

            let root = scratch("stores-blobs-only", &[]);
            fs::create_dir(&root).expect("a root");
            drop(FsBlobStore::create(&root.join(BLOBS), Durability::Full).expect("a blob store"));
            assert_eq!(stores::create(&root).err(), Some(Error::OneOfTwo));
            assert_eq!(stores::open(&root).err(), Some(Error::OneOfTwo));
            assert!(
                !root.join(RECORDS).exists(),
                "a refusal makes no record store"
            );
            stores::remove(&root, &[]).expect("the root is removed");

            let root = scratch("stores-nosync", &[]);
            fs::create_dir(&root).expect("a root");
            drop(SqliteStore::create(&root.join(RECORDS), clock()).expect("a record store"));
            drop(FsBlobStore::create(&root.join(BLOBS), Durability::NoSync).expect("a blob store"));
            assert_eq!(
                stores::open(&root).err(),
                Some(Error::NotFull(Durability::NoSync))
            );
            stores::remove(&root, &[]).expect("the root is removed");
        }

        pub(super) fn walk(dir: &Path) -> u64 {
            let mut bytes = 0;
            for entry in fs::read_dir(dir).expect("the directory reads") {
                let metadata =
                    fs::symlink_metadata(entry.expect("an entry").path()).expect("metadata");
                assert!(metadata.is_file(), "a store directory holds files alone");
                bytes += metadata.blocks() * 512;
            }
            bytes
        }

        fn draw(n: u64) -> u128 {
            let mut stream = Stream::keyed(0, 0x6964, n);
            let high = u128::from(stream.draw());
            (high << 64) | u128::from(stream.draw())
        }

        const START: u64 = 1_800_000_000_000;

        /// The test mints expected records independently to check the footprint readback.
        fn expected(count: usize) -> (Vec<Event>, BTreeMap<SourceId, (SourceCursor, u64)>) {
            let at = Timestamp::from_millis(START);
            let scopes: Vec<ScopeId> = (0..4)
                .map(|n| ScopeId::mint(at, draw(n)).expect("a scope"))
                .collect();
            let task = |t: u64| TaskId::mint(at, draw(4 + t)).expect("a task");
            let subject = |s: u64| SubjectId::mint(at, draw(504 + s)).expect("a subject");
            let source = |s: u64| SourceId::new(&format!("mix-source-{s}")).expect("a source");
            let mix = &mix::events(0)[..count];
            let mut events = Vec::new();
            let mut cursors = BTreeMap::new();
            for (i, event) in (0_u64..).zip(mix) {
                let time = Timestamp::from_millis(START + i);
                let scope = scopes[event.compartment as usize];
                let compartment = CompartmentId::of(scope);
                let bytes = payload(0, event.payload, event.len);
                let mut record = Event::new(
                    EventId::mint(time, draw(2_504 + 2 * i)).expect("an event id"),
                    DeliveryId::new(
                        source(event.source),
                        DeliveryKey::new(&event.delivery_key).expect("a key"),
                    ),
                    EventKind::new(&format!("mix.kind.{}", event.kind)).expect("a label"),
                    ContentHash::of(&bytes),
                    scope,
                    compartment,
                    time,
                );
                record.subjects = vec![subject(event.subject)];
                record.task = Some(task(event.task));
                record.correlation_id = event.correlated.then(|| {
                    CorrelationId::mint(time, draw(2_505 + 2 * i)).expect("a correlation id")
                });
                events.push(record);
                if i % footprint::CHUNK as u64 == 0 {
                    let cursor =
                        SourceCursor::new(source(event.source), 60_000, scope, compartment, time);
                    cursors
                        .entry(source(event.source))
                        .and_modify(|(_, puts)| *puts += 1)
                        .or_insert((cursor, 1));
                }
            }
            events.sort_by_key(|event| event.id);
            (events, cursors)
        }

        fn file_of(dir: &Path, compartment: CompartmentId) -> PathBuf {
            let hex: String = compartment
                .scope()
                .to_bytes()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            dir.join(BLOBS).join(format!("{hex}.db"))
        }

        #[test]
        fn footprint_of_2000_events_equals_a_walk_and_reads_back() {
            const COUNT: usize = 2_000;
            let compartments = compartments();
            let dir = scratch("footprint-2000", &compartments);
            let taken =
                footprint::footprint(&dir, COUNT).expect("the footprint takes the events in");
            assert_eq!(
                taken.bytes,
                walk(&dir.join(RECORDS)) + walk(&dir.join(BLOBS))
            );

            let mix = &mix::events(0)[..COUNT];
            let mut distinct: [BTreeSet<u32>; 4] = Default::default();
            let mut distinct_bytes = 0;
            for event in mix {
                if distinct[event.compartment as usize].insert(event.payload) {
                    distinct_bytes += event.len as u64;
                }
            }
            let writes: usize = distinct.iter().map(BTreeSet::len).sum();
            assert_eq!(taken.events, COUNT as u64);
            assert_eq!(taken.writes, writes as u64);
            assert_eq!(taken.distinct_bytes, distinct_bytes);

            let (events, cursors) = expected(COUNT);
            let records =
                SqliteStore::open(&dir.join(RECORDS), clock()).expect("the record store opens");
            let scanned: Vec<Record> = records
                .scan(RecordKind::Event)
                .expect("the events scan")
                .into_iter()
                .map(Versioned::into_record)
                .collect();
            assert_eq!(
                scanned,
                events.into_iter().map(Record::Event).collect::<Vec<_>>()
            );
            let scanned: BTreeMap<SourceId, (SourceCursor, u64)> = records
                .scan(RecordKind::SourceCursor)
                .expect("the cursors scan")
                .into_iter()
                .map(|row| match (row.version(), row.into_record()) {
                    (version, Record::SourceCursor(cursor)) => {
                        (cursor.source.clone(), (cursor, version))
                    }
                    (_, other) => panic!("a cursor was expected, got {other:?}"),
                })
                .collect();
            assert_eq!(
                scanned, cursors,
                "each cursor holds its first chunk's time and one version per chunk"
            );
            drop(records);

            let blobs = FsBlobStore::open(&dir.join(BLOBS)).expect("the blob store opens");
            assert_eq!(blobs.durability(), Durability::NoSync);
            for event in mix {
                let bytes = payload(0, event.payload, event.len);
                let compartment = compartments[event.compartment as usize];
                let read = blobs
                    .get(compartment, &ContentHash::of(&bytes))
                    .expect("the blob store reads");
                assert_eq!(
                    read.as_deref(),
                    Some(&bytes[..]),
                    "payload {}",
                    event.payload
                );
            }
            drop(blobs);
            for (compartment, own) in compartments.iter().zip(&distinct) {
                let flags = OpenFlags::SQLITE_OPEN_READ_ONLY;
                let connection = Connection::open_with_flags(file_of(&dir, *compartment), flags)
                    .expect("the compartment's file opens");
                let rows: i64 = connection
                    .query_row("SELECT count(*) FROM blob", [], |row| row.get(0))
                    .expect("the rows count");
                assert_eq!(
                    rows as usize,
                    own.len(),
                    "one row for each distinct payload"
                );
            }
            stores::remove(&dir, &compartments).expect("the stores are removed by name");
        }

        #[test]
        fn the_footprint_fails_where_an_engine_log_remains() {
            let compartments = compartments();
            let dir = scratch("footprint-log", &compartments);
            let taken = footprint::footprint(&dir, 30).expect("the footprint takes one chunk in");
            assert_eq!(footprint::allocated(&dir), Ok(taken.bytes));
            let planted = [
                dir.join(RECORDS)
                    .join(format!("{}-wal", tod_store_sqlite::FILE_NAME)),
                dir.join(RECORDS)
                    .join(format!("{}-shm", tod_store_sqlite::FILE_NAME)),
                file_of(&dir, compartments[0]).with_extension("db-wal"),
                file_of(&dir, compartments[3]).with_extension("db-shm"),
            ];
            for file in &planted {
                fs::write(file, b"").expect("a planted log name");
                assert_eq!(
                    footprint::allocated(&dir),
                    Err(FootprintError::LogRemains),
                    "{file:?}"
                );
                fs::remove_file(file).expect("the planted name is removed");
            }
            assert_eq!(footprint::allocated(&dir), Ok(taken.bytes));
            stores::remove(&dir, &compartments).expect("the stores are removed by name");
        }
    }

    #[cfg(all(feature = "store-sqlite", feature = "blob-fs"))]
    #[test]
    #[ignore = "takes the whole mix in; run it by name for the split a pull request states"]
    fn footprint_split() {
        use on_disk::{BLOBS, RECORDS, compartments, footprint, scratch, stores, walk};
        let compartments = compartments();
        let dir = scratch("footprint-split", &compartments);
        let taken = footprint::footprint(&dir, mix::EVENTS as usize).expect("the mix goes in");
        let records = walk(&dir.join(RECORDS));
        let blobs = walk(&dir.join(BLOBS));
        stores::remove(&dir, &compartments).expect("the stores are removed by name");
        println!(
            "records {records} blobs {blobs} distinct_bytes {} blobs_beyond {} distinct_payloads {}",
            taken.distinct_bytes,
            blobs - taken.distinct_bytes,
            taken.writes
        );
        assert_eq!(records + blobs, taken.bytes);
        let value = |measure| {
            let line = tod::measured_line(measure, &taken).expect("the whole mix gives a line");
            let start = line.rfind(' ').expect("a value") + 1;
            line[start..line.len() - 1].to_owned()
        };
        assert_eq!(value("hot_bytes"), (records + blobs).to_string());
        let per_event = (records + blobs) as f64 / mix::EVENTS as f64;
        let printed: f64 = value("bytes_per_event").parse().expect("a number");
        assert_eq!(printed, per_event);
    }
}
