#[cfg(all(feature = "store-sqlite", feature = "blob-fs"))]
#[path = "../../tod-blob-fs/tests/support/scratch.rs"]
#[allow(dead_code, reason = "each test binary uses a part of the helper")]
mod scratch;

mod mix {
    use std::collections::BTreeMap;

    use tod::mix::{
        self, COMPARTMENTS, DISTINCT, EVENTS, MixEvent, REPEATS, SIZE_TABLE, Stream, events,
        payload, word, zipf,
    };
    use tod::{Footprint, measure_line};
    use tod_core::records::ContentHash;

    /// Issue #40 pins this hash, which a reference generator written apart from this code gave. commentlint: allow(JUDGE)
    const DIGEST: &str = "b258138eacbb252f146d29e8e2bd0747dd30f56cfb05605ccab2e587bc873bcd";
    const DIGEST_INPUT_LEN: usize = 7_254_474;

    fn hex(hash: &ContentHash) -> String {
        hash.as_bytes()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    fn digest_line(event: &MixEvent) -> String {
        format!(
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
        )
    }

    #[test]
    fn the_size_table_sums_to_1_024_000() {
        assert_eq!(SIZE_TABLE.iter().sum::<u64>(), 1_024_000);
        assert_eq!(
            SIZE_TABLE.iter().sum::<u64>() * (DISTINCT / 250),
            mix::DISTINCT_BYTES
        );
    }

    /// The digest's input for `seed`: one line for each event, then the payloads with index 0 to 255, each at commentlint: allow(JUDGE)
    /// its length. commentlint: allow(JUDGE)
    fn digest_input(seed: u64, events: &[MixEvent]) -> Vec<u8> {
        let mut input = Vec::new();
        let mut lengths = BTreeMap::new();
        for event in events {
            input.extend_from_slice(digest_line(event).as_bytes());
            lengths.entry(event.payload).or_insert(event.len);
        }
        for index in 0..256 {
            input.extend_from_slice(&payload(seed, index, lengths[&index]));
        }
        input
    }

    #[test]
    fn events_0_and_its_first_payloads_hash_to_the_pinned_digest() {
        let events = events(0);
        assert_eq!(
            digest_line(&events[0]),
            "3 6 295 225 6 0 e6fd83e2-5250-13e7-8cbf-05879bc6d793 0 3770\n"
        );
        let input = digest_input(0, &events);
        assert_eq!(input.len(), DIGEST_INPUT_LEN);
        assert_eq!(hex(&ContentHash::of(&input)), DIGEST);
    }

    /// A second generator, written from decision 10 of issue #19 apart from this code, gave these lengths and commentlint: allow(JUDGE)
    /// hashes of the digest's input at five more seeds; at seed 0 it gives `DIGEST`. Seeds 1 and 4,294,967,296 commentlint: allow(JUDGE)
    /// make their last distinct payload one event before the end, so their last event repeats where no decision commentlint: allow(JUDGE)
    /// draw is taken. commentlint: allow(JUDGE)
    #[test]
    fn the_events_of_five_more_seeds_hash_to_a_second_generators_digests() {
        let pinned = [
            (
                1,
                7_438_430,
                "4779014d89aa6080d76a6fd1464ef1ed2b4313929cbf272d3d18ea28764042a0",
            ),
            (
                2,
                7_394_144,
                "909a0a074173383604171643225d72afe2043a98e774e2c13a1c1be76883b45a",
            ),
            (
                3,
                7_333_132,
                "3cf7321682d91a71b08212c604e13bbceaa8ff86376fe4d142d9e2f4d3a3e11f",
            ),
            (
                4_294_967_296,
                7_394_369,
                "1556d94b967526c9a39f9f7567070654434247a684fba32b173a25dd08020cd8",
            ),
            (
                u64::MAX,
                7_624_399,
                "a33b131e63de9e98f31473fbd9213c2bbc3d58248264957cfe7988a00b752e80",
            ),
        ];
        for (seed, len, digest) in pinned {
            let events = events(seed);
            let input = digest_input(seed, &events);
            assert_eq!(input.len(), len, "seed {seed}");
            assert_eq!(hex(&ContentHash::of(&input)), digest, "seed {seed}");
            let last_made = events
                .iter()
                .position(|event| event.payload == DISTINCT - 1)
                .expect("every distinct payload is made");
            let forced = matches!(seed, 1 | 4_294_967_296);
            assert_eq!(
                last_made == EVENTS as usize - 2,
                forced,
                "seed {seed} makes its last distinct payload at event {last_made}"
            );
        }
    }

    #[test]
    fn the_stream_skew_and_word_vectors_hold() {
        let mut draws = Stream::keyed(0, 0x70_6179_6C6F_6164, 0);
        assert_eq!(
            [draws.draw(), draws.draw(), draws.draw()],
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
        let words = [
            (0, "vj"),
            (1, "ghed"),
            (2, "uljllcx"),
            (3, "udrbeimw"),
            (4094, "sjkwshry"),
        ];
        for (rank, expected) in words {
            assert_eq!(word(0, rank), expected.as_bytes(), "word(0, {rank})");
        }
    }

    #[test]
    fn the_payload_vectors_hold() {
        let short = [
            (0, 0, "00000000\ninindq 50629 epehti"),
            (0, 1, "00000001\nbu sxdcazo fen vj v"),
            (0, 74_999, "000124f7\nku eo eenqei uljllc"),
            (1, 0, "00000000\nwinmn nt ml my yney"),
        ];
        for (seed, index, expected) in short {
            assert_eq!(
                String::from_utf8(payload(seed, index, 28)).expect("a payload is text"),
                expected
            );
        }
        let long = [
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
        ];
        for (seed, index, len, head, hash) in long {
            let bytes = payload(seed, index, len);
            assert_eq!(bytes.len(), len);
            assert!(
                bytes.starts_with(head.as_bytes()),
                "payload({seed}, {index}, {len})"
            );
            assert_eq!(hex(&ContentHash::of(&bytes)), hash);
        }
        let mut seen = std::collections::BTreeSet::new();
        for index in 0..2_000 {
            assert!(
                seen.insert(payload(0, index, 28)),
                "payload {index} repeats another"
            );
        }
    }

    #[test]
    fn the_event_vectors_of_seed_0_hold() {
        let events = events(0);
        assert_eq!(events.len() as u64, EVENTS);
        let vectors = [
            (0, (3, 6, 295, 0, 3770)),
            (4, (0, 0, 424, 4, 413)),
            (5, (0, 0, 208, 4, 413)),
            (9, (3, 6, 359, 5, 9305)),
        ];
        for (at, expected) in vectors {
            let event = &events[at];
            let found = (
                event.compartment,
                event.source,
                event.task,
                event.payload,
                event.len,
            );
            assert_eq!(found, expected, "event {at}");
        }
        let first = &events[0];
        assert_eq!(
            (first.subject, first.kind, first.correlated),
            (225, 6, false)
        );
        assert_eq!(first.delivery_key, "e6fd83e2-5250-13e7-8cbf-05879bc6d793");
    }

    #[test]
    fn seeds_0_to_3_each_repeat_25_000_payloads_of_their_own_compartment() {
        let (mut lengths, mut choices, mut attributes) = (Vec::new(), Vec::new(), Vec::new());
        for seed in 0..4 {
            let events = events(seed);
            let mut first: BTreeMap<u64, (u64, usize)> = BTreeMap::new();
            let mut repeats = 0;
            for event in &events {
                assert!(
                    event.source / 2 == event.compartment
                        && event.task % COMPARTMENTS == event.compartment,
                    "seed {seed}: a source and a task belong to the event's compartment"
                );
                match first.get(&event.payload) {
                    Some(&(compartment, len)) => {
                        assert_eq!(
                            (compartment, len),
                            (event.compartment, event.len),
                            "seed {seed}: a repeat names its own compartment's payload at its first length"
                        );
                        repeats += 1;
                    }
                    None => {
                        assert_eq!(
                            event.payload,
                            first.len() as u64,
                            "seed {seed}: a new payload takes the next index"
                        );
                        first.insert(event.payload, (event.compartment, event.len));
                    }
                }
            }
            assert_eq!(repeats, REPEATS, "seed {seed}");
            assert_eq!(first.len() as u64, DISTINCT, "seed {seed}");
            let summed: u64 = first.values().map(|&(_, len)| len as u64).sum();
            assert_eq!(summed, mix::DISTINCT_BYTES, "seed {seed}");
            // Each seeded part differs from seed to seed on its own: the shuffled lengths by payload index, the commentlint: allow(JUDGE)
            // plain stream's choices without lengths, and the keyed attributes. commentlint: allow(JUDGE)
            let by_index: Vec<usize> = first.values().map(|&(_, len)| len).collect();
            let chosen: Vec<(u64, u64, u64)> = events
                .iter()
                .map(|event| (event.task, event.source, event.payload))
                .collect();
            let keyed: Vec<(u64, u64, bool, String)> = events
                .iter()
                .map(|event| {
                    let key = event.delivery_key.clone();
                    (event.subject, event.kind, event.correlated, key)
                })
                .collect();
            assert!(
                !lengths.contains(&by_index),
                "seed {seed}: the shuffle repeats"
            );
            assert!(
                !choices.contains(&chosen),
                "seed {seed}: the choices repeat"
            );
            assert!(
                !attributes.contains(&keyed),
                "seed {seed}: the attributes repeat"
            );
            lengths.push(by_index);
            choices.push(chosen);
            attributes.push(keyed);
        }
    }

    #[test]
    fn the_line_function_answers_only_for_the_whole_mix() {
        let whole = Footprint {
            events: 100_000,
            writing_puts: 75_000,
            distinct_bytes: 307_200_000,
            bytes: 409_612_345,
        };
        assert_eq!(
            measure_line("hot_bytes", &whole).as_deref(),
            Some(r#"tod-measure {"measure": "hot_bytes", "value": 409612345}"#)
        );
        assert_eq!(
            measure_line("bytes_per_event", &whole).as_deref(),
            Some(r#"tod-measure {"measure": "bytes_per_event", "value": 4096.12345}"#)
        );
        for (bytes, value) in [
            (409_600_000, "4096"),
            (409_610_000, "4096.1"),
            (307_200_001, "3072.00001"),
            (307_200_000, "3072"),
        ] {
            let footprint = Footprint { bytes, ..whole };
            let line = format!(r#"tod-measure {{"measure": "bytes_per_event", "value": {value}}}"#);
            assert_eq!(measure_line("bytes_per_event", &footprint), Some(line));
        }
        let above = Footprint {
            distinct_bytes: 307_250_000,
            bytes: 307_250_000,
            ..whole
        };
        assert_eq!(
            measure_line("hot_bytes", &above).as_deref(),
            Some(r#"tod-measure {"measure": "hot_bytes", "value": 307250000}"#)
        );
        let short = [
            Footprint {
                events: 99_999,
                ..whole
            },
            Footprint {
                events: 100_001,
                ..whole
            },
            Footprint {
                writing_puts: 75_001,
                ..whole
            },
            Footprint {
                distinct_bytes: 307_300_000,
                bytes: 307_299_999,
                ..whole
            },
            Footprint {
                writing_puts: 74_999,
                ..whole
            },
            Footprint {
                distinct_bytes: 307_199_999,
                bytes: 409_612_345,
                ..whole
            },
            Footprint {
                bytes: 307_199_999,
                ..whole
            },
        ];
        for footprint in short {
            for measure in ["hot_bytes", "bytes_per_event"] {
                assert_eq!(measure_line(measure, &footprint), None, "{footprint:?}");
            }
        }
        for measure in ["burst_intake", "hot-bytes", ""] {
            assert_eq!(measure_line(measure, &whole), None);
        }
    }

    #[cfg(all(feature = "store-sqlite", feature = "blob-fs"))]
    use disk::*;

    #[cfg(all(feature = "store-sqlite", feature = "blob-fs"))]
    mod disk {
        pub use std::collections::BTreeMap;
        pub use std::fs;
        pub use std::os::unix::fs::{MetadataExt, PermissionsExt};
        pub use std::path::{Path, PathBuf};
        pub use std::sync::Arc;

        pub use rusqlite::{Connection, OpenFlags};
        pub use tod::footprint::{self, take_in};
        pub use tod::stores;
        pub use tod_blob_fs::{Durability, FsBlobStore};
        pub use tod_core::ports::blob_store::BlobStore;
        pub use tod_core::ports::record_store::{
            Expect, Record, RecordKind, RecordStore, Transaction,
        };
        pub use tod_core::records::{
            CompartmentId, CorrelationId, EventId, EventStatus, Key, ScopeId, SourceCursor,
            SourceId, SubjectId, TaskId, Timestamp,
        };
        pub use tod_store_sqlite::{SqliteStore, system_clock};

        pub use crate::scratch::Scratch;

        /// The values of issue #40, written here apart from the code under test. commentlint: allow(JUDGE)
        pub const START: u64 = 1_800_000_000_000;
        pub const RECORDS: &str = "records";
        pub const BLOBS: &str = "blobs";

        /// A new directory of the case under `CARGO_TARGET_TMPDIR`, made with mode 0700 by a call that fails where commentlint: allow(JUDGE)
        /// the name exists; `Scratch::finish` removes what the case recorded, by name. commentlint: allow(JUDGE)
        pub fn scratch(case: &str) -> Scratch {
            Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), case, None)
        }

        /// Records for teardown the record store at `root/records`: its directory and its file, with the engine's commentlint: allow(JUDGE)
        /// files. commentlint: allow(JUDGE)
        pub fn made_records(case: &Scratch, root: &Path) {
            let records = case.made_dir(root.join(RECORDS));
            case.made_database(records.join("store.db"));
        }

        /// Records for teardown the blob store at `root/blobs`: its directory, its marker and the file of each of commentlint: allow(JUDGE)
        /// `compartments`, with the engine's files. commentlint: allow(JUDGE)
        pub fn made_blobs(case: &Scratch, root: &Path, compartments: &[CompartmentId]) {
            let blobs = case.made_dir(root.join(BLOBS));
            case.made_file(blobs.join("LAYOUT"));
            for &compartment in compartments {
                case.made_database(blobs.join(file_name(compartment)));
            }
        }

        /// Records for teardown the two stores that a take-in of the mix makes under `root`. commentlint: allow(JUDGE)
        pub fn made_take(case: &Scratch, root: &Path) {
            let start = Timestamp::from_millis(START);
            let compartments: Vec<CompartmentId> = (0..4)
                .map(|n| {
                    CompartmentId::of(
                        ScopeId::mint(start, mint_draw(n)).expect("the start has ids"),
                    )
                })
                .collect();
            made_records(case, root);
            made_blobs(case, root, &compartments);
        }

        /// Records again the two store directories under `root` once an adapter call has made them, so the commentlint: allow(JUDGE)
        /// teardown holds the device and inode of each. commentlint: allow(JUDGE)
        pub fn made_again(case: &Scratch, root: &Path) {
            case.made_dir(root.join(RECORDS));
            case.made_dir(root.join(BLOBS));
        }

        /// The compartment of the first scope minted at `START`, which the store cases put in. commentlint: allow(JUDGE)
        pub fn first_compartment() -> CompartmentId {
            CompartmentId::of(
                ScopeId::mint(Timestamp::from_millis(START), 1).expect("the start has ids"),
            )
        }

        /// Every entry under `dir` by its relative path, with a regular file's bytes and `None` for a directory. commentlint: allow(JUDGE)
        /// It reads each entry's type through `symlink_metadata`, which follows no link, and reads the bytes of an commentlint: allow(JUDGE)
        /// entry of type regular file alone; any other type fails the case with the path. commentlint: allow(JUDGE)
        pub fn snapshot(dir: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
            let mut found = BTreeMap::new();
            let mut pending = vec![dir.to_path_buf()];
            while let Some(at) = pending.pop() {
                for entry in fs::read_dir(&at).expect("the directory reads") {
                    let path = entry.expect("the entry reads").path();
                    let relative = path.strip_prefix(dir).expect("under dir").to_path_buf();
                    let kind = fs::symlink_metadata(&path)
                        .expect("metadata reads")
                        .file_type();
                    if kind.is_dir() {
                        pending.push(path);
                        found.insert(relative, None);
                    } else if kind.is_file() {
                        found.insert(relative, Some(fs::read(&path).expect("the file reads")));
                    } else {
                        panic!("the snapshot reads no entry of type {kind:?}: {path:?}");
                    }
                }
            }
            found
        }

        /// `walk` gives the test an independent count of bytes allocated to regular files under `dir`.
        pub fn walk(dir: &Path) -> u64 {
            let mut sum = 0;
            for entry in fs::read_dir(dir).expect("the directory reads") {
                let path = entry.expect("the entry reads").path();
                let found = fs::symlink_metadata(&path).expect("the entry's metadata reads");
                if found.is_dir() {
                    sum += walk(&path);
                } else if found.is_file() {
                    sum += found.blocks() * 512;
                }
            }
            sum
        }

        pub fn names(dir: &Path) -> Vec<String> {
            let mut names: Vec<String> = fs::read_dir(dir)
                .expect("the directory reads")
                .map(|entry| {
                    entry
                        .expect("the entry reads")
                        .file_name()
                        .to_string_lossy()
                        .into_owned()
                })
                .collect();
            names.sort();
            names
        }

        pub fn file_name(compartment: CompartmentId) -> String {
            let bytes = compartment.scope().to_bytes();
            bytes
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
                + ".db"
        }

        pub fn host() -> tod_store_sqlite::HostClock {
            Arc::new(system_clock)
        }

        /// The draw of the mix's `n`th mint, computed apart from the footprint's own.
        pub fn mint_draw(n: u64) -> u128 {
            let mut draws = super::Stream::keyed(0, 0x6964, n);
            (u128::from(draws.draw()) << 64) | u128::from(draws.draw())
        }

        /// The modification and change times of each directory, which move when an entry is made or removed in it. commentlint: allow(JUDGE)
        pub fn stamps(dirs: &[&Path]) -> Vec<(i64, i64, i64, i64)> {
            let stamp = |dir: &&Path| {
                let found = fs::metadata(dir).expect("the directory's metadata reads");
                let modified = (found.mtime(), found.mtime_nsec());
                (modified.0, modified.1, found.ctime(), found.ctime_nsec())
            };
            dirs.iter().map(stamp).collect()
        }
    }

    #[cfg(all(feature = "store-sqlite", feature = "blob-fs"))]
    #[test]
    fn stores_creates_both_stores_under_one_root_and_opens_them_again() {
        let dir = scratch("mix-stores-create");
        fs::create_dir(dir.join("empty")).expect("an empty root is made");
        for root in ["absent", "empty"] {
            let root = dir.made_dir(dir.join(root));
            made_records(&dir, &root);
            made_blobs(&dir, &root, &[first_compartment()]);
        }
        fs::set_permissions(dir.join("empty"), fs::Permissions::from_mode(0o755))
            .expect("the empty root's mode is set");
        let wall = || {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("the clock is past the epoch")
                .as_millis() as u64
        };
        // With a stored clock mark of 0, `records.now()` returns the system time.
        let host_clock = |records: &SqliteStore| {
            let before = wall();
            let now = records.now().expect("the store's clock reads").as_millis();
            assert!(
                before <= now && now <= wall(),
                "the store reads the system clock"
            );
        };
        for root in [dir.join("absent"), dir.join("empty")] {
            let (records, blobs) = stores::create(&root).expect("both stores are made");
            dir.made_dir(&root);
            made_again(&dir, &root);
            assert_eq!(blobs.durability(), Durability::Full);
            let scope = ScopeId::mint(Timestamp::from_millis(START), 1).expect("the start has ids");
            let compartment = CompartmentId::of(scope);
            let hash = blobs.put(compartment, b"payload").expect("the blob is put");
            let source = SourceId::new("mix-source-0").expect("a source text");
            let cursor = SourceCursor::new(
                source.clone(),
                60_000,
                scope,
                compartment,
                Timestamp::from_millis(START),
            );
            let put = Transaction::new().put(Record::SourceCursor(cursor.clone()), Expect::Absent);
            records.commit(put).expect("the cursor commits");
            // The commit ran before the handle's first reading, so the stored mark stays 0 for the reopen. commentlint: allow(JUDGE)
            host_clock(&records);
            drop((records, blobs));
            let mode = fs::metadata(&root)
                .expect("the root's metadata reads")
                .permissions()
                .mode();
            let kept = if root.ends_with("absent") {
                0o700
            } else {
                0o755
            };
            assert_eq!(
                mode & 0o777,
                kept,
                "create makes an absent root 0700 and keeps an existing root's mode"
            );
            assert_eq!(names(&root), [BLOBS, RECORDS]);

            let (records, blobs) = stores::open(&root).expect("both stores open again");
            host_clock(&records);
            assert_eq!(blobs.durability(), Durability::Full);
            let read = blobs.get(compartment, &hash).expect("the blob store reads");
            assert_eq!(read.as_deref(), Some(&b"payload"[..]));
            let row = records
                .get(&Key::SourceCursor(source))
                .expect("the store reads");
            assert_eq!(
                row.map(|row| row.into_record()),
                Some(Record::SourceCursor(cursor))
            );
            drop((records, blobs));
            let before = snapshot(&root);
            assert!(matches!(
                stores::create(&root),
                Err(stores::Error::Records(
                    tod_store_sqlite::OpenError::PathExists
                ))
            ));
            assert_eq!(
                snapshot(&root),
                before,
                "the refused create leaves the pair unchanged"
            );
        }
        dir.finish();
    }

    #[cfg(all(feature = "store-sqlite", feature = "blob-fs"))]
    const UMASK_CHILD: &str = "TOD_STORES_UMASK_CHILD";
    #[cfg(all(feature = "store-sqlite", feature = "blob-fs"))]
    const UMASK_CASE: &str =
        "mix::stores_create_makes_an_absent_root_0700_under_a_umask_that_clears_an_owner_bit";

    /// The parent runs this case again in a child process under a umask of 177, which leaves a new directory commentlint: allow(JUDGE)
    /// without its owner's search bit; `UMASK_CHILD` names the child's directory. The control directory, made commentlint: allow(JUDGE)
    /// with no mode request, shows the umask the child ran under. commentlint: allow(JUDGE)
    #[cfg(all(feature = "store-sqlite", feature = "blob-fs"))]
    #[test]
    fn stores_create_makes_an_absent_root_0700_under_a_umask_that_clears_an_owner_bit() {
        if let Some(parent) = std::env::var_os(UMASK_CHILD) {
            let parent = PathBuf::from(parent);
            fs::create_dir(parent.join("control")).expect("the control directory is made");
            drop(stores::create(&parent.join("root")).expect("both stores are made"));
            return;
        }
        let dir = scratch("mix-stores-umask");
        let control = dir.made_dir(dir.join("control"));
        let root = dir.made_dir(dir.join("root"));
        made_records(&dir, &root);
        made_blobs(&dir, &root, &[]);
        let child = std::process::Command::new("sh")
            .args(["-c", "umask \"$1\" && shift && exec \"$@\"", "sh", "177"])
            .arg(std::env::current_exe().expect("the test binary's path"))
            .args(["--exact", UMASK_CASE, "--test-threads", "1"])
            .env(UMASK_CHILD, &*dir)
            .stdout(std::process::Stdio::null())
            .output()
            .expect("the case runs under another umask");
        assert!(
            child.status.success(),
            "{}",
            String::from_utf8_lossy(&child.stderr)
        );
        dir.made_dir(&control);
        dir.made_dir(&root);
        made_again(&dir, &root);
        let mode = |path: &Path| {
            let found = fs::symlink_metadata(path).expect("the entry's metadata reads");
            found.permissions().mode() & 0o777
        };
        assert_eq!(mode(&control), 0o600, "the child ran under the umask");
        assert_eq!(mode(&root), 0o700, "create makes the absent root 0700");
        assert_eq!(names(&root), [BLOBS, RECORDS]);
        drop(stores::open(&root).expect("both stores open again"));
        dir.finish();
    }

    #[cfg(all(feature = "store-sqlite", feature = "blob-fs"))]
    #[test]
    fn stores_open_creates_nothing() {
        let dir = scratch("mix-stores-open-empty");
        let nothing = |found| {
            matches!(
                found,
                Err(stores::Error::Blobs(tod_blob_fs::OpenError::NotDirectory))
            )
        };
        assert!(nothing(stores::open(&dir)));
        assert_eq!(names(&dir), Vec::<String>::new());
        let absent = dir.join("absent");
        assert!(nothing(stores::open(&absent)));
        assert!(!absent.exists());
        fs::write(dir.made_file(dir.join("file")), b"kept").expect("a regular file is written");
        assert!(nothing(stores::open(&dir.join("file").join("below"))));
        assert_eq!(names(&dir), ["file"]);
        dir.finish();
    }

    #[cfg(all(feature = "store-sqlite", feature = "blob-fs"))]
    #[test]
    fn stores_refuses_a_root_with_one_store_of_the_two() {
        let dir = scratch("mix-stores-one");
        let records_only = dir.owner_dir(dir.join("records-only"));
        made_records(&dir, &records_only);
        let records = SqliteStore::create(&records_only.join(RECORDS), host())
            .expect("the record store is made");
        dir.made_dir(records_only.join(RECORDS));
        let scope = ScopeId::mint(Timestamp::from_millis(START), 1).expect("the start has ids");
        let compartment = CompartmentId::of(scope);
        let cursor = SourceCursor::new(
            SourceId::new("mix-source-0").expect("a source text"),
            60_000,
            scope,
            compartment,
            Timestamp::from_millis(START),
        );
        records
            .commit(Transaction::new().put(Record::SourceCursor(cursor), Expect::Absent))
            .expect("the cursor commits");
        drop(records);
        let blobs_only = dir.owner_dir(dir.join("blobs-only"));
        made_blobs(&dir, &blobs_only, &[compartment]);
        let blobs = FsBlobStore::create(&blobs_only.join(BLOBS), Durability::Full)
            .expect("the blob store is made");
        dir.made_dir(blobs_only.join(BLOBS));
        blobs.put(compartment, b"payload").expect("the blob is put");
        drop(blobs);
        for (root, held) in [(&records_only, RECORDS), (&blobs_only, BLOBS)] {
            let before = snapshot(root);
            assert!(
                matches!(stores::create(root), Err(stores::Error::OneStore)),
                "create: {held}"
            );
            assert_eq!(
                snapshot(root),
                before,
                "create leaves the {held} root unchanged"
            );
            assert!(
                matches!(stores::open(root), Err(stores::Error::OneStore)),
                "open: {held}"
            );
            assert_eq!(
                snapshot(root),
                before,
                "open leaves the {held} root unchanged"
            );
            let taken = take_in(root, 30);
            assert!(
                matches!(taken, Err(footprint::Error::Occupied)),
                "take_in: {taken:?}"
            );
            assert_eq!(
                snapshot(root),
                before,
                "take_in leaves the {held} root unchanged"
            );
            assert!(
                matches!(stores::open(root), Err(stores::Error::OneStore)),
                "open after take_in: {held}"
            );
            assert_eq!(names(root), [held], "the root keeps its one store alone");
        }
        // A link to nothing at a store name still holds the name. commentlint: allow(JUDGE)
        let dangling = dir.owner_dir(dir.join("dangling"));
        std::os::unix::fs::symlink(dir.join("nowhere"), dir.made_file(dangling.join(RECORDS)))
            .expect("the link is made");
        let taken = take_in(&dangling, 30);
        assert!(
            matches!(taken, Err(footprint::Error::Occupied)),
            "{taken:?}"
        );
        assert_eq!(names(&dangling), [RECORDS]);
        dir.finish();
    }

    #[cfg(all(feature = "store-sqlite", feature = "blob-fs"))]
    #[test]
    fn stores_open_refuses_a_blob_store_made_with_nosync() {
        let dir = scratch("mix-stores-nosync");
        made_records(&dir, &dir);
        made_blobs(&dir, &dir, &[]);
        drop(SqliteStore::create(&dir.join(RECORDS), host()).expect("the record store is made"));
        drop(
            FsBlobStore::create(&dir.join(BLOBS), Durability::NoSync)
                .expect("the blob store is made"),
        );
        made_again(&dir, &dir);
        let before = snapshot(&dir);
        assert!(matches!(stores::open(&dir), Err(stores::Error::NotFull)));
        assert_eq!(
            snapshot(&dir),
            before,
            "the refused open leaves both stores unchanged"
        );
        dir.finish();
    }

    /// An empty `records` beside a `NoSync` blob store: judging the blob store first answers `NotFull`, where the commentlint: allow(JUDGE)
    /// record store's `open` would answer that `records` holds no store file. commentlint: allow(JUDGE)
    #[cfg(all(feature = "store-sqlite", feature = "blob-fs"))]
    #[test]
    fn stores_open_judges_the_blob_store_first() {
        let dir = scratch("mix-stores-blob-first");
        fs::create_dir(dir.join(RECORDS)).expect("an empty records directory is made");
        dir.made_dir(dir.join(RECORDS));
        made_blobs(&dir, &dir, &[]);
        drop(
            FsBlobStore::create(&dir.join(BLOBS), Durability::NoSync)
                .expect("the blob store is made"),
        );
        dir.made_dir(dir.join(BLOBS));
        let before = snapshot(&dir);
        assert!(matches!(stores::open(&dir), Err(stores::Error::NotFull)));
        assert_eq!(snapshot(&dir), before, "the refused open changes nothing");
        dir.finish();
    }

    /// A root that its group can write, and a link at the root's name, are refused by both functions, which make commentlint: allow(JUDGE)
    /// neither store and leave the link's target as it was. commentlint: allow(JUDGE)
    #[cfg(all(feature = "store-sqlite", feature = "blob-fs"))]
    #[test]
    fn stores_refuses_a_shared_root_and_a_linked_root() {
        let dir = scratch("mix-stores-private");
        let shared = dir.owner_dir(dir.join("shared"));
        fs::set_permissions(&shared, fs::Permissions::from_mode(0o770)).expect("the mode is set");
        let target = dir.owner_dir(dir.join("target"));
        let linked = dir.made_file(dir.join("linked"));
        std::os::unix::fs::symlink(&target, &linked).expect("the link is made");
        let trailing = PathBuf::from(format!("{}/", linked.display()));
        let others = dir.owner_dir(dir.join("others"));
        fs::set_permissions(&others, fs::Permissions::from_mode(0o702)).expect("the mode is set");
        let file = dir.made_file(dir.join("file"));
        fs::write(&file, b"kept").expect("a regular file is written");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).expect("the mode is set");
        // A shared root and a linked root that each hold one store answer `NotPrivate`, judged before the pair. commentlint: allow(JUDGE)
        let shared_one = dir.owner_dir(dir.join("shared-one"));
        made_records(&dir, &shared_one);
        drop(
            SqliteStore::create(&shared_one.join(RECORDS), host())
                .expect("the record store is made"),
        );
        dir.made_dir(shared_one.join(RECORDS));
        fs::set_permissions(&shared_one, fs::Permissions::from_mode(0o770))
            .expect("the mode is set");
        let one_target = dir.owner_dir(dir.join("one-target"));
        made_records(&dir, &one_target);
        drop(
            SqliteStore::create(&one_target.join(RECORDS), host())
                .expect("the record store is made"),
        );
        dir.made_dir(one_target.join(RECORDS));
        let linked_one = dir.made_file(dir.join("linked-one"));
        std::os::unix::fs::symlink(&one_target, &linked_one).expect("the link is made");
        let held = [snapshot(&shared_one), snapshot(&one_target)];
        for root in [
            &shared,
            &linked,
            &trailing,
            &others,
            &file,
            &shared_one,
            &linked_one,
        ] {
            assert!(
                matches!(stores::create(root), Err(stores::Error::NotPrivate)),
                "create: {root:?}"
            );
            assert!(
                matches!(stores::open(root), Err(stores::Error::NotPrivate)),
                "open: {root:?}"
            );
        }
        assert_eq!(names(&shared), Vec::<String>::new());
        assert_eq!(names(&target), Vec::<String>::new());
        assert_eq!(names(&others), Vec::<String>::new());
        assert_eq!(fs::read(&file).expect("the file reads"), b"kept");
        assert_eq!([snapshot(&shared_one), snapshot(&one_target)], held);
        // `take_in` refuses a linked or a shared directory before it makes either store. commentlint: allow(JUDGE)
        for root in [&shared, &linked, &others, &file] {
            let taken = take_in(root, 30);
            assert!(
                matches!(taken, Err(footprint::Error::NotPrivate)),
                "{root:?}: {taken:?}"
            );
        }
        assert_eq!(names(&shared), Vec::<String>::new());
        assert_eq!(names(&target), Vec::<String>::new());
        // `take_in` refuses an absent directory and makes none. commentlint: allow(JUDGE)
        let absent = dir.join("absent");
        let taken = take_in(&absent, 30);
        assert!(
            matches!(taken, Err(footprint::Error::NotPrivate)),
            "{taken:?}"
        );
        assert!(
            fs::symlink_metadata(&absent).is_err(),
            "the absent directory stays absent"
        );
        dir.finish();
    }

    /// `create` syncs the directory that holds the root's entry, opened through `..`: for a root spelled commentlint: allow(JUDGE)
    /// `pair/child/..`, that is the parent of `pair`, and `child`, which its owner can search and cannot read, commentlint: allow(JUDGE)
    /// is never opened. Where the parent of a root cannot be read, the sync fails before either store is made, commentlint: allow(JUDGE)
    /// for an absent root and an existing one, and a retry after the mode is restored makes both stores. commentlint: allow(JUDGE)
    #[cfg(all(feature = "store-sqlite", feature = "blob-fs"))]
    #[test]
    fn stores_create_syncs_the_directory_that_holds_the_root() {
        let dir = scratch("mix-stores-parent-sync");
        let pair = dir.owner_dir(dir.join("pair"));
        let child = dir.owner_dir(pair.join("child"));
        fs::set_permissions(&child, fs::Permissions::from_mode(0o300)).expect("the mode is set");
        if fs::File::open(&child).is_ok() {
            // The process reads past mode bits, so the case observes nothing. commentlint: allow(JUDGE)
            fs::set_permissions(&child, fs::Permissions::from_mode(0o700))
                .expect("the mode is set");
            dir.finish();
            return;
        }
        made_records(&dir, &pair);
        made_blobs(&dir, &pair, &[]);
        let (records, blobs) = stores::create(&child.join("..")).expect("both stores are made");
        made_again(&dir, &pair);
        drop((records, blobs));
        fs::set_permissions(&child, fs::Permissions::from_mode(0o700)).expect("the mode is set");
        assert_eq!(names(&pair), [BLOBS, "child", RECORDS]);

        let parent = dir.owner_dir(dir.join("parent"));
        let existing = dir.owner_dir(parent.join("existing"));
        // The wiring makes an absent root before the parent's sync fails, so the refused call leaves it. commentlint: allow(JUDGE)
        dir.made_dir(parent.join("absent"));
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o300)).expect("the mode is set");
        for root in [parent.join("absent"), existing.clone()] {
            let refused = stores::create(&root);
            assert!(
                matches!(
                    refused,
                    Err(stores::Error::Root(std::io::ErrorKind::PermissionDenied))
                ),
                "{root:?}"
            );
            assert_eq!(
                names(&root),
                Vec::<String>::new(),
                "{root:?}: neither store"
            );
        }
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o700)).expect("the mode is set");
        dir.made_dir(parent.join("absent"));
        made_records(&dir, &existing);
        made_blobs(&dir, &existing, &[]);
        drop(stores::create(&existing).expect("a retry makes both stores"));
        made_again(&dir, &existing);
        assert_eq!(names(&existing), [BLOBS, RECORDS]);
        // A root below a directory that its owner cannot search is a lookup error and no absent root. commentlint: allow(JUDGE)
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o600)).expect("the mode is set");
        let denied = std::io::ErrorKind::PermissionDenied;
        assert!(
            matches!(stores::open(&existing), Err(stores::Error::Root(kind)) if kind == denied),
            "open"
        );
        assert!(
            matches!(stores::create(&existing), Err(stores::Error::Root(kind)) if kind == denied),
            "create"
        );
        let taken = take_in(&existing, 30);
        assert!(
            matches!(taken, Err(footprint::Error::Directory(kind)) if kind == denied),
            "{taken:?}"
        );
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o700)).expect("the mode is set");
        drop(stores::open(&existing).expect("both stores open with the mode back"));
        dir.finish();
    }

    /// `stores::open` holds the record directory handle across `SqliteStore::open`, then syncs the handle. At
    /// mode 0300, `File::open` returns `PermissionDenied` for the record directory.
    #[cfg(all(feature = "store-sqlite", feature = "blob-fs"))]
    #[test]
    fn stores_open_refuses_a_record_store_whose_directory_sync_fails() {
        let dir = scratch("mix-stores-records-sync");
        made_records(&dir, &dir);
        made_blobs(&dir, &dir, &[]);
        drop(stores::create(&dir).expect("both stores are made"));
        made_again(&dir, &dir);
        let records = dir.join(RECORDS);
        fs::set_permissions(&records, fs::Permissions::from_mode(0o300)).expect("the mode is set");
        if fs::File::open(&records).is_ok() {
            // The process reads past mode bits, so the case observes nothing. commentlint: allow(JUDGE)
            fs::set_permissions(&records, fs::Permissions::from_mode(0o700))
                .expect("the mode is set");
            dir.finish();
            return;
        }
        let refused = stores::open(&dir);
        fs::set_permissions(&records, fs::Permissions::from_mode(0o700)).expect("the mode is set");
        assert!(
            matches!(
                refused,
                Err(stores::Error::Root(std::io::ErrorKind::PermissionDenied))
            ),
            "{refused:?}"
        );
        drop(stores::open(&dir).expect("both stores open with the mode back"));
        dir.finish();
    }

    /// Opening a FIFO for blocking reads waits until a writer connects.
    #[cfg(all(feature = "store-sqlite", feature = "blob-fs"))]
    #[test]
    fn stores_open_refuses_a_fifo_at_the_record_store_name_without_opening_it() {
        let dir = scratch("mix-stores-records-fifo");
        made_blobs(&dir, &dir, &[]);
        drop(
            FsBlobStore::create(&dir.join(BLOBS), Durability::Full)
                .expect("the blob store is made"),
        );
        dir.made_dir(dir.join(BLOBS));
        let fifo = dir.made_file(dir.join(RECORDS));
        let made = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .expect("mkfifo starts");
        assert!(made.success(), "mkfifo makes the FIFO");
        let (send, receive) = std::sync::mpsc::channel();
        let root = dir.to_path_buf();
        std::thread::spawn(move || {
            let refused = stores::open(&root).map(drop);
            send.send(refused).expect("the case waits for the answer");
        });
        let refused = receive
            .recv_timeout(std::time::Duration::from_secs(20))
            .expect("stores::open returns");
        assert!(
            matches!(
                refused,
                Err(stores::Error::Records(
                    tod_store_sqlite::OpenError::NotRegularFile
                ))
            ),
            "{refused:?}"
        );
        dir.finish();
    }

    /// The snapshot fails on a link, whether it names a file or nothing, and reads no byte through it. commentlint: allow(JUDGE)
    #[cfg(all(feature = "store-sqlite", feature = "blob-fs"))]
    #[test]
    fn the_snapshot_fails_on_a_link() {
        let dir = scratch("mix-snapshot-link");
        let held = dir.owner_dir(dir.join("held"));
        let target = dir.made_file(dir.join("target"));
        fs::write(&target, b"outside").expect("the link's target is written");
        for (name, to) in [("file", target.clone()), ("dangling", dir.join("nowhere"))] {
            let link = dir.made_file(held.join(name));
            std::os::unix::fs::symlink(&to, &link).expect("the link is made");
            let path = held.clone();
            let taken = std::panic::catch_unwind(move || snapshot(&path));
            assert!(taken.is_err(), "{name}: the snapshot refuses the link");
            fs::remove_file(&link).expect("the link is removed");
        }
        assert_eq!(snapshot(&held), BTreeMap::new());
        dir.finish();
    }

    /// The text of each refusal of the wiring and of the footprint: a named reason, and an error kind where the commentlint: allow(JUDGE)
    /// variant holds one. commentlint: allow(JUDGE)
    #[cfg(all(feature = "store-sqlite", feature = "blob-fs"))]
    #[test]
    fn each_refusal_names_its_reason() {
        let kind = std::io::ErrorKind::PermissionDenied;
        let wiring = [
            (
                stores::Error::OneStore,
                "the root holds one store of the two",
            ),
            (
                stores::Error::NotFull,
                "the blob store's durability is not full",
            ),
            (
                stores::Error::NotPrivate,
                "the root is not a directory that its owner alone can write",
            ),
            (stores::Error::Root(kind), "the root: permission denied"),
        ];
        for (error, text) in wiring {
            assert_eq!(error.to_string(), text);
        }
        let (records, blobs) = (
            tod_store_sqlite::OpenError::PathExists,
            tod_blob_fs::OpenError::NotDirectory,
        );
        assert_eq!(
            stores::Error::Records(records.clone()).to_string(),
            format!("the record store: {records}")
        );
        assert_eq!(
            stores::Error::Blobs(blobs.clone()).to_string(),
            format!("the blob store: {blobs}")
        );
        assert_eq!(
            footprint::Error::Records(records.clone()).to_string(),
            format!("the record store: {records}")
        );
        assert_eq!(
            footprint::Error::Blobs(blobs.clone()).to_string(),
            format!("the blob store: {blobs}")
        );
        let taking = [
            (
                footprint::Error::NotPrivate,
                "the directory is not one that its owner alone can write",
            ),
            (
                footprint::Error::Occupied,
                "the directory already holds a store name",
            ),
            (footprint::Error::Mint, "an id could not be minted"),
            (
                footprint::Error::Version,
                "a cursor's version has no successor",
            ),
            (footprint::Error::EngineFile, "an engine log file remains"),
            (
                footprint::Error::Walk(kind),
                "the walk of the stores: permission denied",
            ),
            (
                footprint::Error::Directory(kind),
                "the footprint's directory: permission denied",
            ),
        ];
        for (error, text) in taking {
            assert_eq!(error.to_string(), text);
        }
    }

    /// An empty path names no root: each of the three calls refuses it and makes nothing. commentlint: allow(JUDGE)
    #[cfg(all(feature = "store-sqlite", feature = "blob-fs"))]
    #[test]
    fn an_empty_path_is_refused() {
        let empty = Path::new("");
        assert!(matches!(stores::create(empty), Err(stores::Error::Root(_))));
        assert!(matches!(stores::open(empty), Err(stores::Error::Root(_))));
        let taken = take_in(empty, 30);
        assert!(
            matches!(taken, Err(footprint::Error::Directory(_))),
            "{taken:?}"
        );
    }

    /// `bench` refuses a name outside the measured two before any filesystem call, and fails where its commentlint: allow(JUDGE)
    /// directory cannot be made, leaving the scratch parent's entries as they were. commentlint: allow(JUDGE)
    #[cfg(all(feature = "store-sqlite", feature = "blob-fs"))]
    #[test]
    fn the_bench_fails_on_an_unknown_name_and_an_unusable_directory() {
        // Every name resolves inside this fixture, so a bench that lost its guard could reach this fixture alone. commentlint: allow(JUDGE)
        let dir = scratch("mix-bench-refusals");
        fs::write(dir.made_file(dir.join("sentinel")), b"kept").expect("a sentinel is written");
        let parent = dir.owner_dir(dir.join("parent"));
        fs::write(dir.made_file(parent.join("sentinel")), b"kept").expect("a sentinel is written");
        dir.owner_dir(parent.join("burst_intake"));
        let absolute = dir.owner_dir(dir.join("absolute"));
        fs::write(dir.made_file(absolute.join("sentinel")), b"kept")
            .expect("a sentinel is written");
        // A run directory of any of the names would stand in one of these three, whose times then move. commentlint: allow(JUDGE)
        let held = [dir.to_path_buf(), parent.clone(), absolute.clone()];
        let held: Vec<&Path> = held.iter().map(PathBuf::as_path).collect();
        let absolute = absolute.display().to_string();
        let before = snapshot(&dir);
        let stamped = stamps(&held);
        for name in [
            "",
            ".",
            "..",
            "burst_intake",
            "hot-bytes",
            absolute.as_str(),
        ] {
            assert_eq!(
                footprint::bench(name, &parent),
                std::process::ExitCode::FAILURE,
                "{name:?}"
            );
            assert_eq!(
                snapshot(&dir),
                before,
                "{name:?} leaves the parent unchanged"
            );
            assert_eq!(
                stamps(&held),
                stamped,
                "{name:?} makes and removes no entry"
            );
        }
        let file = parent.join("sentinel");
        assert_eq!(
            footprint::bench("hot_bytes", &file),
            std::process::ExitCode::FAILURE
        );
        assert_eq!(snapshot(&dir), before, "a file as the parent stays a file");
        assert_eq!(stamps(&held), stamped, "a file as the parent holds no run");
        dir.finish();
    }

    #[cfg(all(feature = "store-sqlite", feature = "blob-fs"))]
    #[test]
    fn the_footprint_of_2000_events_equals_a_walk_and_reads_back() {
        const TAKEN: usize = 2_000;
        let dir = scratch("mix-footprint-2000");
        made_take(&dir, &dir);
        let footprint = take_in(&dir, TAKEN as u64).expect("the footprint takes the events in");
        made_again(&dir, &dir);
        let events = &events(0)[..TAKEN];
        let mut distinct: BTreeMap<(u64, u64), usize> = BTreeMap::new();
        for event in events {
            distinct.insert((event.compartment, event.payload), event.len);
        }
        assert!(distinct.len() < TAKEN, "the first events hold repeats");
        assert_eq!(footprint.events, TAKEN as u64);
        assert_eq!(footprint.writing_puts, distinct.len() as u64);
        assert_eq!(
            footprint.distinct_bytes,
            distinct.values().sum::<usize>() as u64
        );
        let (records_dir, blobs_dir) = (dir.join(RECORDS), dir.join(BLOBS));
        assert_eq!(footprint.bytes, walk(&records_dir) + walk(&blobs_dir));

        let start = Timestamp::from_millis(START);
        let minted = |n| ScopeId::mint(start, mint_draw(n)).expect("the start has ids");
        let scopes: Vec<ScopeId> = (0..4).map(minted).collect();
        let tasks: Vec<TaskId> = (4..504)
            .map(|n| TaskId::mint(start, mint_draw(n)).expect("the start has ids"))
            .collect();
        let subjects: Vec<SubjectId> = (504..2_504)
            .map(|n| SubjectId::mint(start, mint_draw(n)).expect("the start has ids"))
            .collect();

        let zero: tod_store_sqlite::HostClock = Arc::new(|| Timestamp::from_millis(0));
        let records = SqliteStore::open(&records_dir, zero).expect("the record store opens");
        let blobs = FsBlobStore::open(&blobs_dir).expect("the blob store opens");
        assert_eq!(blobs.durability(), Durability::NoSync);
        assert_eq!(
            records.now().expect("the store's clock reads"),
            Timestamp::from_millis(START + TAKEN as u64 - 1),
            "the last commit raised the clock mark to the last event's time"
        );
        for kind in RecordKind::ALL
            .into_iter()
            .filter(|kind| !matches!(kind, RecordKind::Event | RecordKind::SourceCursor))
        {
            let rows = records.scan(kind).expect("the store scans");
            assert!(rows.is_empty(), "the footprint writes no {kind:?}");
        }
        let rows = records.scan(RecordKind::Event).expect("the store scans");
        assert_eq!(rows.len(), TAKEN, "every event scans back once");
        let mut stored = BTreeMap::new();
        for row in rows {
            let Record::Event(event) = row.into_record() else {
                panic!("a scan of events returns events");
            };
            stored.insert(event.delivery_id.key().as_str().to_owned(), event);
        }
        for (at, event) in (0_u64..).zip(events) {
            let now = Timestamp::from_millis(START + at);
            let found = &stored[&event.delivery_key];
            let scope = scopes[event.compartment as usize];
            let id = EventId::mint(now, mint_draw(2_504 + 2 * at)).expect("the time has ids");
            let correlation = event.correlated.then(|| {
                CorrelationId::mint(now, mint_draw(2_505 + 2 * at)).expect("the time has ids")
            });
            let source = format!("mix-source-{}", event.source);
            let bytes = payload(0, event.payload, event.len);
            assert_eq!(found.id, id, "event {at}");
            assert_eq!(
                (found.scope, found.compartment),
                (scope, CompartmentId::of(scope)),
                "event {at}"
            );
            assert_eq!(
                found.subjects,
                [subjects[event.subject as usize]],
                "event {at}"
            );
            assert_eq!(found.task, Some(tasks[event.task as usize]), "event {at}");
            assert_eq!(found.correlation_id, correlation, "event {at}");
            assert_eq!(found.delivery_id.source().as_str(), source, "event {at}");
            assert_eq!(
                found.kind.as_str(),
                format!("mix.kind.{}", event.kind),
                "event {at}"
            );
            assert_eq!(found.payload_hash, ContentHash::of(&bytes), "event {at}");
            assert_eq!(found.created_at, now, "event {at}");
            assert_eq!(found.status, EventStatus::Pending, "event {at}");
        }

        let mut model: BTreeMap<String, (SourceCursor, u64)> = BTreeMap::new();
        for (first, chunk) in (0_u64..).step_by(30).zip(events.chunks(30)) {
            let lead = &chunk[0];
            let text = format!("mix-source-{}", lead.source);
            let scope = scopes[lead.compartment as usize];
            let created = Timestamp::from_millis(START + first);
            let source = SourceId::new(&text).expect("a source text");
            let fresh = SourceCursor::new(source, 60_000, scope, CompartmentId::of(scope), created);
            model
                .entry(text)
                .and_modify(|(_, version)| *version += 1)
                .or_insert((fresh, 1));
        }
        let mut cursors = BTreeMap::new();
        for row in records
            .scan(RecordKind::SourceCursor)
            .expect("the store scans")
        {
            let version = row.version();
            let Record::SourceCursor(cursor) = row.into_record() else {
                panic!("a scan of cursors returns cursors");
            };
            cursors.insert(cursor.source.as_str().to_owned(), (cursor, version));
        }
        assert_eq!(
            cursors, model,
            "each chunk puts its first event's source cursor"
        );

        for ((compartment, index), len) in &distinct {
            let bytes = payload(0, *index, *len);
            let at = CompartmentId::of(scopes[*compartment as usize]);
            let read = blobs.get(at, &ContentHash::of(&bytes));
            assert_eq!(
                read.expect("the blob store reads"),
                Some(bytes),
                "payload {index}"
            );
        }
        drop((records, blobs));

        for (index, scope) in (0_u64..).zip(&scopes) {
            let file = blobs_dir.join(file_name(CompartmentId::of(*scope)));
            let connection = Connection::open_with_flags(&file, OpenFlags::SQLITE_OPEN_READ_ONLY)
                .expect("the compartment's file opens");
            let rows: i64 = connection
                .query_row("SELECT count(*) FROM blob", [], |row| row.get(0))
                .expect("the row count reads");
            let held = distinct.keys().filter(|(at, _)| *at == index).count() as i64;
            assert_eq!(
                rows, held,
                "compartment {index} holds one row for each distinct payload"
            );
        }
        dir.finish();
    }

    #[cfg(all(feature = "store-sqlite", feature = "blob-fs"))]
    #[test]
    fn two_footprints_of_the_same_events_are_equal() {
        let dir = scratch("mix-footprint-twice");
        let (first, second) = (
            dir.owner_dir(dir.join("first")),
            dir.owner_dir(dir.join("second")),
        );
        made_take(&dir, &first);
        made_take(&dir, &second);
        let one = take_in(&first, 600).expect("the first footprint takes the events in");
        let two = take_in(&second, 600).expect("the second footprint takes the events in");
        made_again(&dir, &first);
        made_again(&dir, &second);
        // The tallies and every file's name and length agree. A file system's speculative preallocation can give
        // equal-length files different block counts. The test permits an allocation difference of up to 2 percent
        // of the first run's bytes.
        let logical = |footprint: Footprint| {
            (
                footprint.events,
                footprint.writing_puts,
                footprint.distinct_bytes,
            )
        };
        assert_eq!(logical(one), logical(two));
        const NOISE_PERCENT: u64 = 2;
        assert!(
            one.bytes.abs_diff(two.bytes) * 100 <= one.bytes * NOISE_PERCENT,
            "the allocated bytes agree within the noise bound: {} and {}",
            one.bytes,
            two.bytes
        );
        let lengths = |root: &Path| -> BTreeMap<PathBuf, Option<usize>> {
            snapshot(root)
                .into_iter()
                .map(|(path, bytes)| (path, bytes.map(|bytes| bytes.len())))
                .collect()
        };
        assert_eq!(lengths(&first), lengths(&second));
        dir.finish();
    }

    /// A reader holds the record store's file open while the footprint runs, so the engine keeps its log and
    /// index when the footprint drops its handle.
    #[cfg(all(feature = "store-sqlite", feature = "blob-fs"))]
    #[test]
    fn the_footprint_fails_where_an_engine_log_remains() {
        let dir = scratch("mix-footprint-log");
        made_take(&dir, &dir);
        let log = dir.join(RECORDS).join("store.db-wal");
        let (opened, release) = (std::sync::mpsc::channel(), std::sync::mpsc::channel::<()>());
        let reader = std::thread::spawn({
            let file = dir.join(RECORDS).join("store.db");
            move || {
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
                while !log.exists() {
                    assert!(
                        std::time::Instant::now() < deadline,
                        "the store's log appears"
                    );
                    std::thread::yield_now();
                }
                let connection =
                    Connection::open_with_flags(&file, OpenFlags::SQLITE_OPEN_READ_ONLY)
                        .expect("the reader opens the store's file");
                connection
                    .busy_timeout(std::time::Duration::from_secs(5))
                    .expect("the reader sets its timeout");
                let _: i64 = connection
                    .query_row("SELECT count(*) FROM sqlite_master", [], |row| row.get(0))
                    .expect("the reader reads");
                opened.0.send(()).expect("the case waits");
                release.1.recv().expect("the case releases the reader");
            }
        });
        let taken = take_in(&dir, 2_000);
        made_again(&dir, &dir);
        assert!(
            matches!(taken, Err(footprint::Error::EngineFile)),
            "{taken:?}"
        );
        opened
            .1
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("the reader held the file open");
        release.0.send(()).expect("the reader waits");
        reader.join().expect("the reader ends");
        dir.finish();
    }

    #[cfg(all(feature = "store-sqlite", feature = "blob-fs"))]
    #[test]
    #[ignore = "takes the whole mix in; run by name for the split"]
    fn footprint_split() {
        let dir = scratch("mix-footprint-split");
        made_take(&dir, &dir);
        let footprint = take_in(&dir, EVENTS).expect("the footprint takes the mix in");
        made_again(&dir, &dir);
        let (records, blobs) = (walk(&dir.join(RECORDS)), walk(&dir.join(BLOBS)));
        let figures = format!("{footprint:?}, records {records}, blobs {blobs}");
        let sum = records + blobs;
        assert_eq!(sum, footprint.bytes, "{figures}");
        let line =
            |measure, value| format!(r#"tod-measure {{"measure": "{measure}", "value": {value}}}"#);
        assert_eq!(
            measure_line("hot_bytes", &footprint),
            Some(line("hot_bytes", sum.to_string())),
            "{figures}"
        );
        let fraction = format!("{:05}", sum % 100_000);
        let per_event = match fraction.trim_end_matches('0') {
            "" => (sum / 100_000).to_string(),
            digits => format!("{}.{digits}", sum / 100_000),
        };
        assert_eq!(
            measure_line("bytes_per_event", &footprint),
            Some(line("bytes_per_event", per_event)),
            "{figures}"
        );
        let beyond = blobs
            .checked_sub(footprint.distinct_bytes)
            .unwrap_or_else(|| {
                panic!("the blob store holds less than the distinct payloads' length: {figures}")
            });
        println!(
            "records {records} blobs {blobs} distinct_bytes {} blobs_beyond_distinct {beyond} distinct_payloads {}",
            footprint.distinct_bytes, footprint.writing_puts
        );
        // The reopened record store, under a host clock fixed at 0, reads the last event's time from its clock commentlint: allow(JUDGE)
        // mark. It scans 100,000 events, one at each millisecond from the start, and one cursor for each source, commentlint: allow(JUDGE)
        // whose versions sum to the count of commits. commentlint: allow(JUDGE)
        let zero: tod_store_sqlite::HostClock = Arc::new(|| Timestamp::from_millis(0));
        let stored = SqliteStore::open(&dir.join(RECORDS), zero).expect("the record store opens");
        assert_eq!(
            stored.now().expect("the store's clock reads"),
            Timestamp::from_millis(START + EVENTS - 1)
        );
        let times: std::collections::BTreeSet<u64> = stored
            .scan(RecordKind::Event)
            .expect("the store scans")
            .into_iter()
            .map(|row| match row.into_record() {
                Record::Event(event) => event.created_at.as_millis(),
                other => panic!("a scan of events returns events: {other:?}"),
            })
            .collect();
        assert!(
            times.iter().copied().eq(START..START + EVENTS),
            "each event stands at its own millisecond"
        );
        let cursors = stored
            .scan(RecordKind::SourceCursor)
            .expect("the store scans");
        assert_eq!(cursors.len() as u64, mix::SOURCES);
        let commits: u64 = cursors.iter().map(|row| row.version()).sum();
        assert_eq!(
            commits,
            EVENTS.div_ceil(30),
            "one cursor put for each commit"
        );
        drop(stored);
        dir.finish();
    }
}
