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

    fn event_lines(events: &[mix::MixEvent]) -> Vec<u8> {
        let mut input = Vec::new();
        for event in events {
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
        input
    }

    #[test]
    fn events_and_first_payloads_hash_to_the_pinned_digest() {
        let events = events(0);
        let mut input = event_lines(&events);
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
        let mut orders = BTreeSet::new();
        let mut keys = BTreeSet::new();
        for seed in 0..4 {
            let events = events(seed);
            assert_eq!(events.len() as u64, mix::EVENTS);
            let order: Vec<u64> = events[..20].iter().map(|event| event.task).collect();
            assert!(orders.insert(order), "seed {seed} orders the events anew");
            assert!(
                keys.insert(events[0].delivery_key.clone()),
                "seed {seed} draws its own attributes"
            );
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

    /// A second event generator supplies the expected byte lengths, FNV-1a folds, and final lines.
    #[test]
    fn events_of_five_more_seeds_fold_to_the_second_generators_values() {
        for (seed, len, fold, last, last_made) in [
            (
                1,
                6_364_529,
                0x2521_956b_e21c_b219_u64,
                "0 1 328 916 7 0 28a85d4c-d75b-9f6e-4a1f-69a8076dc7c2 66994 1110",
                99_998,
            ),
            (
                2,
                6_364_648,
                0x02cd_74da_04e0_1456,
                "1 2 361 1814 6 0 848ad4b7-c10b-85ee-6439-c05bb5bbe755 74999 1281",
                99_999,
            ),
            (
                3,
                6_364_856,
                0xebe7_54c5_ebb0_9a9e,
                "0 1 496 1136 7 0 17d3d87b-5eb9-e400-4560-2ab19b6a8cf9 74999 518",
                99_999,
            ),
            (
                4_294_967_296,
                6_365_825,
                0x7a8c_a884_23b7_bf17,
                "3 7 95 492 4 0 c49e0178-309a-7251-06a6-0130f98c33fd 39714 413",
                99_998,
            ),
            (
                u64::MAX,
                6_365_386,
                0xfa00_ca00_828d_ec17,
                "0 1 132 264 0 1 f5281fae-93ab-0106-363f-2539f9075101 74999 3971",
                99_999,
            ),
        ] {
            let events = events(seed);
            let made = events
                .iter()
                .position(|event| event.payload == mix::DISTINCT - 1);
            assert_eq!(made, Some(last_made), "seed {seed}");
            let input = event_lines(&events);
            assert_eq!(input.len(), len, "seed {seed}");
            let text = std::str::from_utf8(&input).expect("the lines are text");
            assert_eq!(text.lines().last(), Some(last), "seed {seed}");
            let folded = input.iter().fold(0xcbf2_9ce4_8422_2325_u64, |hash, &byte| {
                (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
            });
            assert_eq!(folded, fold, "seed {seed}");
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
        assert_eq!(
            measured_line("hot_bytes", &at_floor).as_deref(),
            Some(r#"tod-measure {"measure": "hot_bytes", "value": 307200000}"#)
        );
        let above = Footprint {
            distinct_bytes: full.distinct_bytes + 1,
            ..full
        };
        assert_eq!(
            measured_line("hot_bytes", &above).as_deref(),
            Some(r#"tod-measure {"measure": "hot_bytes", "value": 400012345}"#),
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
            Footprint {
                distinct_bytes: full.distinct_bytes + 1,
                bytes: full.distinct_bytes,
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
        use std::fs::{self, DirBuilder, File, Permissions};
        use std::io::{ErrorKind, Write};
        use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, symlink};
        use std::path::{Path, PathBuf};
        use std::process::ExitCode;
        use std::sync::Arc;

        use rusqlite::{Connection, OpenFlags};
        use tod::Footprint;
        pub(super) use tod::footprint::{self, Error as FootprintError};
        use tod::mix::{self, Stream, payload};
        pub(super) use tod::stores::{self, BLOBS, Error, Place, RECORDS, Scratch, Unremoved};
        use tod_blob_fs::{Durability, FsBlobStore};
        use tod_core::port_error::{PortError, PortErrorKind};
        use tod_core::ports::blob_store::{BlobStore, InMemoryBlobStore};
        use tod_core::ports::record_store::{
            CommitError, DueIndex, Expect, InMemoryRecordStore, IndexEntry, PageLimit,
            PendingSummary, Record, RecordKind, RecordStore, Transaction, Versioned,
        };
        use tod_core::records::{
            CompartmentId, ContentHash, CorrelationId, DeliveryId, DeliveryKey, Event, EventId,
            EventKind, Key, ScopeId, SourceCursor, SourceId, SubjectId, TaskId, TextError,
            Timestamp,
        };
        use tod_store_sqlite::{OpenError, Phase, SqliteStore};

        pub(super) fn scratch(case: &str) -> Scratch {
            Scratch::new(
                Path::new(env!("CARGO_TARGET_TMPDIR")),
                &format!("mix-{case}"),
            )
            .expect("a new scratch directory")
        }

        /// `close` removes the case's own directory after the case has removed its contents by name.
        pub(super) fn close(case: Scratch) {
            let dir = case.path().to_path_buf();
            case.remove(&[], std::slice::from_ref(&dir))
                .expect("the case's directory is removed");
            assert!(!dir.exists(), "the case's directory is gone");
        }

        fn names(dir: &Path) -> Vec<String> {
            let entries = fs::read_dir(dir).expect("the directory reads");
            let mut names: Vec<String> = entries
                .map(|entry| entry.expect("an entry").file_name())
                .map(|name| name.into_string().expect("a text name"))
                .collect();
            names.sort_unstable();
            names
        }

        fn private_dir(dir: &Path) {
            DirBuilder::new()
                .mode(0o700)
                .create(dir)
                .expect("a private directory");
            fs::set_permissions(dir, Permissions::from_mode(0o700)).expect("the mode is set");
        }

        fn plant(file: &Path, bytes: &[u8]) {
            File::create_new(file)
                .and_then(|mut planted| planted.write_all(bytes))
                .expect("a planted file");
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

        fn short(dir: &Path) -> Result<Footprint, FootprintError> {
            footprint::footprint(dir, 30)
        }

        fn store_bytes(root: &Path) -> (Option<Vec<u8>>, Option<Vec<u8>>) {
            (
                fs::read(root.join("records").join("store.db")).ok(),
                fs::read(root.join("blobs").join("LAYOUT")).ok(),
            )
        }

        const SAMPLES: usize = 8;

        /// A store clock frozen at a value at or below `called` reads below `low`. The host clock must advance
        /// from `called` to `low`; `before == called` and `low == high` are valid.
        fn read_between(
            mut before: Timestamp,
            mut host: impl FnMut() -> Timestamp,
            mut store: impl FnMut() -> Timestamp,
        ) -> [Timestamp; 4] {
            for _ in 0..SAMPLES {
                let called = host();
                std::thread::sleep(std::time::Duration::from_millis(1));
                let low = host();
                let now = store();
                let high = host();
                if before <= called && called < low && low <= high {
                    return [before, low, now, high];
                }
                before = host();
            }
            panic!("the host's clock stood still or stepped back in each of {SAMPLES} samples");
        }

        #[test]
        fn a_host_clock_that_stands_or_steps_back_is_read_again() {
            let at = Timestamp::from_millis;
            let sample = |host: &[u64], store: &[u64]| {
                let mut host = host.iter().copied().map(at);
                let mut store = store.iter().copied().map(at);
                let read = read_between(
                    at(999),
                    || host.next().expect("a host reading for each call"),
                    || store.next().expect("a store reading for each sample"),
                );
                assert_eq!(
                    (host.next(), store.next()),
                    (None, None),
                    "every scripted reading is taken"
                );
                read
            };
            assert_eq!(
                sample(&[1000, 1001, 1003], &[1002]),
                [999, 1001, 1002, 1003].map(at),
                "readings that rise are returned as read"
            );
            assert_eq!(
                sample(&[1000, 1001, 1003], &[1000]),
                [999, 1001, 1000, 1003].map(at),
                "a store reading below the interval is returned as read"
            );
            assert_eq!(
                sample(&[1000, 1001, 1000, 1000, 1001, 1002, 1004], &[1002, 1003]),
                [1000, 1002, 1003, 1004].map(at),
                "a step back behind the store's reading"
            );
            assert_eq!(
                sample(&[1000, 900, 901, 901, 902, 903, 905], &[900, 904]),
                [901, 903, 904, 905].map(at),
                "a step back in the wait"
            );
            assert_eq!(
                sample(&[900, 901, 902, 902, 903, 904, 906], &[901, 905]),
                [902, 904, 905, 906].map(at),
                "a step back behind the reading ahead of the constructor"
            );
            assert_eq!(
                sample(&[1000, 1000, 1000, 1000, 1001, 1002, 1002], &[1000, 1002]),
                [1000, 1002, 1002, 1002].map(at),
                "a host clock that stands still across the wait"
            );
        }

        #[test]
        #[should_panic(
            expected = "the host's clock stood still or stepped back in each of 8 samples"
        )]
        fn a_host_clock_that_never_rises_ends_the_sampling() {
            let at = Timestamp::from_millis;
            read_between(at(1000), || at(1000), || at(1000));
        }

        #[test]
        fn stores_create_and_open_both_and_refuse_one_of_two() {
            let case = scratch("stores");
            let compartment = compartments()[0];
            let root = case.path().join("root");
            assert_eq!(
                stores::open(&root).err(),
                Some(Error::Root(ErrorKind::NotFound))
            );
            assert!(!root.exists(), "open on an absent root creates nothing");
            let before = tod_store_sqlite::system_clock();
            let made = stores::create(&root).expect("both stores are made");
            let [before, low, now, high] =
                read_between(before, tod_store_sqlite::system_clock, || {
                    made.records.now().expect("the clock reads")
                });
            assert!(now >= before, "create passes the system clock");
            assert!(
                (low..=high).contains(&now),
                "create passes the system clock, read after the call: {low:?} <= {now:?} <= {high:?}"
            );
            assert_eq!(made.blobs.durability(), Durability::Full);
            assert_eq!(fs::metadata(&root).expect("the root").mode() & 0o777, 0o700);
            drop(made);
            assert!(root.join("records").join("store.db").is_file());
            assert!(root.join("blobs").join("LAYOUT").is_file());
            let opened = stores::open(&root).expect("both stores open again");
            let [before, low, now, high] =
                read_between(before, tod_store_sqlite::system_clock, || {
                    opened.records.now().expect("the clock reads")
                });
            assert!(now >= before, "open passes the system clock");
            assert!(
                (low..=high).contains(&now),
                "open passes the system clock, read after the call: {low:?} <= {now:?} <= {high:?}"
            );
            assert_eq!(opened.blobs.durability(), Durability::Full);
            opened
                .blobs
                .put(compartment, b"a payload the refusal keeps")
                .expect("a payload goes in");
            drop(opened);
            let held = pair_bytes(&root);
            let made = |name: &str| held.iter().any(|(held, _)| held == name);
            assert!(
                made("records/store.db") && made("blobs/LAYOUT") && held.len() >= 3,
                "the pair holds the record store's file, the marker and a compartment's file: {:?} {:?}",
                names(&root.join(RECORDS)),
                names(&root.join(BLOBS))
            );
            assert_eq!(
                stores::create(&root).err(),
                Some(Error::Records(OpenError::PathExists)),
                "create refuses existing stores"
            );
            assert!(
                pair_bytes(&root) == held,
                "create's refusal keeps both stores' files and bytes: {:?} {:?}",
                names(&root.join(RECORDS)),
                names(&root.join(BLOBS))
            );
            assert_eq!(names(&root), [BLOBS, RECORDS], "the root's two names");
            case.remove_stores(&root, &[compartment])
                .expect("the stores are removed by name");

            let root = case.path().join("bare");
            drop(stores::create(&root).expect("both stores are made"));
            drop(stores::open(&root).expect("both stores open again"));
            let held = pair_bytes(&root);
            assert_eq!(
                stores::create(&root).err(),
                Some(Error::Records(OpenError::PathExists)),
                "create refuses existing stores that hold no payload"
            );
            assert!(
                pair_bytes(&root) == held,
                "create's refusal keeps the files and bytes of stores that hold no payload: {:?} {:?}",
                names(&root.join(RECORDS)),
                names(&root.join(BLOBS))
            );
            case.remove_stores(&root, &[])
                .expect("the stores that hold no payload are removed by name");

            let pair = case.path().join("dotdot");
            private_dir(&pair);
            private_dir(&pair.join("anchor"));
            drop(stores::create(&pair.join("anchor").join("..")).expect("both stores are made"));
            assert!(pair.join("records").join("store.db").is_file());
            assert!(pair.join("blobs").join("LAYOUT").is_file());
            case.remove(&[], &[pair.join("anchor")])
                .expect("the anchor is removed");
            case.remove_stores(&pair, &[])
                .expect("the stores are removed by name");

            let root = case.path().join("0755");
            private_dir(&root);
            fs::set_permissions(&root, Permissions::from_mode(0o755)).expect("the mode is set");
            drop(stores::create(&root).expect("a root of mode 0755 takes both stores"));
            assert_eq!(fs::metadata(&root).expect("the root").mode() & 0o777, 0o755);
            drop(stores::open(&root).expect("a root of mode 0755 opens"));
            case.remove_stores(&root, &[])
                .expect("the stores are removed by name");

            let root = case.path().join("file");
            plant(&root, b"a file");
            for refused in [stores::create(&root).err(), stores::open(&root).err()] {
                assert_eq!(refused, Some(Error::Root(ErrorKind::NotADirectory)));
            }
            assert_eq!(fs::read(&root).ok(), Some(b"a file".to_vec()));
            case.remove(&[root], &[]).expect("the file is removed");

            let root = case.path().join("empty");
            private_dir(&root);
            assert_eq!(
                stores::open(&root).err(),
                Some(Error::Blobs(tod_blob_fs::OpenError::NotDirectory)),
                "open refuses an empty root"
            );
            assert!(empty(&root), "open on an empty root creates nothing");
            case.remove_stores(&root, &[]).expect("the root is removed");

            let parent = case.path().join("parent");
            private_dir(&parent);
            let root = parent.join("root");
            fs::set_permissions(&parent, Permissions::from_mode(0o500)).expect("the mode is set");
            let writes_anyway = fs::create_dir(parent.join("probe")).is_ok();
            let refused = stores::create(&root).err();
            fs::set_permissions(&parent, Permissions::from_mode(0o700)).expect("the mode is set");
            if writes_anyway {
                case.remove(&[], &[parent.join("probe")])
                    .expect("the probe is removed");
                case.remove_stores(&root, &[])
                    .expect("the stores are removed by name");
            } else {
                assert_eq!(
                    refused,
                    Some(Error::Root(ErrorKind::PermissionDenied)),
                    "create refuses a root it cannot make"
                );
                assert!(empty(&parent), "a refused create makes nothing");
            }
            fs::set_permissions(&parent, Permissions::from_mode(0o300)).expect("the mode is set");
            let reads_anyway = File::open(&parent).is_ok();
            let refused = stores::create(&root).err();
            fs::set_permissions(&parent, Permissions::from_mode(0o700)).expect("the mode is set");
            if reads_anyway {
                case.remove_stores(&root, &[])
                    .expect("the probed stores are removed by name");
            } else {
                assert_eq!(
                    refused,
                    Some(Error::Root(ErrorKind::PermissionDenied)),
                    "create stops at the open of the root's parent, ahead of its sync"
                );
                assert!(empty(&root), "no store precedes the parent's sync");
            }
            drop(stores::create(&root).expect("both stores are made on a retry"));
            case.remove_stores(&root, &[])
                .expect("the stores are removed by name");
            case.remove(&[], &[parent]).expect("the parent is removed");

            let root = case.path().join("records-only");
            private_dir(&root);
            drop(SqliteStore::create(&root.join("records"), clock()).expect("a record store"));
            let held = file_bytes(&root.join(RECORDS));
            assert!(
                held.iter().any(|(name, _)| name == "store.db"),
                "the lone record store holds its file"
            );
            assert_eq!(stores::create(&root).err(), Some(Error::OneOfTwo));
            assert!(
                file_bytes(&root.join(RECORDS)) == held,
                "create's refusal keeps the record store's files and bytes: {:?}",
                names(&root.join(RECORDS))
            );
            assert_eq!(stores::open(&root).err(), Some(Error::OneOfTwo));
            assert!(
                file_bytes(&root.join(RECORDS)) == held,
                "open's refusal keeps the record store's files and bytes: {:?}",
                names(&root.join(RECORDS))
            );
            assert!(!root.join(BLOBS).exists(), "a refusal makes no blob store");
            case.remove_stores(&root, &[]).expect("the root is removed");

            let root = case.path().join("blobs-only");
            private_dir(&root);
            let blobs =
                FsBlobStore::create(&root.join(BLOBS), Durability::Full).expect("a blob store");
            blobs
                .put(compartment, b"a payload the refusals keep")
                .expect("a payload goes in");
            drop(blobs);
            let held = file_bytes(&root.join(BLOBS));
            assert!(
                held.iter().any(|(name, _)| name == "LAYOUT") && held.len() >= 2,
                "the lone blob store holds its marker and a compartment's file: {held:?}"
            );
            let kept = |call: &str| {
                assert!(
                    file_bytes(&root.join(BLOBS)) == held,
                    "{call}: the refusal keeps the blob store's files and bytes: {:?}",
                    names(&root.join(BLOBS))
                );
                assert!(
                    !root.join(RECORDS).exists(),
                    "{call}: the refusal makes no record store"
                );
            };
            assert_eq!(stores::create(&root).err(), Some(Error::OneOfTwo));
            kept("create");
            assert_eq!(stores::open(&root).err(), Some(Error::OneOfTwo));
            kept("open");
            assert_eq!(
                footprint::footprint(&root, 30).err(),
                Some(FootprintError::Dir(ErrorKind::AlreadyExists)),
                "the footprint refuses a root that holds a store"
            );
            kept("the footprint");
            assert_eq!(stores::open(&root).err(), Some(Error::OneOfTwo));
            kept("the last open");
            case.remove_stores(&root, &[compartment])
                .expect("the root is removed");

            let root = case.path().join("nosync");
            private_dir(&root);
            drop(SqliteStore::create(&root.join(RECORDS), clock()).expect("a record store"));
            let blobs =
                FsBlobStore::create(&root.join(BLOBS), Durability::NoSync).expect("a blob store");
            blobs
                .put(compartment, b"a payload the refusal keeps")
                .expect("a payload goes in");
            drop(blobs);
            let held = pair_bytes(&root);
            let made = |name: &str| held.iter().any(|(held, _)| held == name);
            assert!(
                made("records/store.db") && made("blobs/LAYOUT") && held.len() >= 3,
                "the pair holds the record store's file, the marker and a compartment's file: {:?} {:?}",
                names(&root.join(RECORDS)),
                names(&root.join(BLOBS))
            );
            assert_eq!(
                stores::open(&root).err(),
                Some(Error::NotFull(Durability::NoSync))
            );
            assert!(
                pair_bytes(&root) == held,
                "open's refusal keeps both stores' files and bytes: {:?} {:?}",
                names(&root.join(RECORDS)),
                names(&root.join(BLOBS))
            );
            assert_eq!(names(&root), [BLOBS, RECORDS], "the root's two names");
            case.remove_stores(&root, &[compartment])
                .expect("the root is removed");

            let root = case.path().join("nosync-bare");
            private_dir(&root);
            drop(SqliteStore::create(&root.join(RECORDS), clock()).expect("a record store"));
            drop(FsBlobStore::create(&root.join(BLOBS), Durability::NoSync).expect("a blob store"));
            let held = pair_bytes(&root);
            assert_eq!(
                stores::open(&root).err(),
                Some(Error::NotFull(Durability::NoSync)),
                "open refuses a blob store of another durability that holds no payload"
            );
            assert!(
                pair_bytes(&root) == held,
                "open's refusal keeps the files and bytes of stores that hold no payload: {:?} {:?}",
                names(&root.join(RECORDS)),
                names(&root.join(BLOBS))
            );
            case.remove_stores(&root, &[])
                .expect("the root that holds no payload is removed");
            close(case);
        }

        #[test]
        fn stores_refuse_an_exposed_or_linked_root() {
            let case = scratch("stores-exposed");
            let closed = case.path().join("closed");
            drop(stores::create(&closed).expect("both stores are made"));
            fs::set_permissions(&closed, Permissions::from_mode(0o600)).expect("the mode is set");
            let enters_anyway = fs::symlink_metadata(closed.join(RECORDS)).is_ok();
            let refused = [stores::create(&closed).err(), stores::open(&closed).err()];
            fs::set_permissions(&closed, Permissions::from_mode(0o700)).expect("the mode is set");
            if !enters_anyway {
                for refused in refused {
                    assert_eq!(
                        refused,
                        Some(Error::Root(ErrorKind::PermissionDenied)),
                        "a root that cannot be searched is refused as a root"
                    );
                }
            }
            case.remove_stores(&closed, &[])
                .expect("the stores are removed by name");

            let root = case.path().join("exposed");
            private_dir(&root);
            for mode in [0o770, 0o757] {
                fs::set_permissions(&root, Permissions::from_mode(mode)).expect("the mode is set");
                for refused in [stores::create(&root).err(), stores::open(&root).err()] {
                    assert_eq!(
                        refused,
                        Some(Error::Root(ErrorKind::PermissionDenied)),
                        "{mode:o}"
                    );
                }
                assert_eq!(
                    footprint::footprint(&root, 30).err(),
                    Some(FootprintError::Dir(ErrorKind::PermissionDenied)),
                    "{mode:o}"
                );
                assert!(empty(&root), "a refused root stays empty");
                assert_eq!(fs::metadata(&root).expect("the root").mode() & 0o777, mode);
            }
            fs::set_permissions(&root, Permissions::from_mode(0o700)).expect("the mode is set");
            drop(stores::create(&root).expect("both stores are made"));
            let held = store_bytes(&root);
            for (dir, mode, place) in [
                (root.clone(), 0o770, Place::Stores),
                (root.clone(), 0o757, Place::Stores),
                (root.join(RECORDS), 0o770, Place::Records),
                (root.join(BLOBS), 0o757, Place::Blobs),
                (case.path().to_path_buf(), 0o770, Place::Run),
            ] {
                fs::set_permissions(&dir, Permissions::from_mode(mode)).expect("the mode is set");
                assert_eq!(
                    case.remove_stores(&root, &[]),
                    Err(Unremoved(place, ErrorKind::PermissionDenied)),
                    "{dir:?} {mode:o}"
                );
                assert_eq!(
                    store_bytes(&root),
                    held,
                    "a refused removal deletes nothing"
                );
                fs::set_permissions(&dir, Permissions::from_mode(0o700)).expect("the mode is set");
            }
            case.remove_stores(&root, &[])
                .expect("the stores are removed by name");

            private_dir(&root);
            let target = root.join("target");
            let link = root.join("link");
            private_dir(&target);
            symlink(&target, &link).expect("a link to the root");
            for path in [link.clone(), link.join("")] {
                for refused in [stores::create(&path).err(), stores::open(&path).err()] {
                    assert_eq!(refused, Some(Error::Root(ErrorKind::NotADirectory)));
                }
                assert_eq!(
                    footprint::footprint(&path, 30).err(),
                    Some(FootprintError::Dir(ErrorKind::NotADirectory))
                );
            }
            assert!(empty(&target), "the link's target stays empty");
            drop(stores::create(&target).expect("a pair of stores behind the link"));
            let held = store_bytes(&target);
            assert!(held.0.is_some() && held.1.is_some());
            for path in [link.clone(), link.join("")] {
                assert_eq!(
                    case.remove_stores(&path, &[]),
                    Err(Unremoved(Place::Stores, ErrorKind::NotADirectory)),
                    "{path:?}"
                );
                assert_eq!(
                    store_bytes(&target),
                    held,
                    "the link's target keeps its stores"
                );
            }
            case.remove(&[link], &[]).expect("the link is removed");
            case.remove_stores(&target, &[])
                .expect("the target's stores are removed by name");

            let existing = root.join("existing");
            private_dir(&existing);
            let compartments = compartments();
            let taken = footprint::footprint(&existing, 30).expect("an existing private directory");
            assert_eq!(taken.events, 30);
            let blobs = FsBlobStore::open(&existing.join(BLOBS)).expect("the blob store opens");
            assert_eq!(blobs.durability(), Durability::NoSync);
            drop(blobs);
            case.remove_stores(&existing, &compartments)
                .expect("the stores are removed by name");
            case.remove_stores(&root, &[]).expect("the root is removed");
            close(case);
        }

        #[test]
        fn remove_refuses_a_linked_store_and_an_unexpected_name() {
            let case = scratch("remove");
            let outside = case.path().join("sentinel");
            drop(stores::create(&outside).expect("a sentinel pair of stores"));
            let held = store_bytes(&outside);
            let root = case.path().join("linked");
            for (name, sibling, file, place) in [
                (RECORDS, BLOBS, "LAYOUT", Place::Records),
                (BLOBS, RECORDS, "store.db", Place::Blobs),
            ] {
                private_dir(&root);
                symlink(outside.join(name), root.join(name)).expect("a linked store");
                private_dir(&root.join(sibling));
                plant(&root.join(sibling).join(file), b"sibling");
                assert_eq!(
                    case.remove_stores(&root, &[]),
                    Err(Unremoved(place, ErrorKind::NotADirectory)),
                    "{name}"
                );
                assert_eq!(
                    store_bytes(&outside),
                    held,
                    "the linked store keeps its files"
                );
                assert_eq!(
                    fs::read(root.join(sibling).join(file)).ok(),
                    Some(b"sibling".to_vec()),
                    "the check precedes every removal"
                );
                let files = [root.join(name), root.join(sibling).join(file)];
                case.remove(&files, &[root.join(sibling), root.clone()])
                    .expect("the link, the sibling and the root are removed");
            }

            drop(stores::create(&root).expect("both stores are made"));
            let planted = root.join(RECORDS).join("planted");
            plant(&planted, b"kept");
            let Unremoved(named, nonempty) = case
                .remove(&[], &[root.join(RECORDS)])
                .expect_err("the record store's directory holds files");
            assert_eq!(named, Place::Named(0), "the one name given");
            assert_eq!(
                case.remove_stores(&root, &[]),
                Err(Unremoved(Place::Records, nonempty)),
                "a name outside the list stops it"
            );
            assert_eq!(fs::read(&planted).ok(), Some(b"kept".to_vec()));
            case.remove(&[planted], &[])
                .expect("the planted name is removed");
            plant(
                &root.join(BLOBS).join(".new-LAYOUT"),
                b"a marker in the making",
            );
            case.remove_stores(&root, &[])
                .expect("the stores are removed by name");
            assert!(!root.exists(), "the root is gone");
            case.remove_stores(&outside, &[])
                .expect("the sentinel is removed");
            let root = Path::new(env!("CARGO_TARGET_TMPDIR")).to_path_buf();
            for path in [outside.join("..").join(".."), case.path().join(".."), root] {
                assert_eq!(
                    case.remove(&[], std::slice::from_ref(&path)),
                    Err(Unremoved(Place::Named(0), ErrorKind::InvalidInput)),
                    "{path:?}"
                );
            }
            close(case);
        }

        #[test]
        fn a_run_makes_a_new_directory_and_leaves_a_pair_at_the_measures_name() {
            let case = scratch("bench-fixed");
            let fixed = case.path().join("hot_bytes");
            drop(stores::create(&fixed).expect("a pair at the name an earlier bench used"));
            let held = store_bytes(&fixed);
            assert!(
                held.0.is_some() && held.1.is_some(),
                "the pair holds both files"
            );
            let line =
                footprint::run("hot_bytes", case.path(), short).expect_err("a short take-in");
            assert!(
                line.starts_with("the bench failed to read a line from the footprint"),
                "{line}"
            );
            assert!(
                store_bytes(&fixed) == held,
                "the pair at the fixed name stands"
            );
            drop(stores::open(&fixed).expect("the pair at the fixed name opens"));
            assert_eq!(
                names(case.path()),
                ["hot_bytes"],
                "the run removed its directory"
            );

            let absolute = fixed.to_str().expect("a text path").to_owned();
            for name in ["../hot_bytes", "hot_bytes/records", absolute.as_str()] {
                assert_eq!(
                    footprint::run(name, case.path(), short).err(),
                    Some("the bench failed to make the run's directory: InvalidInput".to_owned()),
                    "{name}"
                );
            }
            assert_eq!(
                names(case.path()),
                ["hot_bytes"],
                "a refused name makes nothing"
            );
            assert!(
                store_bytes(&fixed) == held,
                "the pair stands after the refusals"
            );
            case.remove_stores(&fixed, &[])
                .expect("the pair is removed by name");
            close(case);
        }

        #[test]
        fn a_run_beneath_a_group_writable_directory_removes_nothing() {
            let compartments = compartments();
            let case = scratch("bench-exposed");
            let open = case.path().join("open-root-tod-marker");
            private_dir(&open);
            fs::set_permissions(&open, Permissions::from_mode(0o770)).expect("the mode is set");
            let mut held = Vec::new();
            let refused = footprint::run("hot_bytes", &open, |dir| {
                let taken = short(dir);
                held = pair_bytes(dir);
                taken
            })
            .expect_err("a group-writable root");
            let left = names(&open);
            assert_eq!(left.len(), 1, "the run leaves its directory: {left:?}");
            let prefix = format!("hot_bytes-0-{}-", std::process::id());
            assert!(left[0].starts_with(&prefix), "{left:?}");
            assert_eq!(
                refused,
                "the bench failed to remove the run's directory after the run: \
                 Unremoved(Root, PermissionDenied)"
            );
            assert!(
                !refused.contains('/') && !refused.contains("tod-marker"),
                "the line names no path: {refused}"
            );
            let run = open.join(&left[0]);
            let made = |name: &str| held.iter().any(|(held, _)| held == name);
            assert!(
                made("records/store.db") && made("blobs/LAYOUT") && held.len() >= 6,
                "the take-in made both stores and the compartments' files: {held:?}"
            );
            assert!(
                pair_bytes(&run) == held,
                "the refused removal keeps every file of the stores and every byte"
            );
            assert_eq!(
                case.remove_stores(&run, &compartments),
                Err(Unremoved(Place::Above, ErrorKind::PermissionDenied)),
                "a directory between the run's directory and the one given takes a label of its own"
            );
            assert!(
                pair_bytes(&run) == held,
                "the refused removal keeps every file"
            );
            fs::set_permissions(&open, Permissions::from_mode(0o700)).expect("the mode is set");
            let blocked = file_of(&run, compartments[2]).with_extension("db-wal");
            private_dir(&blocked);
            let unlinked = fs::remove_file(&blocked).expect_err("an unlink refuses a directory");
            assert_eq!(
                case.remove_stores(&run, &compartments),
                Err(Unremoved(Place::Compartment(2), unlinked.kind())),
                "a compartment's file is named by its index"
            );
            case.remove(&[], &[blocked])
                .expect("the planted directory is removed");
            case.remove_stores(&run, &compartments)
                .expect("the run's stores are removed by name");
            let full =
                fs::remove_dir(case.path()).expect_err("the case's directory holds the root");
            assert_eq!(
                case.remove(&[], &[case.path().to_path_buf()]),
                Err(Unremoved(Place::Run, full.kind())),
                "the run's directory holds the root of the run"
            );
            let planted = open.join("planted");
            plant(&planted, b"kept");
            fs::set_permissions(&open, Permissions::from_mode(0o770)).expect("the mode is set");
            assert_eq!(
                case.remove(std::slice::from_ref(&planted), &[]),
                Err(Unremoved(Place::Above, ErrorKind::PermissionDenied)),
                "a directory between a name and the run's directory takes a label of its own"
            );
            fs::set_permissions(&open, Permissions::from_mode(0o700)).expect("the mode is set");
            assert_eq!(fs::read(&planted).ok(), Some(b"kept".to_vec()));
            case.remove(&[planted], &[open])
                .expect("the planted file and the root of the run are removed");
            close(case);
        }

        fn file_bytes(dir: &Path) -> Vec<(String, Vec<u8>)> {
            names(dir)
                .into_iter()
                .map(|name| {
                    let bytes = fs::read(dir.join(&name)).expect("a store file reads");
                    (name, bytes)
                })
                .collect()
        }

        fn pair_bytes(root: &Path) -> Vec<(String, Vec<u8>)> {
            let mut held = Vec::new();
            for store in [RECORDS, BLOBS] {
                for (name, bytes) in file_bytes(&root.join(store)) {
                    held.push((format!("{store}/{name}"), bytes));
                }
            }
            held
        }

        #[test]
        fn a_run_keeps_every_byte_of_a_pair_its_take_in_refused() {
            let case = scratch("bench-refused");
            for refusal in [
                FootprintError::Dir(ErrorKind::AlreadyExists),
                FootprintError::Records(OpenError::PathExists),
                FootprintError::Blobs(tod_blob_fs::OpenError::PathExists),
            ] {
                let (mut held, mut refused) = (Vec::new(), None);
                let line = footprint::run("hot_bytes", case.path(), |dir| {
                    drop(stores::create(dir).expect("a pair placed ahead of the take-in's check"));
                    held = pair_bytes(dir);
                    let taken = match refusal {
                        FootprintError::Dir(_) => footprint::footprint(dir, 30),
                        FootprintError::Records(_) => {
                            SqliteStore::create(&dir.join(RECORDS), clock())
                                .map(|_| Footprint::default())
                                .map_err(FootprintError::Records)
                        }
                        _ => FsBlobStore::create(&dir.join(BLOBS), Durability::NoSync)
                            .map(|_| Footprint::default())
                            .map_err(FootprintError::Blobs),
                    };
                    refused = taken.clone().err();
                    taken
                })
                .expect_err("the take-in refuses the pair");
                assert_eq!(
                    refused.as_ref(),
                    Some(&refusal),
                    "the take-in's own refusal"
                );
                assert_eq!(
                    line,
                    format!("the bench failed to take the mix in: {refusal:?}")
                );
                let left = names(case.path());
                assert_eq!(left.len(), 1, "the run's directory stands: {left:?}");
                let run = case.path().join(&left[0]);
                assert!(held.len() >= 2, "the pair holds its two files: {held:?}");
                assert!(
                    pair_bytes(&run) == held,
                    "{refusal:?}: the pair keeps every byte"
                );
                case.remove_stores(&run, &[])
                    .expect("the placed pair is removed by name");
            }
            close(case);
        }

        #[test]
        fn a_run_keeps_every_byte_beneath_a_blob_root_its_create_cannot_list() {
            let compartment = compartments()[0];
            let case = scratch("bench-unlisted");
            let (mut run, mut records, mut planted) = (PathBuf::new(), Vec::new(), Vec::new());
            let (mut listed, mut refused) = (Ok(()), None);
            let line = footprint::run("hot_bytes", case.path(), |dir| {
                run = dir.to_path_buf();
                drop(
                    SqliteStore::create(&dir.join(RECORDS), clock())
                        .expect("the run's record store"),
                );
                records = file_bytes(&dir.join(RECORDS));
                let blobs = dir.join(BLOBS);
                private_dir(&blobs);
                plant(&blobs.join("LAYOUT"), b"a marker this run never wrote");
                plant(
                    &file_of(dir, compartment),
                    b"a compartment's file this run never made",
                );
                planted = file_bytes(&blobs);
                fs::set_permissions(&blobs, Permissions::from_mode(0o300))
                    .expect("the mode is set");
                listed = fs::read_dir(&blobs).map(drop);
                let taken = FsBlobStore::create(&blobs, Durability::NoSync)
                    .map(|_| Footprint::default())
                    .map_err(FootprintError::Blobs);
                refused = taken.clone().err();
                taken
            })
            .expect_err("the create refuses the planted directory");
            let blobs = run.join(BLOBS);
            let mode = fs::symlink_metadata(&blobs).map(|found| found.mode() & 0o7777);
            let restored = fs::set_permissions(&blobs, Permissions::from_mode(0o700));
            let (refusal, stops) = match &listed {
                Err(unlisted) => (
                    tod_blob_fs::OpenError::Failed {
                        step: "read the root",
                        class: tod_blob_fs::ErrorClass::Io,
                        code: unlisted.raw_os_error().unwrap_or(0),
                    },
                    "the create stops at its read of the root",
                ),
                Ok(()) => {
                    println!(
                        "this process lists a directory of mode 0300, so the create answers \
                         PathExists"
                    );
                    (
                        tod_blob_fs::OpenError::PathExists,
                        "the create refuses a root it lists and finds holding files",
                    )
                }
            };
            let refusal = FootprintError::Blobs(refusal);
            assert_eq!(refused.as_ref(), Some(&refusal), "{stops}");
            assert_eq!(
                line,
                format!("the bench failed to take the mix in: {refusal:?}")
            );
            assert_eq!(planted.len(), 2, "the step planted two files: {planted:?}");
            for (name, bytes) in &planted {
                assert_eq!(
                    fs::read(blobs.join(name)).ok().as_ref(),
                    Some(bytes),
                    "{name}: a planted file stands with its bytes"
                );
            }
            let left = names(case.path());
            assert_eq!(left.len(), 1, "the run's directory stands: {left:?}");
            assert_eq!(case.path().join(&left[0]), run, "at the name the run made");
            assert_eq!(
                mode.ok(),
                Some(0o300),
                "the planted directory keeps its mode"
            );
            restored.expect("the planted directory takes mode 0700");
            assert_eq!(names(&run), [BLOBS, RECORDS], "the run's directory");
            assert!(
                file_bytes(&blobs) == planted,
                "the planted directory holds its two files alone: {:?}",
                names(&blobs)
            );
            assert!(
                records
                    .iter()
                    .any(|(name, _)| name == tod_store_sqlite::FILE_NAME),
                "the step made the record store's file: {:?}",
                names(&run.join(RECORDS))
            );
            assert!(
                file_bytes(&run.join(RECORDS)) == records,
                "the record store keeps its files and bytes: {:?}",
                names(&run.join(RECORDS))
            );
            case.remove_stores(&run, &[compartment])
                .expect("the planted names and the record store are removed by name");
            close(case);
        }

        #[test]
        fn a_run_removes_its_stores_behind_a_failed_take_in() {
            let compartments = compartments();
            let case = scratch("bench-failed");
            let mut made = false;
            let line = footprint::run("hot_bytes", case.path(), |dir| {
                footprint::footprint(dir, 30).expect("the mix's first chunk goes in");
                made = dir
                    .join(RECORDS)
                    .join(tod_store_sqlite::FILE_NAME)
                    .is_file()
                    && compartments.iter().all(|at| file_of(dir, *at).is_file());
                Err(FootprintError::Mint)
            })
            .expect_err("the take-in fails");
            assert!(
                made,
                "the take-in made the record store and each compartment's file"
            );
            assert_eq!(line, "the bench failed to take the mix in: Mint");
            assert!(
                names(case.path()).is_empty(),
                "the run removed its directory"
            );
            close(case);
        }

        #[test]
        fn a_run_keeps_the_stores_behind_another_error_of_a_create() {
            let compartments = compartments();
            let case = scratch("bench-adapter");
            for refusal in [
                FootprintError::Records(OpenError::NotRegularFile),
                FootprintError::Blobs(tod_blob_fs::OpenError::NotDirectory),
            ] {
                let mut held = Vec::new();
                let line = footprint::run("hot_bytes", case.path(), |dir| {
                    footprint::footprint(dir, 30).expect("the mix's first chunk goes in");
                    held = pair_bytes(dir);
                    Err(refusal.clone())
                })
                .expect_err("the take-in fails");
                let made = |name: &str| held.iter().any(|(held, _)| held == name);
                assert!(
                    made("records/store.db") && made("blobs/LAYOUT") && held.len() >= 6,
                    "{refusal:?}: the step made both stores and the compartments' files"
                );
                assert_eq!(
                    line,
                    format!("the bench failed to take the mix in: {refusal:?}")
                );
                let left = names(case.path());
                assert_eq!(
                    left.len(),
                    1,
                    "{refusal:?}: the run's directory stands: {left:?}"
                );
                let run = case.path().join(&left[0]);
                assert!(
                    pair_bytes(&run) == held,
                    "{refusal:?}: the stores keep every file and every byte"
                );
                case.remove_stores(&run, &compartments)
                    .expect("the kept stores are removed by name");
            }
            close(case);
        }

        #[test]
        fn a_run_removes_its_stores_behind_each_error_past_the_creates() {
            let compartments = compartments();
            let case = scratch("bench-past");
            for refusal in [
                FootprintError::Text(TextError::Empty),
                FootprintError::Put(planted()),
                FootprintError::Clock(planted()),
                FootprintError::Commit(CommitError::Invalid),
                FootprintError::LogRemains,
                FootprintError::Unexpected,
                FootprintError::Walk(ErrorKind::PermissionDenied),
            ] {
                let mut made = false;
                let line = footprint::run("hot_bytes", case.path(), |dir| {
                    footprint::footprint(dir, 30).expect("the mix's first chunk goes in");
                    made = dir
                        .join(RECORDS)
                        .join(tod_store_sqlite::FILE_NAME)
                        .is_file()
                        && compartments.iter().all(|at| file_of(dir, *at).is_file());
                    Err(refusal.clone())
                })
                .expect_err("the take-in fails");
                assert!(made, "{refusal:?}: the take-in made the run's stores");
                assert_eq!(
                    line,
                    format!("the bench failed to take the mix in: {refusal:?}")
                );
                assert!(
                    names(case.path()).is_empty(),
                    "{refusal:?}: the run removed its stores and its directory"
                );
            }
            close(case);
        }

        #[test]
        fn a_run_returns_the_line_of_a_whole_footprint() {
            let whole = Footprint {
                events: mix::EVENTS,
                writes: u64::from(mix::DISTINCT),
                distinct_bytes: mix::DISTINCT_BYTES,
                bytes: mix::DISTINCT_BYTES + 4096,
            };
            let case = scratch("bench-whole");
            for measure in tod::MEASURED {
                let line = tod::measured_line(measure, &whole).expect("a whole footprint's line");
                assert_eq!(
                    footprint::run(measure, case.path(), |_| Ok(whole)),
                    Ok(line),
                    "{measure}"
                );
                assert!(
                    names(case.path()).is_empty(),
                    "{measure}: the run removed its directory"
                );
            }
            close(case);
        }

        #[test]
        fn a_run_reports_the_take_in_where_the_removal_fails_too() {
            let case = scratch("bench-both");
            let mut run = PathBuf::new();
            let line = footprint::run("hot_bytes", case.path(), |dir| {
                footprint::footprint(dir, 30).expect("the mix's first chunk goes in");
                plant(&dir.join(RECORDS).join("planted"), b"kept");
                run = dir.to_path_buf();
                Err(FootprintError::Mint)
            })
            .expect_err("the take-in fails");
            assert_eq!(line, "the bench failed to take the mix in: Mint");
            let records = run.join(RECORDS);
            assert!(
                !records.join(tod_store_sqlite::FILE_NAME).exists(),
                "the removal ran and unlinked the record store's file"
            );
            assert_eq!(
                fs::read(records.join("planted")).ok(),
                Some(b"kept".to_vec())
            );
            assert_eq!(
                names(&run.join(BLOBS)),
                Vec::<String>::new(),
                "the blob store's files are gone"
            );
            case.remove(&[records.join("planted")], &[records, run.join(BLOBS), run])
                .expect("the planted name and the run's directories are removed");
            close(case);
        }

        #[test]
        fn a_scratch_root_spelled_with_dotdot_removes_what_its_run_made() {
            let compartments = compartments();
            let case = scratch("dotdot-root");
            let (sub, tmp) = (case.path().join("sub"), case.path().join("tmp"));
            private_dir(&sub);
            private_dir(&tmp);
            let spelled = sub.join("..").join("tmp");
            let run =
                Scratch::new(&spelled, "run").expect("a run's directory under the spelled root");
            assert!(
                run.path().starts_with(&spelled),
                "the run keeps the root's spelling"
            );
            let taken = footprint::footprint(run.path(), 30).expect("one chunk goes in");
            assert_eq!(taken.events, 30);
            let below = run.path().join("..");
            assert_eq!(
                run.remove(&[], std::slice::from_ref(&below)),
                Err(Unremoved(Place::Named(0), ErrorKind::InvalidInput)),
                "a `..` below the run's directory is refused"
            );
            run.remove_stores(run.path(), &compartments)
                .expect("the run's stores and its directory are removed");
            assert!(
                names(&tmp).is_empty(),
                "no directory is left under the root"
            );
            case.remove(&[], &[sub, tmp])
                .expect("the two directories are removed");
            close(case);
        }

        fn run_under_a_private_root(case: &Scratch) -> (PathBuf, Scratch, Vec<(String, Vec<u8>)>) {
            let above = case.path().join("above");
            private_dir(&above);
            private_dir(&above.join("root"));
            let run = Scratch::new(&above.join("root"), "run")
                .expect("a run's directory under the private root");
            footprint::footprint(run.path(), 30).expect("one chunk goes in");
            let held = pair_bytes(run.path());
            assert!(
                held.len() >= 6,
                "both stores and the compartments' files: {held:?}"
            );
            (above, run, held)
        }

        #[test]
        fn a_removal_fails_where_the_scratch_root_is_absent() {
            let compartments = compartments();
            let case = scratch("absent-root");
            let (above, run, held) = run_under_a_private_root(&case);
            let (root, moved) = (above.join("root"), case.path().join("moved"));
            let name = run.path().file_name().expect("the run's name");
            for (from, at) in [(&above, moved.join("root")), (&root, moved.clone())] {
                fs::rename(from, &moved).expect("the directory is renamed");
                assert_eq!(
                    run.remove_stores(run.path(), &compartments),
                    Err(Unremoved(Place::Root, ErrorKind::NotFound)),
                    "{from:?}"
                );
                assert!(
                    pair_bytes(&at.join(name)) == held,
                    "{from:?}: every file of the run stands at the moved place with its bytes"
                );
                fs::rename(&moved, from).expect("the directory is renamed back");
            }
            run.remove_stores(run.path(), &compartments)
                .expect("beneath the root in its place the removal runs");
            assert!(names(&root).is_empty(), "the run's directory is gone");

            let (mut left, mut held) = (PathBuf::new(), Vec::new());
            let line = footprint::run("hot_bytes", &root, |dir| {
                let taken = short(dir);
                held = pair_bytes(dir);
                left = moved
                    .join("root")
                    .join(dir.file_name().expect("the run's name"));
                fs::rename(&above, &moved).expect("the directory above the root is renamed");
                taken
            })
            .expect_err("a scratch root that is absent at the removal");
            assert_eq!(
                line,
                "the bench failed to remove the run's directory after the run: \
                 Unremoved(Root, NotFound)"
            );
            assert!(
                held.len() >= 6 && pair_bytes(&left) == held,
                "every file of the bench's run stands at the moved place with its bytes"
            );
            fs::rename(&moved, &above).expect("the directory is renamed back");
            let left = root.join(left.file_name().expect("the run's name"));
            case.remove_stores(&left, &compartments)
                .expect("the bench's run is removed by name");
            case.remove(&[], &[root, above])
                .expect("the two directories are removed");
            close(case);
        }

        #[test]
        fn a_removal_fails_where_the_runs_directory_is_absent() {
            let compartments = compartments();
            let case = scratch("absent-run");
            let (above, run, held) = run_under_a_private_root(&case);
            let (root, moved) = (above.join("root"), case.path().join("moved"));
            let absent = Err(Unremoved(Place::Run, ErrorKind::NotFound));
            fs::rename(run.path(), &moved).expect("the run's directory is renamed");
            assert_eq!(
                run.remove_stores(run.path(), &compartments),
                absent,
                "the stores and the run's directory"
            );
            assert_eq!(
                run.remove(&[], &[run.path().to_path_buf()]),
                absent,
                "the run's directory alone, as behind a failed create"
            );
            assert!(
                pair_bytes(&moved) == held,
                "every file of the run stands at the moved place with its bytes"
            );
            fs::rename(&moved, run.path()).expect("the directory is renamed back");
            run.remove_stores(run.path(), &compartments)
                .expect("in its place the run is removed");
            assert!(names(&root).is_empty(), "the run's directory is gone");

            let mut held = Vec::new();
            let line = footprint::run("hot_bytes", &root, |dir| {
                let taken = short(dir);
                held = pair_bytes(dir);
                fs::rename(dir, &moved).expect("the run's directory is renamed");
                taken
            })
            .expect_err("a run's directory that is absent at the removal");
            assert_eq!(
                line,
                "the bench failed to remove the run's directory after the run: \
                 Unremoved(Run, NotFound)"
            );
            assert!(
                held.len() >= 6 && pair_bytes(&moved) == held,
                "every file of the bench's run stands at the moved place with its bytes"
            );
            case.remove_stores(&moved, &compartments)
                .expect("the bench's run is removed by name");
            case.remove(&[], &[root, above])
                .expect("the two directories are removed");
            close(case);
        }

        #[test]
        fn a_file_in_the_chain_takes_the_label_of_its_place() {
            let compartments = compartments();
            let case = scratch("file-in-chain");
            let (above, run, held) = run_under_a_private_root(&case);
            let (root, moved) = (above.join("root"), case.path().join("moved"));
            let name = run.path().file_name().expect("the run's name");
            let beside = run.path().join("beside");
            let file = Unremoved(Place::Root, ErrorKind::NotADirectory);
            for (from, at) in [(&above, moved.join("root")), (&root, moved.clone())] {
                fs::rename(from, &moved).expect("the directory is renamed");
                plant(from, b"a file");
                assert_eq!(
                    run.remove_stores(run.path(), &compartments),
                    Err(file.clone()),
                    "{from:?}: a file at the scratch root's place or above it"
                );
                assert_eq!(
                    run.remove(std::slice::from_ref(&beside), &[]),
                    Err(file.clone()),
                    "{from:?}: the same label for a name `remove` takes"
                );
                assert_eq!(
                    case.remove_stores(run.path(), &compartments),
                    Err(Unremoved(Place::Above, ErrorKind::NotADirectory)),
                    "{from:?}: a file between the run's directory and the one given"
                );
                assert!(
                    pair_bytes(&at.join(name)) == held,
                    "{from:?}: every file of the run stands at the moved place with its bytes"
                );
                assert_eq!(fs::read(from).ok(), Some(b"a file".to_vec()), "{from:?}");
                case.remove(std::slice::from_ref(from), &[])
                    .expect("the planted file is removed");
                fs::rename(&moved, from).expect("the directory is renamed back");
            }
            run.remove_stores(run.path(), &compartments)
                .expect("beneath the directories in their place the removal runs");
            case.remove(&[], &[root, above])
                .expect("the two directories are removed");
            close(case);
        }

        #[test]
        fn stores_renamed_out_of_the_runs_directory_read_as_removed() {
            let compartments = compartments();
            let case = scratch("moved-stores");
            let (above, run, held) = run_under_a_private_root(&case);
            let moved = case.path().join("moved");
            private_dir(&moved);
            for store in [RECORDS, BLOBS] {
                fs::rename(run.path().join(store), moved.join(store))
                    .expect("the store is renamed out of the run's directory");
            }
            assert_eq!(
                run.remove_stores(run.path(), &compartments),
                Ok(()),
                "each name the removal takes is absent beneath the run's directory"
            );
            assert!(!run.path().exists(), "the run's directory is gone");
            assert!(
                pair_bytes(&moved) == held,
                "every file of both stores stands at the moved names with its bytes"
            );
            case.remove_stores(&moved, &compartments)
                .expect("the moved stores are removed by name");
            case.remove(&[], &[above.join("root"), above])
                .expect("the two directories are removed");
            close(case);
        }

        #[test]
        fn a_removal_beneath_a_directory_another_account_can_change_removes_nothing() {
            let compartments = compartments();
            let case = scratch("open-above");
            let (above, run, held) = run_under_a_private_root(&case);
            for mode in [0o770, 0o707] {
                fs::set_permissions(&above, Permissions::from_mode(mode)).expect("the mode is set");
                assert_eq!(
                    run.remove_stores(run.path(), &compartments),
                    Err(Unremoved(Place::Root, ErrorKind::PermissionDenied)),
                    "{mode:o}"
                );
                assert!(
                    run.path().is_dir() && pair_bytes(run.path()) == held,
                    "{mode:o}: the run's directory stands with every file and every byte"
                );
            }
            fs::set_permissions(&above, Permissions::from_mode(0o700)).expect("the mode is set");

            let link = case.path().join("link");
            symlink(&above, &link).expect("a link to the directory above the root");
            let linked = Scratch::new(&link.join("root"), "linked")
                .expect("a run's directory under the root spelled through the link");
            let file = linked.path().join("file");
            plant(&file, b"kept");
            assert_eq!(
                linked.remove(std::slice::from_ref(&file), &[linked.path().to_path_buf()]),
                Err(Unremoved(Place::Root, ErrorKind::NotADirectory)),
                "a link above the root"
            );
            let real = above
                .join("root")
                .join(linked.path().file_name().expect("the run's name"));
            assert_eq!(fs::read(real.join("file")).ok(), Some(b"kept".to_vec()));

            run.remove_stores(run.path(), &compartments)
                .expect("beneath a private directory the removal runs");
            case.remove(
                &[link, real.join("file")],
                &[real, above.join("root"), above],
            )
            .expect("the link, the file and the three directories are removed");
            close(case);
        }

        #[test]
        fn a_removal_beneath_a_sticky_directory_runs() {
            let compartments = compartments();
            let case = scratch("sticky-above");
            let (above, run, _) = run_under_a_private_root(&case);
            fs::set_permissions(&above, Permissions::from_mode(0o1777)).expect("the mode is set");
            assert_eq!(
                fs::metadata(&above).expect("the directory").mode() & 0o7777,
                0o1777,
                "the directory above the root holds the sticky bit"
            );
            run.remove_stores(run.path(), &compartments)
                .expect("beneath a sticky directory the removal runs");
            assert!(
                names(&above.join("root")).is_empty(),
                "the run's directory is gone"
            );
            fs::set_permissions(&above, Permissions::from_mode(0o700)).expect("the mode is set");
            case.remove(&[], &[above.join("root"), above])
                .expect("the two directories are removed");
            close(case);
        }

        const MASKED: &str = "mix-umask-child";

        #[test]
        fn a_new_directory_is_owner_only_whatever_the_umask() {
            const CASE: &str = "mix::on_disk::a_new_directory_is_owner_only_whatever_the_umask";
            let mode = |path: &Path| fs::symlink_metadata(path).expect("a mode").mode() & 0o777;
            if std::env::args().any(|arg| arg == MASKED) {
                let case = scratch("umask");
                let root = case.path().join("root");
                drop(stores::create(&root).expect("both stores are made"));
                drop(stores::open(&root).expect("both stores open"));
                let probe = case.path().join("probe");
                DirBuilder::new()
                    .mode(0o700)
                    .create(&probe)
                    .expect("a probe");
                let modes = [mode(case.path()), mode(&root), mode(&probe)];
                println!("{MASKED} {:o} {:o} {:o}", modes[0], modes[1], modes[2]);
                case.remove(&[], &[probe]).expect("the probe is removed");
                case.remove_stores(&root, &[])
                    .expect("the stores are removed by name");
                close(case);
                return;
            }
            for mask in [0o100, 0o400] {
                let child = std::process::Command::new("sh")
                    .args(["-c", "umask \"$1\" && shift && exec \"$0\" \"$@\""])
                    .arg(std::env::current_exe().expect("the test binary"))
                    .arg(format!("{mask:04o}"))
                    .args(["--exact", CASE, "--nocapture", "--test-threads=1", MASKED])
                    .output()
                    .expect("the child runs");
                let out = String::from_utf8_lossy(&child.stdout);
                let err = String::from_utf8_lossy(&child.stderr);
                assert!(child.status.success(), "{mask:o}: {out} {err}");
                let probe = 0o700 & !mask;
                assert!(
                    out.contains(&format!("{MASKED} 700 700 {probe:o}\n")),
                    "{mask:o}: {out}"
                );
            }
        }

        const CHILD: &str = "mix-bench-child=";
        const MARK: &str = "mix-bench-child-mark\n";

        // Each module includes one budget bench's source, and its `env!` shadows the built-in macro, so the
        // included `main` reads the module's name as `CARGO_CRATE_NAME`.
        macro_rules! budget_mains {
            ($($name:ident),*) => {
                $(mod $name {
                    macro_rules! env {
                        ("CARGO_CRATE_NAME") => {
                            stringify!($name)
                        };
                    }
                    include!(concat!("../benches/", stringify!($name), ".rs"));
                    pub(super) fn run() {
                        main();
                    }
                })*
                const BUDGET_MAINS: [(&str, fn()); 4] = [$((stringify!($name), $name::run)),*];
            };
        }

        budget_mains!(
            burst_intake,
            recovery_throughput,
            oldest_pending_age,
            cost_per_accepted_report
        );

        fn child(name: &str) -> std::process::Output {
            const CASE: &str =
                "mix::on_disk::a_failed_bench_writes_one_line_to_standard_error_alone";
            std::process::Command::new(std::env::current_exe().expect("the test binary"))
                .args(["--exact", CASE, "--nocapture", "--test-threads=1"])
                .arg(format!("{CHILD}{name}"))
                .output()
                .expect("the child runs")
        }

        fn mark() {
            print!("{MARK}");
            eprint!("{MARK}");
        }

        fn between(stream: &[u8]) -> String {
            let text = String::from_utf8_lossy(stream);
            let parts: Vec<&str> = text.split(MARK).collect();
            assert_eq!(parts.len(), 3, "the child wrote its two marks: {text:?}");
            assert_eq!(parts[2], "", "nothing follows the second mark: {text:?}");
            parts[1].to_owned()
        }

        #[test]
        fn a_failed_bench_writes_one_line_to_standard_error_alone() {
            let scratch = Path::new(env!("CARGO_TARGET_TMPDIR")).join("mix-bench-child-absent");
            assert!(!scratch.exists(), "the child's scratch directory is absent");
            if let Some(name) =
                std::env::args().find_map(|arg| arg.strip_prefix(CHILD).map(str::to_owned))
            {
                mark();
                let code = match BUDGET_MAINS.iter().find(|(budget, _)| *budget == name) {
                    Some((_, main)) => {
                        main();
                        0
                    }
                    None if footprint::bench(&name, &scratch) == ExitCode::FAILURE => 7,
                    None => 0,
                };
                mark();
                std::process::exit(code);
            }
            let child = child("not_a_measure");
            let out = String::from_utf8_lossy(&child.stdout);
            let err = String::from_utf8_lossy(&child.stderr);
            assert_eq!(child.status.code(), Some(7), "the bench fails: {out} {err}");
            assert!(
                !out.contains("the bench failed") && !out.contains("tod-measure"),
                "a failed bench prints nothing on standard output: {out}"
            );
            let lines: Vec<&str> = err
                .lines()
                .filter(|line| line.contains("the bench"))
                .collect();
            assert_eq!(
                lines,
                ["the bench failed to make the run's directory: NotFound"]
            );
            assert_eq!(
                between(&child.stdout),
                "",
                "a failed bench writes nothing to standard output"
            );
            assert_eq!(
                between(&child.stderr),
                "the bench failed to make the run's directory: NotFound\n",
                "a failed bench writes its one line to standard error and nothing else"
            );
        }

        #[test]
        fn a_budget_bench_prints_its_one_line() {
            let lines = [
                (
                    "burst_intake",
                    r#"tod-measure {"measure": "burst_intake", "value": 32}"#,
                ),
                (
                    "recovery_throughput",
                    r#"tod-measure {"measure": "recovery_throughput", "value": 32}"#,
                ),
                (
                    "oldest_pending_age",
                    r#"tod-measure {"measure": "oldest_pending_age", "value": 60}"#,
                ),
                (
                    "cost_per_accepted_report",
                    r#"tod-measure {"measure": "cost_per_accepted_report", "value": 15.54}"#,
                ),
            ];
            let budgets = tod::BUDGETS.map(|(name, _)| name);
            assert_eq!(
                lines.map(|(name, _)| name),
                budgets,
                "the case holds a line for each row of the budget table"
            );
            assert_eq!(
                BUDGET_MAINS.map(|(name, _)| name),
                budgets,
                "the child holds the main of each budget bench"
            );
            for (name, literal) in lines {
                let child = child(name);
                let out = String::from_utf8_lossy(&child.stdout);
                assert_eq!(child.status.code(), Some(0), "{name}: {out}");
                let line = tod::budget_line(name).expect("a row of the budget table");
                assert_eq!(out.matches("tod-measure").count(), 1, "{name}: {out}");
                assert!(out.contains(&format!("{line}\n")), "{name}: {out}");
                assert_eq!(
                    between(&child.stdout),
                    format!("{literal}\n"),
                    "{name}: the bench's main writes its line to standard output and nothing else"
                );
                assert_eq!(
                    between(&child.stderr),
                    "",
                    "{name}: the bench's main writes nothing to standard error"
                );
            }
        }

        #[test]
        fn the_wirings_error_names_its_refusal_and_keeps_an_adapters_error() {
            use std::error::Error as _;
            let records = OpenError::PathExists;
            let blobs = tod_blob_fs::OpenError::NotDirectory;
            for (error, text, source) in [
                (
                    Error::Records(records.clone()),
                    "the record store's adapter refused the store".to_owned(),
                    Some(records.to_string()),
                ),
                (
                    Error::Blobs(blobs.clone()),
                    "the blob store's adapter refused the store".to_owned(),
                    Some(blobs.to_string()),
                ),
                (
                    Error::OneOfTwo,
                    "the root holds one store of the two".to_owned(),
                    None,
                ),
                (
                    Error::NotFull(Durability::NoSync),
                    "the blob store's durability is NoSync".to_owned(),
                    None,
                ),
                (
                    Error::Root(ErrorKind::NotADirectory),
                    format!("the root: {}", ErrorKind::NotADirectory),
                    None,
                ),
            ] {
                assert_eq!(error.to_string(), text);
                assert_eq!(error.source().map(ToString::to_string), source, "{text}");
            }
        }

        #[test]
        fn the_wiring_refuses_a_quarantined_record_store() {
            let case = scratch("stores-fault");
            let root = case.path().to_path_buf();
            let made = stores::create(&root).expect("both stores are made");
            assert_eq!(made.records.fault(), None);
            assert_eq!(stores::check_fault(&made.records), Ok(()), "a fresh handle");
            drop(made);
            let opened = stores::open(&root).expect("open on a fresh root answers Ok");
            assert_eq!(
                stores::check_fault(&opened.records),
                Ok(()),
                "an opened handle"
            );
            Connection::open_with_flags(
                root.join(RECORDS).join(tod_store_sqlite::FILE_NAME),
                OpenFlags::SQLITE_OPEN_READ_WRITE,
            )
            .and_then(|peer| peer.execute_batch("UPDATE meta SET form_level = 2"))
            .expect("a peer moves the meta row");
            let at = Timestamp::from_millis(START);
            let scope = ScopeId::mint(at, 1).expect("a scope");
            let source = SourceId::new("fault-source").expect("a source");
            let cursor = SourceCursor::new(source, 60_000, scope, CompartmentId::of(scope), at);
            let transaction = Transaction::new().put(Record::SourceCursor(cursor), Expect::Absent);
            assert_eq!(
                opened.records.commit(transaction),
                Err(CommitError::Unavailable)
            );
            let fault = opened
                .records
                .fault()
                .expect("the moved meta row quarantines the handle");
            assert_eq!(fault.phase(), Phase::Meta, "{fault}");
            let refused = stores::check_fault(&opened.records);
            assert_eq!(refused, Err(Error::Quarantined(fault)));
            assert_eq!(
                refused.map_err(|error| error.to_string()),
                Err(format!("the record store's handle is quarantined: {fault}"))
            );
            drop(opened);
            case.remove_stores(&root, &[])
                .expect("the case's files are removed by name");
            assert!(!root.exists(), "the case's directory is removed");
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
                if i % 30 == 0 {
                    let cursor =
                        SourceCursor::new(source(event.source), 60_000, scope, compartment, time);
                    cursors
                        .entry(source(event.source))
                        .and_modify(|(_, puts)| *puts += 1)
                        .or_insert((cursor, 1));
                }
            }
            (events, cursors)
        }

        fn file_of(dir: &Path, compartment: CompartmentId) -> PathBuf {
            let name = super::hex(&compartment.scope().to_bytes()) + ".db";
            dir.join(BLOBS).join(name)
        }

        #[test]
        fn footprint_of_2000_events_equals_a_walk_and_reads_back() {
            const COUNT: usize = 2_000;
            let compartments = compartments();
            let case = scratch("footprint-2000");
            let dir = case.path().to_path_buf();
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

            let (mut events, cursors) = expected(COUNT);
            events.sort_by_key(|event| event.id);
            let fixed: tod_store_sqlite::HostClock = Arc::new(|| Timestamp::from_millis(0));
            let records =
                SqliteStore::open(&dir.join(RECORDS), fixed).expect("the record store opens");
            assert_eq!(
                records.now(),
                Ok(Timestamp::from_millis(START + COUNT as u64 - 1)),
                "the last commit raised the clock mark to the last event's time"
            );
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
            for kind in RecordKind::ALL {
                if !matches!(kind, RecordKind::Event | RecordKind::SourceCursor) {
                    assert_eq!(records.scan(kind).map(|rows| rows.len()), Ok(0), "{kind:?}");
                }
            }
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
            case.remove_stores(&dir, &compartments)
                .expect("the stores are removed by name");
        }

        #[derive(Debug, Clone, PartialEq, Eq)]
        enum Call {
            Step(u64),
            Put(CompartmentId, ContentHash),
            Now,
            Commit(Vec<(Record, Expect)>),
        }

        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        enum Refuse {
            Nothing,
            Put(usize),
            Now(usize),
            Commit(usize),
        }

        struct Watched {
            records: InMemoryRecordStore,
            blobs: InMemoryBlobStore,
            calls: std::sync::Mutex<Vec<Call>>,
            refuse: Refuse,
        }

        impl Watched {
            fn new(refuse: Refuse) -> Self {
                Self {
                    records: InMemoryRecordStore::new(),
                    blobs: InMemoryBlobStore::new(),
                    calls: std::sync::Mutex::default(),
                    refuse,
                }
            }

            /// `log` returns the zero-based index of `call` among calls of the same `Call` variant.
            fn log(&self, call: Call) -> usize {
                let mut calls = self.calls.lock().expect("the call log");
                let variant = std::mem::discriminant(&call);
                let earlier = calls
                    .iter()
                    .filter(|earlier| std::mem::discriminant(*earlier) == variant)
                    .count();
                calls.push(call);
                earlier
            }

            fn calls(&self) -> Vec<Call> {
                self.calls.lock().expect("the call log").clone()
            }
        }

        fn planted() -> PortError {
            PortError::new(PortErrorKind::Refused, "a planted refusal")
        }

        impl BlobStore for Watched {
            fn put(
                &self,
                compartment: CompartmentId,
                bytes: &[u8],
            ) -> Result<ContentHash, PortError> {
                let nth = self.log(Call::Put(compartment, ContentHash::of(bytes)));
                if self.refuse == Refuse::Put(nth) {
                    return Err(planted());
                }
                self.blobs.put(compartment, bytes)
            }

            fn get(
                &self,
                compartment: CompartmentId,
                hash: &ContentHash,
            ) -> Result<Option<Vec<u8>>, PortError> {
                self.blobs.get(compartment, hash)
            }
        }

        impl RecordStore for Watched {
            fn max_version(&self) -> u64 {
                self.records.max_version()
            }

            fn now(&self) -> Result<Timestamp, PortError> {
                let nth = self.log(Call::Now);
                if self.refuse == Refuse::Now(nth) {
                    return Err(planted());
                }
                self.records.now()
            }

            fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
                assert_eq!(transaction.guards(), [], "the take-in commits puts alone");
                let puts = transaction.puts().iter();
                let puts = puts.map(|put| (put.record().clone(), put.expect()));
                let nth = self.log(Call::Commit(puts.collect()));
                if self.refuse == Refuse::Commit(nth) {
                    return Err(CommitError::Invalid);
                }
                self.records.commit(transaction)
            }

            fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
                self.records.get(key)
            }

            fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
                self.records.scan(kind)
            }

            fn event_by_delivery(
                &self,
                delivery: &DeliveryId,
            ) -> Result<Option<Versioned>, PortError> {
                self.records.event_by_delivery(delivery)
            }

            fn pending_event_summary(
                &self,
                source: &SourceId,
            ) -> Result<PendingSummary, PortError> {
                self.records.pending_event_summary(source)
            }

            fn pending_events_by_correlation(
                &self,
                correlation: CorrelationId,
                after: Option<EventId>,
                limit: PageLimit,
            ) -> Result<Vec<Versioned>, PortError> {
                self.records
                    .pending_events_by_correlation(correlation, after, limit)
            }

            fn open_waits_of_task(
                &self,
                task: TaskId,
                after: Option<CorrelationId>,
                limit: PageLimit,
            ) -> Result<Vec<Versioned>, PortError> {
                self.records.open_waits_of_task(task, after, limit)
            }

            fn records_with(
                &self,
                entry: &IndexEntry,
                after: Option<&Key>,
                limit: PageLimit,
            ) -> Result<Vec<Versioned>, PortError> {
                self.records.records_with(entry, after, limit)
            }

            fn records_due(
                &self,
                index: DueIndex,
                through: Timestamp,
                after: Option<&(Timestamp, Key)>,
                limit: PageLimit,
            ) -> Result<Vec<Versioned>, PortError> {
                self.records.records_due(index, through, after, limit)
            }
        }

        fn expected_calls(count: usize) -> Vec<Call> {
            let (events, _) = expected(count);
            let mix = &mix::events(0)[..count];
            let mut held: BTreeMap<u64, (SourceCursor, u64)> = BTreeMap::new();
            let mut calls = Vec::new();
            for (first, chunk) in (0..).step_by(30).zip(events.chunks(30)) {
                let mut puts = Vec::new();
                for (i, event) in (first..).zip(chunk) {
                    calls.push(Call::Step(START + i as u64));
                    calls.push(Call::Put(event.compartment, event.payload_hash));
                    puts.push((Record::Event(event.clone()), Expect::Absent));
                }
                let lead = &chunk[0];
                let put = match held.get_mut(&mix[first].source) {
                    Some((cursor, version)) => {
                        *version += 1;
                        (cursor.clone(), Expect::Version(*version - 1))
                    }
                    None => {
                        let source = SourceId::new(&format!("mix-source-{}", mix[first].source));
                        let cursor = SourceCursor::new(
                            source.expect("a source"),
                            60_000,
                            lead.scope,
                            lead.compartment,
                            lead.created_at,
                        );
                        held.insert(mix[first].source, (cursor.clone(), 1));
                        (cursor, Expect::Absent)
                    }
                };
                puts.push((Record::SourceCursor(put.0), put.1));
                calls.push(Call::Now);
                calls.push(Call::Commit(puts));
            }
            calls
        }

        fn take_in(
            refuse: Refuse,
            count: usize,
        ) -> (Result<tod::Footprint, FootprintError>, Watched) {
            let watched = Watched::new(refuse);
            let step = |at| {
                watched.log(Call::Step(at));
            };
            let taken = footprint::take_in(&watched, &watched, &step, count);
            (taken, watched)
        }

        #[test]
        fn take_in_puts_each_chunk_before_its_commit_and_stops_at_a_refusal() {
            const COUNT: usize = 95;
            let whole = expected_calls(COUNT);
            let commits = whole.iter().filter(|call| matches!(call, Call::Commit(_)));
            assert_eq!(commits.count(), 4, "chunks of 30, 30, 30 and 5 events");
            assert_eq!(whole.len(), 2 * COUNT + 2 * 4);

            let (taken, watched) = take_in(Refuse::Nothing, COUNT);
            let taken = taken.expect("the take-in goes through");
            assert_eq!(watched.calls(), whole);
            let mut distinct = BTreeSet::new();
            let mut distinct_bytes = 0;
            for event in &mix::events(0)[..COUNT] {
                if distinct.insert(event.payload) {
                    distinct_bytes += event.len as u64;
                }
            }
            assert!(distinct.len() < COUNT, "the events hold a repeat");
            assert_eq!(
                taken,
                tod::Footprint {
                    events: COUNT as u64,
                    writes: distinct.len() as u64,
                    distinct_bytes,
                    bytes: 0,
                }
            );
            let stored = |watched: &Watched| {
                let events = watched.records.scan(RecordKind::Event);
                events.expect("the events scan").len()
            };
            assert_eq!(stored(&watched), COUNT);

            let refused_put = Err(FootprintError::Put(planted()));
            let refused_now = Err(FootprintError::Clock(planted()));
            let refused_commit = Err(FootprintError::Commit(CommitError::Invalid));
            let is_put: fn(&Call) -> bool = |call| matches!(call, Call::Put(..));
            let is_now: fn(&Call) -> bool = |call| matches!(call, Call::Now);
            let is_commit: fn(&Call) -> bool = |call| matches!(call, Call::Commit(_));
            for (refuse, nth, error, refused, kept) in [
                (Refuse::Put(0), 0, &refused_put, is_put, 0),
                (Refuse::Put(29), 29, &refused_put, is_put, 0),
                (Refuse::Put(40), 40, &refused_put, is_put, 30),
                (Refuse::Now(0), 0, &refused_now, is_now, 0),
                (Refuse::Now(2), 2, &refused_now, is_now, 60),
                (Refuse::Commit(0), 0, &refused_commit, is_commit, 0),
                (Refuse::Commit(1), 1, &refused_commit, is_commit, 30),
                (Refuse::Commit(3), 3, &refused_commit, is_commit, 90),
            ] {
                let end = whole
                    .iter()
                    .enumerate()
                    .filter(|(_, call)| refused(call))
                    .nth(nth)
                    .expect("the refused call stands in the whole run")
                    .0;
                let (taken, watched) = take_in(refuse, COUNT);
                assert_eq!(&taken, error, "{refuse:?}");
                assert_eq!(
                    watched.calls(),
                    whole[..=end],
                    "{refuse:?}: the refused call is the last call"
                );
                assert_eq!(stored(&watched), kept, "{refuse:?}");
            }
        }

        #[test]
        fn the_footprint_fails_where_an_engine_log_remains() {
            let compartments = compartments();
            let case = scratch("footprint-log");
            let dir = case.path().to_path_buf();
            let taken = footprint::footprint(&dir, 30).expect("the footprint takes one chunk in");
            assert_eq!(footprint::allocated(&dir), Ok(taken.bytes));
            let planted = [
                dir.join(RECORDS)
                    .join(format!("{}-wal", tod_store_sqlite::FILE_NAME)),
                dir.join(RECORDS)
                    .join(format!("{}-shm", tod_store_sqlite::FILE_NAME)),
                file_of(&dir, compartments[0]).with_extension("db-wal"),
                file_of(&dir, compartments[3]).with_extension("db-shm"),
                dir.join(RECORDS)
                    .join(format!("{}-journal", tod_store_sqlite::FILE_NAME)),
                file_of(&dir, compartments[1]).with_extension("db-journal"),
            ];
            for file in &planted {
                fs::File::create_new(file).expect("a planted log name");
                assert_eq!(
                    footprint::allocated(&dir),
                    Err(FootprintError::LogRemains),
                    "{file:?}"
                );
                case.remove(std::slice::from_ref(file), &[])
                    .expect("the planted name is removed");
            }
            assert_eq!(footprint::allocated(&dir), Ok(taken.bytes));

            let nested = dir.join(BLOBS).join("nested");
            private_dir(&nested);
            let file = nested.join("file");
            plant(&file, &[7_u8; 10_000]);
            fs::File::open(&file)
                .and_then(|file| file.sync_all())
                .expect("the nested file syncs");
            let blocks = fs::symlink_metadata(&file).expect("metadata").blocks() * 512;
            assert!(blocks > 0, "the nested file holds allocated blocks");
            assert_eq!(footprint::allocated(&dir), Ok(taken.bytes + blocks));
            let link = dir.join(RECORDS).join("link");
            symlink(&file, &link).expect("a link in a store");
            assert_eq!(footprint::allocated(&dir), Err(FootprintError::Unexpected));
            case.remove(&[link, file], &[nested])
                .expect("the link, the nested file and its directory are removed");
            assert_eq!(footprint::allocated(&dir), Ok(taken.bytes));

            assert_eq!(
                footprint::footprint(&dir, 30).err(),
                Some(FootprintError::Dir(ErrorKind::AlreadyExists)),
                "the footprint refuses a directory that holds its stores"
            );
            assert_eq!(footprint::allocated(&dir), Ok(taken.bytes));
            case.remove_stores(&dir, &compartments)
                .expect("the stores are removed by name");
            assert_eq!(
                footprint::footprint(&dir.join("absent").join("dir"), 30).err(),
                Some(FootprintError::Dir(ErrorKind::NotFound))
            );
        }

        #[test]
        fn the_count_refuses_a_linked_store_directory() {
            let compartments = compartments();
            let case = scratch("footprint-linked");
            let dir = case.path().join("stores");
            let taken = footprint::footprint(&dir, 30).expect("the footprint takes one chunk in");
            let linked = case.path().join("linked");
            private_dir(&linked);
            for (name, other) in [(RECORDS, BLOBS), (BLOBS, RECORDS)] {
                symlink(dir.join(other), linked.join(name)).expect("a linked store directory");
                private_dir(&linked.join(other));
                assert_eq!(
                    footprint::allocated(&linked),
                    Err(FootprintError::Unexpected)
                );
                case.remove(&[linked.join(name)], &[linked.join(other)])
                    .expect("the link and the directory are removed");
            }
            let root_link = linked.join("root");
            symlink(&dir, &root_link).expect("a linked common root");
            for path in [root_link.clone(), root_link.join("")] {
                assert_eq!(footprint::allocated(&path), Err(FootprintError::Unexpected));
            }
            case.remove(&[root_link], &[linked])
                .expect("the link and the linked root are removed");
            assert_eq!(footprint::allocated(&dir), Ok(taken.bytes));
            case.remove_stores(&dir, &compartments)
                .expect("the stores are removed by name");
            close(case);
        }
    }

    #[cfg(all(feature = "store-sqlite", feature = "blob-fs"))]
    #[test]
    #[ignore = "takes the whole mix in; run it by name for the split a pull request states"]
    fn footprint_split() {
        use on_disk::{BLOBS, RECORDS, compartments, footprint, scratch, walk};
        let compartments = compartments();
        let case = scratch("footprint-split");
        let dir = case.path().to_path_buf();
        let taken = footprint::footprint(&dir, mix::EVENTS as usize).expect("the mix goes in");
        let records = walk(&dir.join(RECORDS));
        let blobs = walk(&dir.join(BLOBS));
        case.remove_stores(&dir, &compartments)
            .expect("the stores are removed by name");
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
