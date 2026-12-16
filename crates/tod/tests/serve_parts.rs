//! These tests exercise argument parsing, registration during setup, and health-file behavior directly, over
//! real adapters in a case directory with a store clock the case sets.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs::{self, DirBuilder};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use tod::serve::Stops;
use tod::serve::args::{self, Usage};
use tod::serve::health::{HealthFile, Reason, Status};
use tod::serve::layout::{DATA, HEALTH, Layout, SINK, SPOOL};
use tod::serve::setup::{self, Opened};
use tod::serve::stop::Stop;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::clock::InMemoryClock;
use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::ports::record_store::{Record, RecordKind, RecordStore, Versioned};
use tod_core::records::{CompartmentId, ContentHash, DestinationId, Key, ScopeId, Timestamp};
use tod_store_sqlite::{HostClock, SqliteStore};

const START: u64 = 1_750_000_000_000;

const LINE: [&str; 10] = [
    "--mode",
    "shadow",
    "--bind",
    "127.0.0.1",
    "--port",
    "0",
    "--destination",
    "private",
    "--region",
    "test-1",
];

fn words(line: &[&str]) -> Vec<OsString> {
    line.iter().map(OsString::from).collect()
}

struct Case {
    dir: PathBuf,
}

impl Case {
    fn new(name: &str) -> Self {
        static MADE: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("a time after the epoch")
            .as_nanos();
        let count = MADE.fetch_add(1, Ordering::Relaxed);
        let name = format!("{name}-{}-{nanos}-{count}", std::process::id());
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .expect("a new case directory");
        Self { dir }
    }

    fn layout(&self) -> Layout {
        Layout::new(&self.dir)
    }

    fn finish(self) {
        fs::remove_dir_all(&self.dir).expect("the case's directory is removed");
    }
}

fn store_clock() -> HostClock {
    Arc::new(|| Timestamp::from_millis(START))
}

fn no_stops() -> Stops {
    Arc::new(|_| {})
}

fn set_up(case: &Case, stops: &Stops) -> Result<Opened, Reason> {
    let clock = InMemoryClock::new(Timestamp::from_millis(START));
    let entropy = InMemoryEntropy::new(case.dir.as_os_str().len() as u64);
    let publish = BTreeSet::new();
    setup::set_up(
        &case.layout(),
        &store_clock(),
        &publish,
        (&clock, &entropy),
        stops,
    )
}

fn listing(dir: &Path) -> Vec<(String, u64)> {
    let mut names: Vec<(String, u64)> = fs::read_dir(dir)
        .expect("a listing")
        .map(|entry| {
            let entry = entry.expect("an entry");
            let name = entry.file_name().into_string().expect("a UTF-8 name");
            (
                name,
                fs::symlink_metadata(entry.path()).expect("metadata").ino(),
            )
        })
        .collect();
    names.sort();
    names
}

fn names(listing: &[(String, u64)]) -> Vec<&str> {
    listing.iter().map(|(name, _)| name.as_str()).collect()
}

fn leftovers(case: &Case, count: usize) -> Vec<(String, u64)> {
    let tod = case.layout().tod;
    fs::create_dir_all(&tod).expect("var/tod is made");
    for at in 0..count {
        fs::create_dir(tod.join(format!("setup-cut-{at}"))).expect("a leftover");
    }
    listing(&tod)
}

fn records(case: &Case) -> SqliteStore {
    let dir = case.layout().data.join("records");
    SqliteStore::open(&dir, store_clock()).expect("the record store opens")
}

fn scan(records: &dyn RecordStore, kind: RecordKind) -> Vec<Versioned> {
    records.scan(kind).expect("a scan")
}

mod sv_02_args_refused_line {
    use super::*;

    const REQUIRED: [&str; 8] = [
        "--mode",
        "shadow",
        "--port",
        "1",
        "--destination",
        "private",
        "--region",
        "r",
    ];

    fn with(swap: &[(&str, &str)], extra: &[&str]) -> Vec<String> {
        let mut line: Vec<String> = REQUIRED.iter().map(|word| (*word).to_owned()).collect();
        for (option, value) in swap {
            let at = line
                .iter()
                .position(|word| word == option)
                .expect("an option");
            line[at + 1] = (*value).to_owned();
        }
        line.extend(extra.iter().map(|word| (*word).to_owned()));
        line
    }

    /// Each line the entry refuses with status 2: a refused pair is a refused line of `parse`.
    pub fn refused_lines() -> Vec<Vec<String>> {
        let long = "r".repeat(33);
        let owned = |line: &[&str]| line.iter().map(|word| (*word).to_owned()).collect();
        let mut lines: Vec<Vec<String>> = vec![
            Vec::new(),
            owned(&["--mode"]),
            owned(&["--mode", "shadow"]),
            owned(&REQUIRED[..6]),
            owned(&[&["serve"], &REQUIRED[..]].concat()),
            owned(&["--mode=shadow"]),
        ];
        let swaps: [(&str, &str); 17] = [
            ("--mode", "live"),
            ("--mode", "Shadow"),
            ("--destination", "publish"),
            ("--destination", "test"),
            ("--destination", "public"),
            ("--port", "65536"),
            ("--port", "-1"),
            ("--port", "+1"),
            ("--port", ""),
            ("--port", "0x10"),
            ("--region", ""),
            ("--region", "-r"),
            ("--region", "Region"),
            ("--region", "r_1"),
            ("--region", &long),
            ("--region", "r "),
            ("--mode", "shadow "),
        ];
        lines.extend(swaps.iter().map(|swap| with(&[*swap], &[])));
        for extra in [
            &["--bind", "8.8.8.8"][..],
            &["--bind", "0.0.0.0"],
            &["--bind", "::1"],
            &["--bind", "169.254.0.1"],
            &["--bind", "localhost"],
            &["--region", "r"],
            &["--port", "2"],
            &["--secret", "a", "--secret", "b"],
            &["--host", "127.0.0.1"],
            &["--secret"],
            &["--verbose", "1"],
        ] {
            lines.push(with(&[], extra));
        }
        lines
    }

    #[test]
    fn each_refused_line_is_usage() {
        for line in refused_lines() {
            let parsed = args::parse(line.iter().map(OsString::from));
            assert_eq!(parsed.err(), Some(Usage), "{line:?}");
        }
    }

    #[test]
    fn one_pair_of_mode_and_destination_is_admitted() {
        use args::{Destination, Mode};
        let admitted = [
            Destination::Private,
            Destination::Publish,
            Destination::Test,
        ]
        .map(|destination| args::admitted(Mode::Shadow, destination));
        assert_eq!(admitted, [true, false, false]);
    }

    #[test]
    fn the_deployment_line_parses_with_a_secret_named_empty_and_absent() {
        let line = || LINE.iter().map(|word| (*word).to_owned());
        let named = line().chain(["--secret".to_owned(), "name".to_owned()]);
        let empty = line().chain(["--secret".to_owned(), String::new()]);
        for words in [line().collect::<Vec<_>>(), named.collect(), empty.collect()] {
            let parsed = args::parse(words.iter().map(OsString::from));
            let parsed = parsed.unwrap_or_else(|_| panic!("{words:?} parses"));
            let name = parsed.secret.as_ref().map(args::Reference::name);
            assert_eq!(name, words.get(LINE.len() + 1).map(String::as_str));
            assert_eq!((parsed.port, parsed.region.as_str()), (0, "test-1"));
        }
        let reordered = [
            "--region",
            "r",
            "--destination",
            "private",
            "--port",
            "8",
            "--mode",
            "shadow",
        ];
        let parsed = args::parse(words(&reordered)).expect("any order parses");
        assert_eq!(
            parsed.bind,
            std::net::Ipv4Addr::LOCALHOST,
            "the bind defaults to loopback"
        );
        assert_eq!((parsed.port, parsed.region.as_str()), (8, "r"));
        for bind in ["10.0.0.1", "172.16.0.1", "192.168.1.1", "127.0.0.2"] {
            let line = [&reordered[..], &["--bind", bind]].concat();
            let parsed = args::parse(words(&line)).expect("a private bind");
            assert_eq!(parsed.bind.to_string(), bind);
        }
        let widest = [
            "--mode",
            "shadow",
            "--port",
            "65535",
            "--destination",
            "private",
            "--region",
        ];
        let region = format!("a{}", "-9".repeat(15));
        let line = [&widest[..], &[region.as_str()]].concat();
        let parsed = args::parse(words(&line)).expect("the widest values parse");
        assert_eq!(
            (parsed.port, parsed.region.as_str()),
            (65_535, region.as_str())
        );
    }

    /// Strips each `#[cfg(test)]` module from `text` by counting its braces.
    fn outside_tests(text: &str) -> String {
        let mut kept = String::new();
        let mut lines = text.lines();
        while let Some(line) = lines.next() {
            if line.trim() != "#[cfg(test)]" {
                kept.push_str(line);
                kept.push('\n');
                continue;
            }
            let (mut depth, mut opened) = (0_i64, false);
            for inner in lines.by_ref() {
                depth += inner.matches('{').count() as i64 - inner.matches('}').count() as i64;
                opened |= inner.contains('{');
                if opened && depth <= 0 {
                    break;
                }
            }
        }
        kept
    }

    pub fn sources(dir: &Path, found: &mut Vec<(String, String)>) {
        for entry in fs::read_dir(dir).expect("a listing") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                sources(&path, found);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                let text = fs::read_to_string(&path).expect("a source file");
                found.push((path.display().to_string(), text));
            }
        }
    }

    /// `READS` pairs each permitted environment read outside test modules with its required file.
    const READS: [(&str, &str); 1] = [(
        "src/main.rs",
        "load::run(name, &load::parent(std::env::var_os(\"TMPDIR\")))",
    )];

    /// `judged` reports non-test lines where a monitored pattern remains after removing file-specific `READS`
    /// matches, and the count of each entry's matches in its file.
    fn judged(found: &[(String, String)]) -> (Vec<String>, Vec<usize>) {
        let (mut reads, mut counts) = (Vec::new(), vec![0; READS.len()]);
        for (path, text) in found {
            for (at, line) in outside_tests(text).lines().enumerate() {
                let mut rest = line.to_owned();
                for (count, (file, read)) in counts.iter_mut().zip(READS) {
                    if *path == format!("{}/{file}", env!("CARGO_MANIFEST_DIR")) {
                        *count += rest.matches(read).count();
                        rest = rest.replace(read, "");
                    }
                }
                let calls = [
                    "env::var",
                    "use std::env",
                    "env::temp_dir",
                    "env::home_dir",
                    "env::{",
                    "env as ",
                ];
                if calls.iter().any(|call| rest.contains(call)) {
                    reads.push(format!("{path}:{at}: {line}"));
                }
            }
        }
        (reads, counts)
    }

    #[test]
    fn the_sources_read_the_environment_by_the_closed_list_alone() {
        let mut found = Vec::new();
        sources(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut found,
        );
        assert!(
            found
                .iter()
                .any(|(path, _)| path.ends_with("serve/args.rs"))
        );
        let (reads, counts) = judged(&found);
        assert_eq!(reads, Vec::<String>::new());
        assert_eq!(counts, [1], "each read of the list stands once in its file");
        let read = READS[0].1;
        let at = |file: &str| format!("{}/{file}", env!("CARGO_MANIFEST_DIR"));
        let planted = [
            (
                at("src/main.rs"),
                format!("fn main() {{ {read}; }}\nfn g() {{ {read}; }}\n"),
            ),
            (
                at("src/serve/args.rs"),
                format!("fn parse() {{ {read}; }}\n"),
            ),
            (
                at("src/load.rs"),
                "fn h() { f(std::env::home_dir()); }\n".to_owned(),
            ),
            (
                at("src/serve/src/main.rs"),
                format!("fn main() {{ {read}; }}\n"),
            ),
            (
                at("src/serve/stop.rs"),
                "use std::{env as e};\nuse std::env::{var_os as get};\n".to_owned(),
            ),
            (
                at("src/main.rs"),
                "fn main() { let tmp = std::env::var_os(\"TMPDIR\"); }\n".to_owned(),
            ),
        ];
        let planted: Vec<(String, String)> = planted.into_iter().collect();
        let (reads, counts) = judged(&planted);
        let files: Vec<&str> = reads
            .iter()
            .map(|read| read.split(':').next().unwrap_or(read))
            .collect();
        let expected = [
            "src/serve/args.rs",
            "src/load.rs",
            "src/serve/src/main.rs",
            "src/serve/stop.rs",
            "src/serve/stop.rs",
            "src/main.rs",
        ];
        assert_eq!(files, expected.map(at), "{reads:?}");
        assert_eq!(counts, [2], "a second read in its file counts");
        let planted = "fn f() {}\n#[cfg(test)]\nmod tests {\n    fn g() { std::env::var(\"X\"); }\n}\nfn h() { std::env::var_os(\"Y\"); }\n";
        let kept = outside_tests(planted);
        assert!(!kept.contains("\"X\"") && kept.contains("\"Y\""), "{kept}");
    }
}

mod sv_05_setup_acts_by_what_it_finds {
    use super::*;

    #[test]
    fn no_data_builds_data_with_its_four_parts() {
        let case = Case::new("parts-setup-none");
        drop(set_up(&case, &no_stops()).expect("the set-up builds"));
        assert_eq!(names(&listing(&case.layout().tod)), [DATA]);
        assert_eq!(
            names(&listing(&case.layout().data)),
            ["blobs", "records", SINK, SPOOL]
        );
        case.finish();
    }

    #[test]
    fn leftovers_stay_and_a_build_beside_seven_of_them_and_a_stale_temporary_file_opens() {
        for count in [1, 7] {
            let case = Case::new("parts-setup-leftovers");
            let before = leftovers(&case, count);
            fs::write(case.layout().health_new, "a stale line\n").expect("a stale temporary file");
            drop(set_up(&case, &no_stops()).expect("the set-up builds"));
            let after = listing(&case.layout().tod);
            let kept: Vec<_> = after
                .iter()
                .filter(|(name, _)| name.starts_with("setup-cut-"))
                .cloned()
                .collect();
            assert_eq!(kept, before, "each leftover keeps its inode");
            assert_eq!(after.len(), count + 2, "{after:?}");
            case.finish();
        }
    }

    #[test]
    fn eight_leftovers_build_nothing_and_answer_stores() {
        let case = Case::new("parts-setup-eight");
        let before = leftovers(&case, 8);
        assert_eq!(set_up(&case, &no_stops()).err(), Some(Reason::Stores));
        assert_eq!(
            listing(&case.layout().tod),
            before,
            "no data and no new leftover"
        );
        case.finish();
    }

    #[test]
    fn a_standing_data_opens_in_place_and_leftovers_beside_it_are_not_counted() {
        let case = Case::new("parts-setup-standing");
        drop(set_up(&case, &no_stops()).expect("the set-up builds"));
        let data = listing(&case.layout().data);
        let before = leftovers(&case, 8);
        drop(set_up(&case, &no_stops()).expect("a standing data opens"));
        assert_eq!(
            listing(&case.layout().data),
            data,
            "data's entries keep their inodes"
        );
        assert_eq!(listing(&case.layout().tod), before, "data keeps its inode");
        case.finish();
    }

    #[test]
    fn a_data_with_a_part_moved_away_is_refused_with_its_reason_and_never_rebuilt() {
        let parts = [
            (SPOOL, Reason::Spool),
            (SINK, Reason::Sink),
            ("records", Reason::Stores),
            ("blobs", Reason::Stores),
        ];
        for (part, reason) in parts {
            let case = Case::new("parts-setup-part");
            drop(set_up(&case, &no_stops()).expect("the set-up builds"));
            let data = case.layout().data;
            fs::rename(data.join(part), case.dir.join(part)).expect("the part moves away");
            let before = listing(&data);
            assert_eq!(set_up(&case, &no_stops()).err(), Some(reason), "{part}");
            assert_eq!(listing(&data), before, "{part}: data is not rebuilt");
            assert_eq!(names(&listing(&case.layout().tod)), [DATA]);
            case.finish();
        }
    }

    fn under(dir: &Path) -> usize {
        let table = fs::read_dir("/proc/self/fd").expect("the descriptor table");
        let targets = table.filter_map(|entry| fs::read_link(entry.expect("an entry").path()).ok());
        targets.filter(|target| target.starts_with(dir)).count()
    }

    #[test]
    fn before_the_rename_the_process_holds_no_descriptor_under_var_tod() {
        let case = Case::new("parts-setup-descriptors");
        let layout = case.layout();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        let stops: Stops = Arc::new(move |stop| {
            let mut log = log.lock().unwrap_or_else(PoisonError::into_inner);
            match stop {
                Stop::Spool => log.push(("spool", under(&layout.tod), layout.data.exists())),
                Stop::Dropped(_) => log.push(("dropped", under(&layout.tod), layout.data.exists())),
                Stop::Renamed => {
                    let records = listing(&layout.data.join("records"));
                    let engine = records
                        .iter()
                        .filter(|(name, _)| name.contains('-'))
                        .count();
                    log.push(("renamed", engine, layout.data.exists()));
                }
                _ => {}
            }
        });
        drop(set_up(&case, &stops).expect("the set-up builds"));
        let seen = seen.lock().unwrap_or_else(PoisonError::into_inner).clone();
        assert_eq!(seen.len(), 3, "{seen:?}");
        assert!(
            seen[0].1 > 0 && !seen[0].2,
            "the control: the open parts hold descriptors: {seen:?}"
        );
        assert_eq!(&seen[1..], [("dropped", 0, false), ("renamed", 0, true)]);
        case.finish();
    }

    #[test]
    fn a_failed_rename_answers_stores_and_leaves_the_staging_directory() {
        let case = Case::new("parts-setup-rename");
        let (layout, planted) = (case.layout(), case.layout());
        let renamed = Arc::new(Mutex::new(false));
        let reached = Arc::clone(&renamed);
        let stops: Stops = Arc::new(move |stop| match stop {
            Stop::Dropped(_) => {
                fs::create_dir(&planted.data).expect("a directory at data");
                fs::write(planted.data.join("planted"), "x").expect("a file in it");
            }
            Stop::Renamed => *reached.lock().unwrap_or_else(PoisonError::into_inner) = true,
            _ => {}
        });
        assert_eq!(set_up(&case, &stops).err(), Some(Reason::Stores));
        assert!(
            !*renamed.lock().unwrap_or_else(PoisonError::into_inner),
            "the rename failed"
        );
        assert!(
            layout.data.join("planted").exists(),
            "the planted data stands"
        );
        assert_eq!(
            layout.leftovers().expect("a listing"),
            1,
            "the staging directory stays"
        );
        case.finish();
    }
}

mod sv_10_one_scope_one_cursor_one_commit {
    use super::*;

    fn registration(records: &dyn RecordStore) -> (Vec<Versioned>, Vec<Versioned>) {
        (
            scan(records, RecordKind::Scope),
            scan(records, RecordKind::SourceCursor),
        )
    }

    #[test]
    fn after_the_put_the_store_holds_no_scope_and_no_cursor() {
        let case = Case::new("parts-register-put");
        let staging = Arc::new(Mutex::new(None));
        let read = Arc::new(Mutex::new(None));
        let (at, seen) = (Arc::clone(&staging), Arc::clone(&read));
        let stops: Stops = Arc::new(move |stop| match stop {
            Stop::Staging(path) => {
                *at.lock().unwrap_or_else(PoisonError::into_inner) = Some(path.to_path_buf());
            }
            Stop::BlobPut => {
                let dir = at.lock().unwrap_or_else(PoisonError::into_inner).clone();
                let dir = dir.expect("the staging path").join("records");
                let records = SqliteStore::open(&dir, store_clock()).expect("a second handle");
                let (scopes, cursors) = registration(&records);
                *seen.lock().unwrap_or_else(PoisonError::into_inner) =
                    Some((scopes.len(), cursors.len()));
            }
            _ => {}
        });
        drop(set_up(&case, &stops).expect("the set-up builds"));
        assert_eq!(
            *read.lock().unwrap_or_else(PoisonError::into_inner),
            Some((0, 0))
        );
        case.finish();
    }

    #[test]
    fn a_second_set_up_puts_no_blob_and_changes_neither_record() {
        let case = Case::new("parts-register-twice");
        drop(set_up(&case, &no_stops()).expect("the set-up builds"));
        let blobs = case.layout().data.join("blobs");
        let first = (registration(&records(&case)), listing(&blobs));
        drop(set_up(&case, &no_stops()).expect("the set-up opens"));
        let second = (registration(&records(&case)), listing(&blobs));
        assert_eq!(first, second);
        let (scopes, cursors) = first.0;
        assert_eq!((scopes.len(), cursors.len()), (1, 1));
        let Record::Scope(scope) = scopes[0].record() else {
            panic!("a scope")
        };
        let Record::SourceCursor(cursor) = cursors[0].record() else {
            panic!("a cursor")
        };
        assert_eq!(scope.compartment, CompartmentId::of(scope.id));
        assert!(
            scope.authority.can_read(scope.compartment),
            "the scope reads its own compartment"
        );
        assert_eq!(
            scope.authority.publish_set().count(),
            0,
            "the publish set is empty"
        );
        assert!(
            !scope
                .authority
                .can_publish(&DestinationId::new("private").expect("a name"))
        );
        assert_eq!(
            (cursor.scope, cursor.compartment),
            (scope.id, scope.compartment)
        );
        assert_eq!(cursor.source, setup::source());
        assert_eq!(cursor.stale_after_ms, setup::STALE_AFTER_MS);
        assert_eq!(scope.budget.cap(), setup::BUDGET);
        let store = tod_blob_fs::FsBlobStore::open(&blobs).expect("the blob store opens");
        let empty = ContentHash::of(&[]);
        assert_eq!(
            store.get(scope.compartment, &empty),
            Ok(Some(Vec::new())),
            "the blob of no bytes"
        );
        let row = records(&case)
            .get(&Key::Scope(ScopeId::STORE))
            .expect("a read");
        assert!(row.is_none(), "the store's own row is the operator's");
        case.finish();
    }

    #[test]
    fn the_publish_set_comes_through_the_set_ups_argument() {
        let case = Case::new("parts-register-publish");
        let destination = DestinationId::new("drill").expect("a name");
        let clock = InMemoryClock::new(Timestamp::from_millis(START));
        let entropy = InMemoryEntropy::new(7);
        let publish = BTreeSet::from([destination.clone()]);
        let opened = setup::set_up(
            &case.layout(),
            &store_clock(),
            &publish,
            (&clock, &entropy),
            &no_stops(),
        );
        drop(opened.expect("the set-up builds"));
        let scopes = scan(&records(&case), RecordKind::Scope);
        let Record::Scope(scope) = scopes[0].record() else {
            panic!("a scope")
        };
        assert!(scope.authority.can_publish(&destination));
        case.finish();
    }
}

mod sv_25_replaced_by_rename_on_a_change_alone {
    use super::*;

    fn health(case: &Case, stops: Stops) -> HealthFile {
        case.layout().make().expect("var/tod is made");
        let region = args::parse(words(&LINE))
            .expect("the deployment's line")
            .region;
        let clock = Arc::new(InMemoryClock::new(Timestamp::from_millis(START + 7)));
        HealthFile::new(&case.layout(), region, clock, stops)
    }

    fn read(case: &Case) -> serde_json::Value {
        let text = fs::read_to_string(case.layout().health).expect("the health file reads");
        let pasted = text.lines().collect::<Vec<_>>().join(" ");
        serde_json::from_str(&pasted).expect("the pasted line parses as JSON")
    }

    fn inode(case: &Case) -> u64 {
        fs::metadata(case.layout().health)
            .expect("the health file")
            .ino()
    }

    #[test]
    fn each_status_is_one_line_with_exactly_the_listed_keys() {
        let case = Case::new("parts-health-keys");
        let mut file = health(&case, no_stops());
        let rows = [
            (Status::Starting, "starting", serde_json::Value::Null),
            (Status::Healthy, "healthy", serde_json::Value::Null),
            (
                Status::Unhealthy(Reason::Spool),
                "unhealthy",
                "spool".into(),
            ),
        ];
        for (status, word, reason) in rows {
            file.write(status).expect("a write");
            let text = fs::read_to_string(case.layout().health).expect("the file reads");
            assert_eq!(text.lines().count(), 1, "{text}");
            let value = read(&case);
            let keys: BTreeSet<&str> = value
                .as_object()
                .expect("an object")
                .keys()
                .map(String::as_str)
                .collect();
            let listed = BTreeSet::from([
                "v",
                "status",
                "reason",
                "at_ms",
                "started_at_ms",
                "pid",
                "mode",
                "region",
            ]);
            assert_eq!(keys, listed);
            assert_eq!(
                (
                    value["v"].clone(),
                    value["status"].clone(),
                    value["reason"].clone()
                ),
                (1.into(), word.into(), reason)
            );
            assert_eq!(
                (value["mode"].as_str(), value["region"].as_str()),
                (Some("shadow"), Some("test-1"))
            );
            assert_eq!(
                (value["at_ms"].clone(), value["started_at_ms"].clone()),
                ((START + 7).into(), (START + 7).into())
            );
            assert_eq!(value["pid"], std::process::id());
            let mode = fs::metadata(case.layout().health)
                .expect("metadata")
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let words = [
            Reason::Stores,
            Reason::Spool,
            Reason::Sink,
            Reason::Connections,
            Reason::Listener,
            Reason::Gate,
        ]
        .map(Reason::word);
        assert_eq!(
            words,
            ["stores", "spool", "sink", "connections", "listener", "gate"]
        );
        case.finish();
    }

    #[test]
    fn a_write_renames_a_new_file_and_a_repeated_status_writes_nothing() {
        let case = Case::new("parts-health-inode");
        let renamed = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&renamed);
        let mut file = health(
            &case,
            Arc::new(move |stop| {
                if let Stop::Written(status) = stop {
                    seen.lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push(status.word());
                }
            }),
        );
        file.write(Status::Starting).expect("a write");
        let starting = inode(&case);
        file.write(Status::Healthy).expect("a write");
        let healthy = inode(&case);
        assert_ne!(starting, healthy, "the write renames a new file");
        file.write(Status::Healthy).expect("a repeated status");
        assert_eq!(inode(&case), healthy, "a repeated status leaves the file");
        file.write(Status::Unhealthy(Reason::Stores))
            .expect("a write");
        assert_ne!(inode(&case), healthy);
        let words = renamed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        assert_eq!(words, ["starting", "healthy", "unhealthy"]);
        assert!(
            !case.layout().health_new.exists(),
            "the temporary name is renamed away"
        );
        case.finish();
    }

    #[test]
    fn a_stale_temporary_file_of_another_mode_leaves_the_file_at_0600() {
        let case = Case::new("parts-health-stale");
        let mut file = health(&case, no_stops());
        fs::write(case.layout().health_new, "a stale line\nand another\n").expect("a stale file");
        fs::set_permissions(case.layout().health_new, fs::Permissions::from_mode(0o644))
            .expect("a mode");
        file.write(Status::Starting)
            .expect("a write over a stale file");
        assert_eq!(read(&case)["status"], "starting");
        let mode = fs::metadata(case.layout().health)
            .expect("metadata")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(names(&listing(&case.layout().tod)), [HEALTH]);
        case.finish();
    }

    #[test]
    fn the_deployments_read_takes_the_file_and_a_file_of_two_lines_fails_the_paste() {
        let case = Case::new("parts-health-read");
        let mut file = health(&case, no_stops());
        file.write(Status::Healthy).expect("a write");
        assert_eq!(read(&case)["status"], "healthy");
        let line = fs::read_to_string(case.layout().health).expect("the file reads");
        let pasted = [line.as_str(), line.as_str()]
            .concat()
            .lines()
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            serde_json::from_str::<serde_json::Value>(&pasted).is_err(),
            "the control fails the paste"
        );
        case.finish();
    }
}
