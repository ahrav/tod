#[path = "service/parent_arms.rs"]
mod parent_arms;

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs::{self, DirBuilder, Permissions};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tod::serve::Stops;
use tod::serve::args::{self, Usage};
use tod::serve::health::{HealthFile, Reason, Status};
use tod::serve::host::{HostFns, XFS};
use tod::serve::layout::Layout;
use tod::serve::setup::{self, Opened};
use tod::serve::stop::Stop;
use tod::stores::Scratch;
use tod_blob_fs::FsBlobStore;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::clock::InMemoryClock;
use tod_core::ports::entropy::{Entropy, InMemoryEntropy};
use tod_core::ports::record_store::{
    Expect, Record, RecordKind, RecordStore, Transaction, Versioned,
};
use tod_core::records::{
    Authority, Budget, CompartmentId, ContentHash, Cost, DestinationId, Key, Position, Scope,
    ScopeId, SourceCursor, SourceId, Timestamp,
};
use tod_store_sqlite::{HostClock, SqliteStore};

const START: u64 = 1_750_000_000_000;
const IDS: u64 = START + 5_000;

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

const SEED: u64 = 7;

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Case {
    scratch: Scratch,
}

impl Case {
    fn new(name: &str) -> Self {
        let root =
            fs::canonicalize(env!("CARGO_TARGET_TMPDIR")).expect("the scratch base resolves");
        let scratch = Scratch::new(&root, &format!("parts-{name}")).expect("a new case directory");
        Self { scratch }
    }

    fn dir(&self) -> &Path {
        self.scratch.path()
    }

    fn layout(&self) -> Layout {
        Layout::new(self.dir()).expect("the case root resolves")
    }

    fn tod(&self) -> PathBuf {
        self.dir().join("var/tod")
    }

    fn data(&self) -> PathBuf {
        self.dir().join("var/tod/data")
    }

    fn entropy(&self) -> InMemoryEntropy {
        InMemoryEntropy::new(SEED)
    }

    fn draws(&self) -> (u128, u128) {
        let entropy = self.entropy();
        (entropy.next_u128(), entropy.next_u128())
    }

    fn staging(&self) -> PathBuf {
        self.tod().join(format!("setup-{:032x}", self.draws().0))
    }

    fn scope(&self) -> ScopeId {
        ScopeId::mint(Timestamp::from_millis(IDS), self.draws().1).expect("an id")
    }

    fn finish(self, files: &[PathBuf], dirs: &[PathBuf]) {
        let compartment = CompartmentId::of(self.scope());
        let parts = [(self.staging(), compartment), (self.data(), compartment)];
        self.finish_parts(&parts, files, dirs);
    }

    fn finish_parts(self, parts: &[(PathBuf, CompartmentId)], files: &[PathBuf], dirs: &[PathBuf]) {
        self.scratch
            .remove(files, dirs)
            .expect("the case's own names are removed");
        for (dir, compartment) in parts {
            remove_parts(&self.scratch, dir, *compartment);
        }
        let tod = self.tod();
        let health = [tod.join("health.json"), tod.join("health.json.new")];
        let dirs = [
            tod.join("client"),
            tod,
            self.dir().join("var"),
            self.dir().to_path_buf(),
        ];
        self.scratch
            .remove(&health, &dirs)
            .expect("the case's directory is removed");
    }
}

fn remove_parts(scratch: &Scratch, dir: &Path, compartment: CompartmentId) {
    let spool = dir.join("spool");
    let mut files = vec![
        dir.join("sink.jsonl"),
        spool.join(tod_intake_spool::LOCK_FILE),
    ];
    for suffix in ["", "-wal", "-shm", "-journal"] {
        files.push(spool.join(format!("{}{suffix}", tod_intake_spool::FILE_NAME)));
    }
    scratch
        .remove(&files, &[spool])
        .expect("the spool and the sink are removed");
    scratch
        .remove_stores(dir, &[compartment])
        .expect("the stores are removed");
}

fn store_clock(at: u64) -> HostClock {
    Arc::new(move || Timestamp::from_millis(at))
}

fn no_stops() -> Stops {
    Arc::new(|_| {})
}

fn fns() -> HostFns {
    HostFns {
        file_system: |_| Some(XFS.to_owned()),
        umask: || Some(0o022),
        file_limit: || Some(u64::MAX),
        sync: fs::File::sync_all,
        pause: |_| {},
        sole: |_| Ok(None),
        advise: |_| Ok(false),
        read_range: |_, _, _| Ok(0),
        leased: |_| Ok(false),
        read_pair: |_| None,
        #[cfg(feature = "host-os")]
        system_millis: tod_host_os::system_millis,
    }
}

fn set_up_at(case: &Case, store: u64, stops: &Stops) -> Result<Opened, Reason> {
    set_up_with(case, store, fns(), stops)
}

fn seeded(seed: u64) -> (u128, u128) {
    let entropy = InMemoryEntropy::new(seed);
    (entropy.next_u128(), entropy.next_u128())
}

fn set_up_seeded(case: &Case, seed: u64, stops: &Stops) -> Result<Opened, Reason> {
    set_up_from(case, START, seed, fns(), stops)
}

fn set_up(case: &Case, stops: &Stops) -> Result<Opened, Reason> {
    set_up_at(case, START, stops)
}

fn set_up_with(case: &Case, store: u64, fns: HostFns, stops: &Stops) -> Result<Opened, Reason> {
    set_up_from(case, store, SEED, fns, stops)
}

fn set_up_from(
    case: &Case,
    store: u64,
    seed: u64,
    fns: HostFns,
    stops: &Stops,
) -> Result<Opened, Reason> {
    let clock = InMemoryClock::new(Timestamp::from_millis(IDS));
    let entropy = InMemoryEntropy::new(seed);
    let publish = BTreeSet::new();
    setup::set_up(
        &case.layout(),
        &store_clock(store),
        &publish,
        (&clock, &entropy),
        stops,
        fns,
    )
}

fn named(case: &Case, fns: HostFns) -> Option<String> {
    named_at(case, fns, &no_stops())
}

fn named_at(case: &Case, fns: HostFns, stops: &Stops) -> Option<String> {
    let clock = InMemoryClock::new(Timestamp::from_millis(IDS));
    let entropy = InMemoryEntropy::new(SEED);
    let ids = (
        &clock as &dyn tod_core::ports::clock::Clock,
        &entropy as &dyn Entropy,
    );
    let publish = BTreeSet::new();
    let layout = case.layout();
    let named = setup::set_up_named(&layout, &store_clock(START), &publish, ids, stops, fns);
    named.err().map(|refusal| refusal.to_string())
}

fn user(case: &Case) -> u32 {
    fs::symlink_metadata(case.dir()).expect("metadata").uid()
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

fn mode(path: &Path) -> u32 {
    fs::symlink_metadata(path).expect("metadata").mode() & 0o7777
}

/// `contents` pairs each descendant's path relative to `dir` with `Some(bytes)` for regular files and `None`
/// for other entries.
fn contents(dir: &Path) -> Vec<(PathBuf, Option<Vec<u8>>)> {
    let mut found = Vec::new();
    for (name, _) in listing(dir) {
        let path = dir.join(&name);
        let kind = fs::symlink_metadata(&path).expect("metadata").file_type();
        let bytes = kind
            .is_file()
            .then(|| fs::read(&path).expect("a file reads"));
        found.push((PathBuf::from(&name), bytes));
        if kind.is_dir() {
            let inner = contents(&path).into_iter();
            found.extend(inner.map(|(below, bytes)| (Path::new(&name).join(below), bytes)));
        }
    }
    found
}

#[path = "service/watch.rs"]
mod watch;

/// `uses` returns the opens, reads, writes and closes of `paths` and of each watched directory's immediate
/// entries while `run` runs.
fn uses<T>(case: &Case, paths: &[PathBuf], run: impl FnOnce() -> T) -> (T, Vec<watch::Event>) {
    watch::during(&case.dir().join("watch-end"), paths, watch::USES, run)
}

fn identity(path: &Path) -> (u64, u64) {
    let found = fs::symlink_metadata(path).expect("metadata");
    (found.dev(), found.ino())
}

fn make_tod(case: &Case) -> PathBuf {
    let tod = case.tod();
    fs::create_dir_all(tod.join("client")).expect("var/tod and its client's home are made");
    for dir in [case.dir().join("var"), tod.clone(), tod.join("client")] {
        fs::set_permissions(&dir, Permissions::from_mode(0o700)).expect("a mode");
    }
    tod
}

fn leftovers(case: &Case, dirs: usize, files: usize) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let tod = make_tod(case);
    let made: Vec<PathBuf> = (0..dirs)
        .map(|at| tod.join(format!("setup-{at:032x}")))
        .collect();
    for dir in &made {
        fs::create_dir(dir).expect("a leftover directory");
    }
    let planted: Vec<PathBuf> = (0..files)
        .map(|at| tod.join(format!("stray-{at}")))
        .collect();
    for file in &planted {
        fs::write(file, "x").expect("a leftover file");
    }
    (planted, made)
}

fn report() -> (tod_core::records::Operation, Vec<u8>) {
    use tod_core::records::{EffectKind, Operation, OperationId, OperationState, Serves, TaskId};
    let at = Timestamp::from_millis(START);
    let scope = ScopeId::mint(at, 1).expect("an id");
    let compartment = CompartmentId::of(scope);
    let task = TaskId::mint(at, 2).expect("an id");
    let kind = EffectKind::new("report").expect("a label");
    let to = DestinationId::new("private").expect("a name");
    let id = OperationId::derive(compartment, task, Serves::Goal, &kind, &to);
    let payload = b"a report".to_vec();
    let hash = ContentHash::of(&payload);
    let mut operation = Operation::new(id, task, hash, to, scope, compartment, at);
    operation.state = OperationState::Dispatched;
    (operation, payload)
}

fn records(case: &Case) -> SqliteStore {
    SqliteStore::open(&case.data().join("records"), store_clock(START))
        .expect("the record store opens")
}

fn scan(records: &dyn RecordStore, kind: RecordKind) -> Vec<Versioned> {
    records.scan(kind).expect("a scan")
}

mod sv_02_args_refused_line {
    use std::os::unix::ffi::OsStringExt;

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

    fn without(option: &str) -> Vec<String> {
        let at = REQUIRED
            .iter()
            .position(|word| *word == option)
            .expect("an option");
        let kept = REQUIRED
            .iter()
            .enumerate()
            .filter(|(index, _)| *index != at && *index != at + 1);
        kept.map(|(_, word)| (*word).to_owned()).collect()
    }

    pub fn refused_lines() -> Vec<Vec<String>> {
        let long = "r".repeat(33);
        let owned = |line: &[&str]| line.iter().map(|word| (*word).to_owned()).collect();
        let mut lines: Vec<Vec<String>> = vec![
            Vec::new(),
            owned(&["--mode"]),
            owned(&["--mode", "shadow"]),
            owned(&[&["serve"], &REQUIRED[..]].concat()),
            owned(&["--mode=shadow"]),
        ];
        lines.extend(["--mode", "--port", "--destination", "--region"].map(without));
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
        let joined = [
            "--mode",
            "shadow",
            "--port=1",
            "--destination",
            "private",
            "--region",
            "r",
        ];
        lines.push(owned(&joined));
        for (option, value) in [
            ("--mode", "shadow"),
            ("--destination", "private"),
            ("--region", "r"),
        ] {
            let mut line = without(option);
            line.push(format!("{option}={value}"));
            lines.push(line);
        }
        for extra in [
            &["--bind=127.0.0.1"][..],
            &["--secret=name"],
            &["--bind", "8.8.8.8"],
            &["--bind", "0.0.0.0"],
            &["--bind", "::1"],
            &["--bind", "169.254.0.1"],
            &["--bind", "localhost"],
            &["--bind", "127.0.0.1", "--bind", "127.0.0.1"],
            &["--mode", "shadow"],
            &["--destination", "private"],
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
    fn a_word_that_is_not_utf_8_is_usage() {
        let bad = || OsString::from_vec(vec![b's', 0xff]);
        let mut value = words(&LINE);
        value.extend([OsString::from("--secret"), bad()]);
        let mut option = words(&LINE);
        option.extend([bad(), OsString::from("x")]);
        for line in [value, option] {
            assert_eq!(args::parse(line.clone()).err(), Some(Usage), "{line:?}");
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
    fn the_usage_value_prints_the_usage_line_of_serve() {
        let line = "usage: tod serve --mode shadow [--bind ADDRESS] --port PORT --destination private --region REGION [--secret NAME]";
        assert_eq!((Usage.to_string().as_str(), args::USAGE), (line, line));
    }

    #[test]
    fn the_deployment_line_parses_with_a_secret_named_empty_and_absent() {
        let line = || LINE.iter().map(|word| (*word).to_owned());
        let named = line().chain(["--secret".to_owned(), "name".to_owned()]);
        let empty = line().chain(["--secret".to_owned(), String::new()]);
        for words in [line().collect::<Vec<_>>(), named.collect(), empty.collect()] {
            let parsed = args::parse(words.iter().map(OsString::from));
            let parsed = parsed.unwrap_or_else(|_| panic!("{words:?} parses"));
            let name = parsed.secret().map(args::Reference::name);
            assert_eq!(name, words.get(LINE.len() + 1).map(String::as_str));
            assert_eq!((parsed.port(), parsed.region().as_str()), (0, "test-1"));
        }
    }

    #[test]
    fn the_options_stand_in_any_order_and_the_bind_defaults_to_loopback() {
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
        assert_eq!(parsed.bind(), std::net::Ipv4Addr::LOCALHOST);
        assert_eq!((parsed.port(), parsed.region().as_str()), (8, "r"));
        let admitted = [
            std::net::Ipv4Addr::new(10, 0, 0, 1),
            std::net::Ipv4Addr::new(172, 16, 0, 1),
            std::net::Ipv4Addr::new(192, 168, 1, 1),
            std::net::Ipv4Addr::new(127, 0, 0, 2),
        ];
        for bind in admitted.map(|address| address.to_string()) {
            let line = [&reordered[..], &["--bind", bind.as_str()]].concat();
            let parsed = args::parse(words(&line)).expect("a private bind");
            assert_eq!(parsed.bind().to_string(), bind);
        }
    }

    #[test]
    fn the_widest_port_and_region_parse() {
        let widest = [
            "--mode",
            "shadow",
            "--port",
            "65535",
            "--destination",
            "private",
            "--region",
        ];
        let region = format!("9{}", "-a".repeat(15)) + "b";
        assert_eq!(region.len(), 32);
        let line = [&widest[..], &[region.as_str()]].concat();
        let parsed = args::parse(words(&line)).expect("the widest values parse");
        assert_eq!(
            (parsed.port(), parsed.region().as_str()),
            (65_535, region.as_str())
        );
    }

    /// `outside_tests` strips each `#[cfg(test)]` item: a braced item through its matching brace, and a
    /// brace-less item through its line that ends in a semicolon.
    fn outside_tests(text: &str) -> String {
        let mut kept = String::new();
        let mut lines = text
            .lines()
            .map(|line| line.split("//").next().unwrap_or_default());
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
                let end = inner.trim_end();
                if (opened && depth <= 0) || (!opened && (end.ends_with(';') || end.ends_with(',')))
                {
                    break;
                }
            }
        }
        kept
    }

    const READERS: [&str; 4] = ["var", "var_os", "vars", "vars_os"];

    fn joined(text: &str) -> String {
        let parts: Vec<&str> = text.split("::").map(str::trim).collect();
        parts.join("::")
    }

    /// `spared` requires at least one word-boundary match for `alias::`. Every match must have a nonempty name
    /// outside `READERS` immediately after `::`.
    fn spared(text: &str, alias: &str) -> bool {
        let through = format!("{alias}::");
        let word = |c: char| c.is_alphanumeric() || c == '_';
        let mut paths = text
            .match_indices(&through)
            .filter(|(at, _)| !text[..*at].ends_with(word))
            .map(|(at, _)| text[at + through.len()..].split(|c| !word(c)).next())
            .peekable();
        paths.peek().is_some()
            && paths
                .all(|name| name.is_some_and(|name| !name.is_empty() && !READERS.contains(&name)))
    }

    /// `reads` reports each normalized line containing `env::var` once. It also reports `use` statements with a
    /// `READERS` name or `*` after the `env` token, and `use` statements that alias `env` unless the statement
    /// starts its line and `spared` holds for the alias.
    fn reads(text: &str) -> Vec<String> {
        let kept = joined(&outside_tests(text)).replace("r#", "");
        let mut found: Vec<String> = kept
            .lines()
            .filter(|line| line.contains("env::var"))
            .map(str::to_owned)
            .collect();
        for (at, _) in kept.match_indices("use ") {
            let joined = kept[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_');
            let statement = kept[at..].split(';').next().unwrap_or_default();
            if joined || !statement.contains("env") || statement.contains("env::var") {
                continue;
            }
            let tokens: Vec<&str> = statement
                .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '*'))
                .filter(|token| !token.is_empty())
                .collect();
            let env = tokens.iter().position(|token| *token == "env");
            let after = env.map_or(&[][..], |at| &tokens[at + 1..]);
            let named = after
                .iter()
                .any(|token| READERS.contains(token) || *token == "*");
            let own = after.windows(3).find(|trio| trio[..2] == ["self", "as"]);
            let alias = after.windows(2).any(|pair| pair == ["self", "as"]);
            let alias = alias || after.first() == Some(&"as");
            let name = own.map(|trio| trio[2]).or(match after {
                ["as", name, ..] => Some(*name),
                _ => None,
            });
            let before = kept[..at].rsplit('\n').next().unwrap_or_default();
            let passed = before.trim().is_empty() && name.is_some_and(|name| spared(&kept, name));
            if named || (alias && !passed) {
                found.push(statement.trim().to_owned());
            }
        }
        found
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
    const READS: [(&str, &str); 18] = [
        ("src/main.rs", "load::parent(std::env::var_os(\"TMPDIR\"))"),
        ("src/main.rs", "std::env::var_os(\"TOD_FRONT_FOR\")"),
        ("src/main.rs", "std::env::var_os(\"TOD_FRONT\")"),
        ("src/main.rs", "std::env::var_os(\"TOD_FRONT_REGION\")"),
        (
            "src/main.rs",
            "std::env::var_os(\"TOD_SESSION_TEST_NO_UNIT\")",
        ),
        ("src/main.rs", "std::env::var_os(\"TOD_TLS_KEY\")"),
        ("src/main.rs", "std::env::var_os(\"TOD_TLS_CERT\")"),
        ("src/main.rs", "std::env::var_os(\"TOD_FRONT_CERT\")"),
        ("src/main.rs", "std::env::var_os(\"TOD_AGENT\")"),
        ("src/main.rs", "std::env::var_os(\"TOD_AGENT_ENV\")"),
        ("src/main.rs", "std::env::var_os(\"TOD_UNIT_WRAP\")"),
        ("src/main.rs", "std::env::var_os(\"TOD_MODEL\")"),
        ("src/main.rs", "std::env::var_os(\"TOD_SPEND_CAP\")"),
        ("src/main.rs", "std::env::var_os(\"TOD_MODEL_REGIONS\")"),
        ("src/main.rs", "std::env::var_os(\"TOD_REGION_UNITS\")"),
        ("src/main.rs", "std::env::var_os(\"TOD_PRICE_IN\")"),
        ("src/main.rs", "std::env::var_os(\"TOD_PRICE_OUT\")"),
        ("src/main.rs", "std::env::var_os(\"TOD_PROJECTS\")"),
    ];

    fn two_arms(text: &str) -> bool {
        crate::parent_arms::two_arms(&outside_tests(text))
    }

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
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
        sources(&manifest.join("src"), &mut found);
        sources(&manifest.join("../tod-reference-reader/src"), &mut found);
        assert!(
            found
                .iter()
                .any(|(path, _)| path.ends_with("serve/args.rs"))
        );
        let reader = "tod-reference-reader/src/lib.rs";
        assert!(
            found.iter().any(|(path, _)| path.ends_with(reader)),
            "the reader's sources stand in the scan"
        );
        let (reads, counts) = judged(&found);
        assert_eq!(reads, Vec::<String>::new());
        assert_eq!(
            counts,
            [1; READS.len()],
            "each read of the list stands once in its file"
        );
        let read = READS[0].1;
        let at = |file: &str| format!("{}/{file}", env!("CARGO_MANIFEST_DIR"));
        let main = found.iter().find(|(path, _)| *path == at("src/main.rs"));
        let main = &main.expect("src/main.rs is read").1;
        assert!(
            two_arms(main),
            "parent() serves the load and drill arms alone"
        );
        let third = format!("{main}\nfn other() {{\n    let _ = status(&parent());\n}}\n");
        assert!(!two_arms(&third), "a third caller of parent() is refused");
        let swapped = main.replace("drill::world::run(", "operator::run(");
        crate::parent_arms::check_relocations(main, two_arms);
        assert!(
            !two_arms(&swapped),
            "a caller outside the drill arm is refused"
        );
        let reflowed = main.replace(
            "&parent(), Recovery",
            "&parent(),\n                Recovery",
        );
        assert!(
            two_arms(&reflowed),
            "a reflowed call still stands in its arm"
        );
        let entry = "fn main() -> ExitCode {";
        let refused = [
            main.replace(entry, &format!("{entry}\n    let early = parent();")),
            format!("{main}\nfn other() {{\n    let _ = parent;\n}}\n"),
            main.replace("&parent());", "&parent()).max(parent());"),
        ];
        for planted in &refused {
            assert_ne!(planted, main);
            assert!(!two_arms(planted), "{planted}");
        }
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
        assert_eq!(
            counts,
            [2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            "a second read in its file counts"
        );
        let planted = "fn f() {}\n#[cfg(test)]\nmod tests {\n    fn g() { std::env::var(\"X\"); }\n}\nfn h() { std::env::var_os(\"Y\"); }\n";
        let kept = outside_tests(planted);
        assert!(!kept.contains("\"X\"") && kept.contains("\"Y\""), "{kept}");
        let planted = format!("{}/../{reader}", env!("CARGO_MANIFEST_DIR"));
        let planted = [(
            planted,
            "fn f() { std::env::r#var_os(\"A\"); }\n".to_owned(),
        )];
        let mut all = Vec::new();
        for (path, text) in found.iter().chain(&planted) {
            let permitted: Vec<&str> = READS
                .iter()
                .filter(|(file, _)| *path == format!("{}/{file}", env!("CARGO_MANIFEST_DIR")))
                .map(|(_, read)| *read)
                .collect();
            let unlisted = |read: &String| {
                let rest = permitted
                    .iter()
                    .fold(read.clone(), |rest, read| rest.replace(read, ""));
                self::reads(&rest).len() == 1
            };
            all.extend(
                self::reads(text)
                    .into_iter()
                    .filter(unlisted)
                    .map(|read| format!("{path}: {read}")),
            );
        }
        let planted = all
            .pop()
            .expect("the control: the read planted in the reader's path");
        assert!(planted.contains(reader), "{planted}");
        assert_eq!(all, Vec::<String>::new());
        let planted = "fn f() {}\n#[cfg(test)]\nmod tests {\n    fn g() { std::env::var(\"X\"); }\n}\nfn h() { std::env::var_os(\"Y\"); }\n";
        let kept = outside_tests(planted);
        assert!(!kept.contains("\"X\"") && kept.contains("\"Y\""), "{kept}");
    }

    #[test]
    fn the_guard_reports_each_form_of_a_read_and_passes_the_rest() {
        let reported = [
            "fn f() { std::env::var(\"A\"); }",
            "fn f() { std::env::r#var_os(\"A\"); }",
            "use std::env::{args_os, var_os};",
            "use std::env::var as get;",
            "use std::env as host;",
            "use std::{env as host};",
            "use std::env::*;",
            "#[cfg(test)]\nmod tests;\nfn h() { std::env::var_os(\"Y\"); }",
            "#[cfg(test)]\nuse std::env::var;\nfn h() { std::env::vars(); }",
            "//! A module.\nuse std::env::{args_os, vars_os};",
            "#[allow(unused)]\nuse std::env::{vars_os};",
            "fn f() {}\nuse std::env::{var};",
            "fn f() { use std::env::{var as get}; get(\"A\"); }",
            "pub(crate) use std::env::{vars};",
            "use std::env::{self as host};",
            "#[cfg(test)]\nmod tests; // the cases\nfn h() { std::env::var_os(\"Y\"); }",
            "struct S {\n    #[cfg(test)]\n    field: u8,\n    other: u8,\n}\nfn h() { std::env::vars(); }",
            "fn f() { std::env :: var_os(\"A\"); }",
            "fn f() {\n    std::env::\n        var(\"A\");\n}",
            "use std :: env :: {vars};",
            "use std::env as host;\nfn f() { host::var_os(\"A\"); }",
            "use std::env as host;\nfn f() { host::args_os(); host :: var(\"A\"); }",
            "use std::env::{self as host};\nuse host::{var};",
            "pub use std::env as host;\nfn f() { host::args_os(); }",
            "fn f() {}\n#[cfg(test)]\nmod tests {\n    fn g() { std::env::var(\"X\"); }\n}\nfn h() { std::env::var_os(\"Y\"); }\n",
        ];
        for text in reported {
            assert_eq!(reads(text).len(), 1, "{text}");
        }
        let passed = [
            "fn f() { std::env::args_os(); }",
            "use std::env;\nfn f() { env::args_os(); }",
            "use std::env::args_os;",
            "use std::env::{args_os as arguments};",
            "fn reuse() {}\nfn f() { reuse(); }",
            "const X: &str = env!(\"CARGO_PKG_NAME\");",
            "fn f() {}\n#[cfg(test)]\nmod tests {\n    fn g() { std::env::var(\"X\"); }\n}\n",
            "use std::env as host;\nfn f() { host::args_os(); }",
            "use std::env::{self as host};\nfn f() { host::args_os(); ghost::var(\"A\"); }",
        ];
        for text in passed {
            assert_eq!(reads(text), Vec::<String>::new(), "{text}");
        }
    }
}

mod sv_05_setup_acts_by_what_it_finds {
    use super::*;
    use std::{cell::RefCell, time::Duration};

    #[test]
    fn no_data_builds_data_with_its_four_parts() {
        let case = Case::new("setup-none");
        drop(set_up(&case, &no_stops()).expect("the set-up builds"));
        assert_eq!(names(&listing(&case.tod())), ["data"]);
        assert_eq!(
            names(&listing(&case.data())),
            ["blobs", "records", "sink.jsonl", "spool"]
        );
        let dirs = [case.dir().join("var"), case.tod(), case.data()];
        assert_eq!(dirs.map(|dir| mode(&dir)), [0o700; 3]);
        let sink = fs::symlink_metadata(case.data().join("sink.jsonl")).expect("the sink");
        assert!(sink.is_file() && sink.len() == 0, "{sink:?}");
        assert_eq!(sink.mode() & 0o7777, 0o600);
        case.finish(&[], &[]);
    }

    const MASKED: &str = "serve-parts-umask-child";

    #[test]
    fn each_directory_and_file_is_owner_only_whatever_the_umask() {
        const CASE: &str = "sv_05_setup_acts_by_what_it_finds::each_directory_and_file_is_owner_only_whatever_the_umask";
        if std::env::args().any(|arg| arg == MASKED) {
            for relative in [false, true] {
                let case = Case::new("setup-umask");
                let layout = if relative {
                    std::env::set_current_dir(case.dir()).expect("the case directory");
                    let layout = Layout::new(Path::new(".")).expect("the case root resolves");
                    std::env::set_current_dir(case.dir().parent().unwrap()).expect("the parent");
                    assert_eq!(layout.tod(), case.tod());
                    layout
                } else {
                    case.layout()
                };
                let clock = InMemoryClock::new(Timestamp::from_millis(IDS));
                let (store, entropy) = (store_clock(START), case.entropy());
                let ids: (&dyn tod_core::ports::clock::Clock, &dyn Entropy) = (&clock, &entropy);
                for _ in 0..2 {
                    let opened =
                        setup::set_up(&layout, &store, &BTreeSet::new(), ids, &no_stops(), fns());
                    drop(opened.expect("the set-up builds, then opens"));
                }
                let region = args::parse(words(&LINE))
                    .expect("the line")
                    .region()
                    .clone();
                let clock = Arc::new(InMemoryClock::new(Timestamp::from_millis(START)));
                let mut health = HealthFile::new(&layout, region, clock, no_stops());
                health.write(Status::Starting).expect("a write");
                health.write(Status::Healthy).expect("a write");
                let paths = [
                    case.dir().join("var"),
                    case.tod(),
                    case.data(),
                    case.data().join("sink.jsonl"),
                    case.tod().join("health.json"),
                ];
                let modes = paths.map(|path| format!("{:o}", mode(&path)));
                println!("{MASKED} {relative} {}", modes.join(" "));
                case.finish(&[], &[]);
            }
            return;
        }
        for mask in [0o022, 0o277, 0o477] {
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
            for relative in [false, true] {
                let line = format!("{MASKED} {relative} 700 700 700 600 600\n");
                assert!(out.contains(&line), "{mask:o}: {out}");
            }
        }
    }

    #[test]
    fn leftovers_stay_and_a_build_beside_seven_of_them_and_both_health_names_opens() {
        for (count, strays, health) in [(1, 0, false), (7, 0, true)] {
            let case = Case::new("setup-seven");
            let (files, dirs) = leftovers(&case, count, strays);
            let cut = |listing: Vec<(String, u64)>| -> Vec<(String, u64)> {
                let cut = listing.into_iter();
                cut.filter(|(name, _)| name.starts_with("setup-") && name.len() == 38)
                    .collect()
            };
            let left = cut(listing(&case.tod()));
            assert_eq!(left.len(), count, "{left:?}");
            if health {
                fs::write(case.tod().join("health.json"), "{}\n").expect("a health file");
            }
            fs::write(case.tod().join("health.json.new"), "a stale line\n").expect("a stale file");
            let before = listing(&case.tod());
            let stood = contents(&case.tod());
            let planted = [&files[..], &dirs[..]].concat();
            let (built, used) = uses(&case, &planted, || set_up(&case, &no_stops()));
            drop(built.expect("the set-up builds"));
            assert_eq!(used, Vec::new(), "the set-up opens no leftover");
            let after = listing(&case.tod());
            let kept: Vec<_> = after
                .iter()
                .filter(|(name, _)| name != "data")
                .cloned()
                .collect();
            assert_eq!(kept, before, "each entry keeps its inode");
            assert_eq!(after.len(), before.len() + 1, "{after:?}");
            assert_eq!(cut(after.clone()), left, "each leftover keeps its inode");
            let others = strays + usize::from(health);
            assert_eq!(after.len(), count + 3 + others, "{after:?}");
            let beside: Vec<_> = contents(&case.tod())
                .into_iter()
                .filter(|(path, _)| !path.starts_with("data"))
                .collect();
            assert_eq!(beside, stood, "each entry beside data keeps its bytes");
            case.finish(&files, &dirs);
        }
    }

    #[test]
    fn eight_or_nine_leftovers_build_nothing_and_answer_stores() {
        for (dirs, files) in [(8, 0), (9, 0)] {
            let case = Case::new("setup-eight");
            let (planted, made) = leftovers(&case, dirs, files);
            fs::write(case.tod().join("health.json"), "{}\n").expect("a health file");
            let before = listing(&case.tod());
            let stood = contents(&case.tod());
            let left = [&planted[..], &made[..]].concat();
            let (refused, used) = uses(&case, &left, || set_up(&case, &no_stops()).err());
            assert_eq!(refused, Some(Reason::Stores));
            assert_eq!(used, Vec::new(), "the refusal opens no leftover");
            assert_eq!(listing(&case.tod()), before, "no data and no new leftover");
            assert_eq!(contents(&case.tod()), stood, "each entry keeps its bytes");
            case.finish(&planted, &made);
        }
    }

    #[test]
    fn a_root_under_restore_is_refused_ahead_of_the_lease_and_of_the_build() {
        let case = Case::new("setup-restoring-built");
        drop(set_up(&case, &no_stops()).expect("the set-up builds"));
        let (mark, data, built) = (
            case.tod().join("restoring"),
            case.data(),
            listing(&case.tod()),
        );
        symlink(case.dir().join("absent"), &mark).expect("the mark as a link to no target");
        let text = format!(
            "stores: {}: the mark of a root under restore",
            mark.display()
        );
        let parts = ["records", "blobs", "spool"].map(|part| data.join(part));
        let watched = [&[data.clone()][..], &parts[..]].concat();
        let before = listing(&case.tod());
        let (refused, used) = uses(&case, &watched, || named(&case, fns()));
        assert_eq!(refused, Some(text), "a built root");
        assert_eq!(
            used,
            Vec::new(),
            "no open of data or of a store, the lease's look among them"
        );
        assert_eq!(listing(&case.tod()), before, "a built root");
        fs::remove_file(&mark).expect("the mark is removed");
        drop(set_up(&case, &no_stops()).expect("the built root opens in place"));
        assert_eq!(listing(&case.tod()), built, "data keeps its inode");
        case.finish(&[], &[]);

        let case = Case::new("setup-restoring-none");
        let mark = make_tod(&case).join("restoring");
        fs::create_dir(&mark).expect("the mark as a directory");
        let text = format!(
            "stores: {}: the mark of a root under restore",
            mark.display()
        );
        let before = listing(&case.tod());
        assert_eq!(named(&case, fns()), Some(text), "a root with no data");
        assert_eq!(listing(&case.tod()), before, "no staging directory is made");
        fs::remove_dir(&mark).expect("the mark is removed");
        drop(set_up(&case, &no_stops()).expect("the set-up builds"));
        assert_eq!(names(&listing(&case.tod())), ["client", "data"]);
        case.finish(&[], &[]);
    }

    #[test]
    fn a_start_beside_an_entry_that_no_start_makes_builds_nothing_and_names_it() {
        let rows: [(&[&str], &[&str], usize, &str); 6] = [
            (&["data.old"], &[], 0, "data.old"),
            (&["data.new"], &[], 0, "data.new"),
            (&["data.old", "data.new"], &[], 0, "data.new"),
            (&["data.new", "data.old"], &[], 0, "data.new"),
            (&[], &["copy"], 0, "copy"),
            (&["setup-cut-0"], &[], 7, "setup-cut-0"),
        ];
        for (dirs, files, staged, first) in rows {
            let case = Case::new("setup-foreign");
            let (_, mut made) = leftovers(&case, staged, 0);
            let tod = case.tod();
            for dir in dirs {
                fs::create_dir(tod.join(dir)).expect("a directory that no start makes");
                made.push(tod.join(dir));
            }
            let planted: Vec<PathBuf> = files.iter().map(|file| tod.join(file)).collect();
            for file in &planted {
                fs::write(file, "a copy\n").expect("a file that no start makes");
            }
            let at = tod.join(first);
            let text = format!(
                "stores: {}: an entry that no start makes, beside an absent data",
                at.display()
            );
            let (before, stood) = (listing(&tod), contents(&tod));
            let left = [&planted[..], &made[..]].concat();
            let (refused, used) = uses(&case, &left, || named(&case, fns()));
            assert_eq!(refused, Some(text), "{dirs:?} {files:?} {staged}");
            assert_eq!(used, Vec::new(), "the refusal opens no planted entry");
            assert_eq!(listing(&tod), before, "no data and no staging directory");
            assert_eq!(contents(&tod), stood, "each entry keeps its bytes");
            case.finish(&planted, &made);
        }
    }

    #[test]
    fn entries_that_no_start_makes_beside_a_standing_data_leave_its_open_in_place() {
        let case = Case::new("setup-foreign-standing");
        drop(set_up(&case, &no_stops()).expect("the set-up builds"));
        let tod = case.tod();
        let (old, copy) = (tod.join("data.old"), tod.join("copy"));
        fs::create_dir(&old).expect("a directory that no start makes");
        fs::write(&copy, "a copy\n").expect("a file that no start makes");
        let before = listing(&tod);
        assert_eq!(named(&case, fns()), None, "a standing data opens");
        assert_eq!(listing(&tod), before, "data keeps its inode");
        case.finish(&[copy], &[old]);
    }

    #[test]
    fn an_entry_that_no_start_makes_is_named_behind_the_file_system_s_check() {
        let case = Case::new("setup-foreign-off-xfs");
        let copy = make_tod(&case).join("copy");
        fs::write(&copy, "a copy\n").expect("a file that no start makes");
        let off = HostFns {
            file_system: |_| Some("tmpfs".to_owned()),
            ..fns()
        };
        let tod = case.tod();
        let line = format!("stores: {}: file system tmpfs", tod.display());
        assert_eq!(named(&case, off), Some(line), "var/tod off XFS");
        let found = "an entry that no start makes, beside an absent data";
        let line = format!("stores: {}: {found}", copy.display());
        assert_eq!(named(&case, fns()), Some(line), "var/tod on XFS");
        case.finish(&[copy], &[]);
    }

    #[test]
    fn a_standing_data_opens_in_place_with_its_sink_bytes_and_leftovers_beside_it_are_not_counted()
    {
        use tod_core::ports::destination::Destination;
        let case = Case::new("setup-standing");
        let (operation, payload) = report();
        let opened = set_up(&case, &no_stops()).expect("the set-up builds");
        let receipt = opened
            .sink
            .deliver(&operation, &payload)
            .expect("a delivery");
        drop(opened);
        let sink = case.data().join("sink.jsonl");
        let (bytes, data) = (fs::read(&sink).expect("the sink"), listing(&case.data()));
        assert_eq!(
            bytes.iter().filter(|byte| **byte == b'\n').count(),
            1,
            "one line"
        );
        let (files, dirs) = leftovers(&case, 8, 0);
        let before = listing(&case.tod());
        let (opened, used) = uses(&case, &dirs, || set_up(&case, &no_stops()));
        let opened = opened.expect("a standing data opens");
        assert_eq!(used, Vec::new(), "the open opens no leftover");
        let found = opened.sink.lookup(&operation).expect("a lookup");
        assert_eq!(
            found,
            Some(receipt),
            "the reopened sink holds the first receipt"
        );
        drop(opened);
        assert_eq!(
            listing(&case.data()),
            data,
            "data's entries keep their inodes"
        );
        assert_eq!(listing(&case.tod()), before, "data keeps its inode");
        assert_eq!(
            fs::read(&sink).expect("the sink"),
            bytes,
            "the sink keeps its bytes"
        );
        case.finish(&files, &dirs);
    }

    #[test]
    fn a_data_with_a_part_moved_away_is_refused_with_its_reason_and_never_rebuilt() {
        let parts = [
            ("spool", Reason::Spool),
            ("sink.jsonl", Reason::Sink),
            ("records", Reason::Stores),
            ("blobs", Reason::Stores),
        ];
        for (part, reason) in parts {
            let case = Case::new("setup-part");
            drop(set_up(&case, &no_stops()).expect("the set-up builds"));
            let (at, away) = (case.data().join(part), case.dir().join(part));
            fs::rename(&at, &away).expect("the part moves away");
            let before = listing(&case.data());
            assert_eq!(set_up(&case, &no_stops()).err(), Some(reason), "{part}");
            assert_eq!(listing(&case.data()), before, "{part}: data is not rebuilt");
            assert_eq!(names(&listing(&case.tod())), ["data"]);
            fs::rename(&away, &at).expect("the part moves back");
            case.finish(&[], &[]);
        }
    }

    #[test]
    fn a_data_that_is_a_file_or_a_dangling_link_is_refused_and_never_rebuilt() {
        for link in [false, true] {
            let case = Case::new("setup-data-file");
            make_tod(&case);
            if link {
                symlink(case.dir().join("absent"), case.data()).expect("a link at data");
            } else {
                fs::write(case.data(), "x").expect("a file at data");
            }
            let before = listing(&case.tod());
            assert_eq!(
                set_up(&case, &no_stops()).err(),
                Some(Reason::Stores),
                "{link}"
            );
            assert_eq!(listing(&case.tod()), before, "{link}: nothing is built");
            let data = case.data();
            case.finish(&[data], &[]);
        }
    }

    fn linked_data() -> (Case, PathBuf) {
        let case = Case::new("setup-data-link");
        make_tod(&case);
        let target = case.dir().join("target");
        fs::create_dir(&target).expect("a directory outside var/tod");
        symlink(&target, case.data()).expect("a link at data");
        (case, target)
    }

    #[test]
    fn a_data_that_links_to_a_directory_is_refused_with_the_listing_unchanged() {
        let (case, target) = linked_data();
        let listed = listing(&case.tod());
        let refused = set_up(&case, &no_stops()).err();
        assert_eq!(refused, Some(Reason::Stores));
        assert_eq!(
            listing(&case.tod()),
            listed,
            "the set-up builds nothing beside the link"
        );
        let data = case.data();
        case.finish(&[data], &[target]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_data_that_links_to_a_directory_is_refused_and_its_target_never_opens() {
        let (case, target) = linked_data();
        let (tod, end) = ([case.tod()], case.dir().join("watch-end"));
        let ((refused, used), named) = watch::during(&end, &tod, watch::NAMES, || {
            uses(&case, std::slice::from_ref(&target), || {
                set_up(&case, &no_stops()).err()
            })
        });
        assert_eq!(refused, Some(Reason::Stores));
        assert_eq!(
            named,
            Vec::new(),
            "the set-up makes and removes no entry of var/tod"
        );
        assert_eq!(
            used,
            Vec::new(),
            "the set-up leaves the link's target unopened"
        );
        let data = case.data();
        case.finish(&[data], &[target]);
    }

    #[test]
    fn a_sink_that_is_a_link_has_a_second_name_or_another_mode_is_refused() {
        let case = Case::new("setup-sink");
        drop(set_up(&case, &no_stops()).expect("the set-up builds"));
        let sink = case.data().join("sink.jsonl");
        let (outside, second) = (
            case.dir().join("outside.jsonl"),
            case.dir().join("second.jsonl"),
        );
        fs::write(&outside, "outside\n").expect("a file outside data");
        fs::set_permissions(&outside, Permissions::from_mode(0o600)).expect("a mode");
        let aside = case.dir().join("aside.jsonl");
        fs::rename(&sink, &aside).expect("the sink moves aside");
        symlink(&outside, &sink).expect("a link at the sink");
        assert_eq!(
            set_up(&case, &no_stops()).err(),
            Some(Reason::Sink),
            "a link"
        );
        assert_eq!(fs::read(&outside).expect("the outside file"), b"outside\n");
        assert_eq!(mode(&outside), 0o600);
        fs::remove_file(&sink).expect("the link is removed");
        fs::rename(&aside, &sink).expect("the sink moves back");
        fs::hard_link(&sink, &second).expect("a second name");
        assert_eq!(
            set_up(&case, &no_stops()).err(),
            Some(Reason::Sink),
            "a second name"
        );
        fs::remove_file(&second).expect("the second name is removed");
        fs::set_permissions(&sink, Permissions::from_mode(0o644)).expect("a mode");
        assert_eq!(
            set_up(&case, &no_stops()).err(),
            Some(Reason::Sink),
            "mode 0644"
        );
        fs::set_permissions(&sink, Permissions::from_mode(0o600)).expect("a mode");
        drop(set_up(&case, &no_stops()).expect("the sink opens again"));
        case.finish(&[outside], &[]);
    }

    type Main = (&'static str, &'static str, Reason);
    const RECORDS_MAIN: Main = ("records", tod_store_sqlite::FILE_NAME, Reason::Stores);

    #[test]
    fn each_refused_part_is_named_with_what_stands_there() {
        let case = Case::new("setup-parts-named");
        drop(set_up(&case, &no_stops()).expect("the set-up builds"));
        let (data, uid) = (case.data(), user(&case));
        let (records, spool) = (data.join("records"), data.join("spool"));
        let parts = [
            ("stores", data.clone(), true),
            ("stores", records.clone(), true),
            ("stores", records.join(tod_store_sqlite::FILE_NAME), false),
            ("stores", data.join("blobs"), true),
            ("spool", spool.clone(), true),
            ("spool", spool.join(tod_intake_spool::FILE_NAME), false),
            ("sink", data.join("sink.jsonl"), false),
        ];
        for (word, part, dir) in &parts {
            let at = part.display();
            let (opened, kept, kind, names) = match dir {
                true => (0o750, 0o700, "a directory", ""),
                false => (0o640, 0o600, "a file", ", 1 name"),
            };
            fs::set_permissions(part, Permissions::from_mode(opened)).expect("a mode");
            let line = format!("{word}: {at}: {kind}, mode {opened:04o}, user {uid}{names}");
            assert_eq!(named(&case, fns()), Some(line), "a group bit");
            fs::set_permissions(part, Permissions::from_mode(kept)).expect("a mode");
            if !dir {
                let second = case.dir().join("second");
                fs::hard_link(part, &second).expect("a second name outside var/tod");
                let line = format!("{word}: {at}: a file, mode 0600, user {uid}, 2 names");
                assert_eq!(named(&case, fns()), Some(line), "a second name");
                fs::remove_file(&second).expect("the second name is removed");
            }
            if *part != data {
                let away = case.dir().join("part-away");
                fs::rename(part, &away).expect("the part moves away");
                symlink(&away, part).expect("a link at the part");
                let line = format!("{word}: {at}: a link");
                assert_eq!(named(&case, fns()), Some(line), "a link at a part");
                if *dir {
                    let system = HostFns {
                        file_system: tod::serve::host::file_system,
                        ..fns()
                    };
                    assert_eq!(named(&case, system), Some(format!("{word}: {at}: a link")));
                }
                fs::remove_file(part).expect("the link is removed");
                fs::rename(&away, part).expect("the part moves back");
            }
        }
        let away = case.dir().join("data-away");
        fs::rename(&data, &away).expect("data moves away");
        symlink(&away, &data).expect("a link at data");
        let line = format!("stores: {}: a link", data.display());
        assert_eq!(named(&case, fns()), Some(line), "a link at data");
        fs::remove_file(&data).expect("the link is removed");
        fs::rename(&away, &data).expect("data moves back");
        let main = &parts[5].1;
        fs::set_permissions(main, Permissions::from_mode(0o400)).expect("a mode");
        let line = format!(
            "spool: {}: a file, mode 0400, user {uid}, 1 name",
            main.display()
        );
        assert_eq!(
            named(&case, fns()),
            Some(line),
            "the spool's main file at 0400"
        );
        fs::set_permissions(main, Permissions::from_mode(0o600)).expect("a mode");
        let index = spool.join(format!("{}-shm", tod_intake_spool::FILE_NAME));
        fs::remove_file(&index).expect("the kept index is removed");
        DirBuilder::new()
            .mode(0o700)
            .create(&index)
            .expect("a directory at the index's name");
        let line = format!(
            "spool: {}: a directory, mode 0700, user {uid}",
            index.display()
        );
        assert_eq!(
            named(&case, fns()),
            Some(line),
            "the spool's index as a directory"
        );
        fs::remove_dir(&index).expect("the directory is removed");
        drop(set_up(&case, &no_stops()).expect("the parts open again"));
        case.finish(&[], &[]);
    }

    fn unsynced(_: &fs::File) -> std::io::Result<()> {
        Err(std::io::ErrorKind::Interrupted.into())
    }

    #[test]
    fn a_refusal_ahead_of_the_parts_is_named_with_its_directory() {
        let case = Case::new("setup-ahead-named");
        drop(set_up(&case, &no_stops()).expect("the set-up builds"));
        let (tod, uid) = (case.tod(), user(&case));
        let unsynced = HostFns {
            sync: unsynced,
            ..fns()
        };
        let interrupted = std::io::Error::from(std::io::ErrorKind::Interrupted);
        let line = format!("stores: {}: {interrupted}", tod.display());
        assert_eq!(named(&case, unsynced), Some(line), "the sync of var/tod");
        let var = tod.parent().expect("var");
        fs::set_permissions(var, Permissions::from_mode(0o750)).expect("a mode");
        let denied = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        let state = format!("a directory, mode 0750, user {uid}");
        let line = format!("stores: {}: {state}: {denied}", var.display());
        assert_eq!(named(&case, fns()), Some(line), "a group bit on var");
        fs::set_permissions(var, Permissions::from_mode(0o700)).expect("a mode");
        let data = case.data();
        fs::set_permissions(&data, Permissions::from_mode(0o300)).expect("a mode");
        let kind = std::io::ErrorKind::PermissionDenied;
        let line = format!("stores: {}: {kind}", data.display());
        assert_eq!(
            named(&case, fns()),
            Some(line),
            "a lease that does not open"
        );
        fs::set_permissions(&data, Permissions::from_mode(0o700)).expect("a mode");
        drop(set_up(&case, &no_stops()).expect("the parts open again"));
        case.finish(&[], &[]);
    }

    #[test]
    fn an_engine_file_beside_a_closed_store_is_named_with_its_path() {
        for (planted, word) in [
            ("records/store.db-wal", "stores"),
            ("spool/spool.db-shm", "spool"),
        ] {
            let case = Case::new("setup-engine-named");
            let stops: Stops = Arc::new(move |stop| {
                if let Stop::Dropped(path) = stop {
                    fs::write(path.join(planted), "x").expect("an engine file");
                }
            });
            let file = case.staging().join(planted);
            let found = "an engine file beside a closed store";
            let line = format!("{word}: {}: {found}", file.display());
            assert_eq!(named_at(&case, fns(), &stops), Some(line), "{planted}");
            case.finish(&[], &[]);
        }
    }
    const SPOOL_MAIN: Main = ("spool", tod_intake_spool::FILE_NAME, Reason::Spool);

    fn refusal(case: &Case, leg: &str) -> Option<Reason> {
        let data = case.data();
        let parts = ["blobs", "records", "spool"].map(|part| data.join(part));
        let watched = [&[data.clone()][..], &parts[..]].concat();
        let (refused, used) = uses(case, &watched, || set_up(case, &no_stops()).err());
        assert_eq!(
            used,
            watch::looked(&data),
            "{leg}: the refusal opens no entry of data"
        );
        refused
    }

    fn a_second_name_of_a_main_file_is_refused(name: &str, main: Main, later: Main) {
        let case = Case::new(name);
        drop(set_up(&case, &no_stops()).expect("the set-up builds"));
        let [(main, reason), (later, behind)] =
            [main, later].map(|(part, file, reason)| (case.data().join(part).join(file), reason));
        let second = case.dir().join("second.db");
        fs::hard_link(&main, &second).expect("a second name outside var/tod");
        let first = refusal(&case, "a second name");
        assert_eq!(first, Some(reason), "a second name");
        fs::set_permissions(&later, Permissions::from_mode(0o400)).expect("a mode");
        let ahead = refusal(&case, "ahead of the other file's refusal");
        assert_eq!(ahead, Some(reason), "ahead of the other file's refusal");
        fs::remove_file(&second).expect("the second name is removed");
        let refused = set_up(&case, &no_stops()).err();
        assert_eq!(refused, Some(behind), "the other file's refusal");
        fs::set_permissions(&later, Permissions::from_mode(0o600)).expect("a mode");
        drop(set_up(&case, &no_stops()).expect("the parts open again"));
        case.finish(&[], &[]);
    }

    #[test]
    fn a_record_store_whose_main_file_has_a_second_name_is_refused_ahead_of_every_open() {
        a_second_name_of_a_main_file_is_refused("setup-records-name", RECORDS_MAIN, SPOOL_MAIN);
    }

    #[test]
    fn a_spool_whose_main_file_has_a_second_name_is_refused_ahead_of_every_open() {
        a_second_name_of_a_main_file_is_refused("setup-spool-name", SPOOL_MAIN, RECORDS_MAIN);
    }

    pub(super) fn spool_index(case: &Case) -> PathBuf {
        let name = format!("{}-shm", tod_intake_spool::FILE_NAME);
        case.data().join("spool").join(name)
    }

    pub(super) fn make_pipe(path: &Path) {
        let programs = ["/usr/bin/mkfifo", "/bin/mkfifo"].map(Path::new);
        let program = programs.into_iter().find(|program| program.is_file());
        let program = program.expect("mkfifo stands at a fixed system path");
        let made = std::process::Command::new(program)
            .args(["-m", "400"])
            .arg(path)
            .status();
        assert!(made.expect("mkfifo runs").success(), "a named pipe");
        assert_eq!(mode(path), 0o400);
    }

    fn a_spool_index_of_another_kind_is_refused(
        name: &str,
        plant: fn(&Path),
        remove: fn(&Path) -> std::io::Result<()>,
    ) {
        let case = Case::new(name);
        drop(set_up(&case, &no_stops()).expect("the set-up builds"));
        let index = spool_index(&case);
        let kept = fs::symlink_metadata(&index).map(|found| found.is_file());
        assert_eq!(kept.ok(), Some(true), "a closed spool");
        fs::remove_file(&index).expect("the kept index is removed");
        plant(&index);
        let first = refusal(&case, "an index of another kind");
        assert_eq!(first, Some(Reason::Spool), "an index of another kind");
        let records = case.data().join("records");
        let records = records.join(tod_store_sqlite::FILE_NAME);
        fs::set_permissions(&records, Permissions::from_mode(0o400)).expect("a mode");
        let ahead = refusal(&case, "ahead of the stores' open");
        assert_eq!(ahead, Some(Reason::Spool), "ahead of the stores' open");
        remove(&index).expect("the planted entry is removed");
        let refused = set_up(&case, &no_stops()).err();
        assert_eq!(refused, Some(Reason::Stores), "the stores' own refusal");
        fs::set_permissions(&records, Permissions::from_mode(0o600)).expect("a mode");
        drop(set_up(&case, &no_stops()).expect("the parts open again"));
        case.finish(&[], &[]);
    }

    #[test]
    fn a_spool_index_that_is_a_directory_is_refused_ahead_of_every_open() {
        let plant = |index: &Path| fs::create_dir(index).expect("a directory at the index");
        a_spool_index_of_another_kind_is_refused("setup-index-dir", plant, |index| {
            fs::remove_dir(index)
        });
    }

    #[test]
    fn a_spool_index_that_is_a_named_pipe_is_refused_ahead_of_every_open() {
        a_spool_index_of_another_kind_is_refused("setup-index-pipe", make_pipe, |index| {
            fs::remove_file(index)
        });
    }

    fn beside(index: &Path) -> PathBuf {
        let case = index.ancestors().nth(5).expect("the case's directory");
        case.join("index")
    }

    #[test]
    fn a_spool_index_that_is_a_link_to_a_regular_file_is_refused_ahead_of_every_open() {
        let plant = |index: &Path| {
            let target = beside(index);
            fs::write(&target, [0; 32_768]).expect("a regular file outside var/tod");
            fs::set_permissions(&target, Permissions::from_mode(0o600)).expect("a mode");
            symlink(&target, index).expect("a link at the index");
            let found = fs::metadata(index).expect("the link's target");
            assert!(found.is_file() && found.nlink() == 1, "a regular target");
        };
        a_spool_index_of_another_kind_is_refused("setup-index-link", plant, |index| {
            fs::remove_file(index)?;
            fs::remove_file(beside(index))
        });
    }

    #[test]
    fn a_regular_spool_index_left_by_a_closed_spool_opens() {
        let case = Case::new("setup-index-file");
        let opened = set_up(&case, &no_stops()).expect("the set-up builds");
        let index = spool_index(&case);
        let left = fs::read(&index).expect("the open spool's index");
        assert!(!left.is_empty(), "the engine wrote the index");
        drop(opened);
        let kept = fs::symlink_metadata(&index).map(|found| found.is_file());
        assert_eq!(kept.ok(), Some(true), "a closed spool");
        fs::write(&index, &left).expect("the index stands again");
        fs::set_permissions(&index, Permissions::from_mode(0o600)).expect("a mode");
        let found = fs::symlink_metadata(&index).expect("metadata");
        assert!(found.is_file() && found.nlink() == 1, "a regular index");
        drop(set_up(&case, &no_stops()).expect("a regular index opens"));
        case.finish(&[], &[]);
    }

    #[test]
    fn a_blob_root_or_a_spool_without_its_owner_bits_is_refused() {
        let case = Case::new("setup-unwritable");
        drop(set_up(&case, &no_stops()).expect("the set-up builds"));
        let blobs = case.data().join("blobs");
        for blocked in [0o300, 0o500] {
            fs::set_permissions(&blobs, Permissions::from_mode(blocked)).expect("a mode");
            let refused = set_up(&case, &no_stops()).err();
            assert_eq!(refused, Some(Reason::Stores), "blobs at {blocked:o}");
        }
        fs::set_permissions(&blobs, Permissions::from_mode(0o700)).expect("a mode");
        let spool = case.data().join("spool").join(tod_intake_spool::FILE_NAME);
        fs::set_permissions(&spool, Permissions::from_mode(0o400)).expect("a mode");
        let refused = set_up(&case, &no_stops()).err();
        assert_eq!(refused, Some(Reason::Spool), "spool at 0400");
        fs::set_permissions(&spool, Permissions::from_mode(0o600)).expect("a mode");
        drop(set_up(&case, &no_stops()).expect("the parts open again"));
        case.finish(&[], &[]);
    }

    #[test]
    fn a_part_that_others_can_reach_or_a_spool_that_is_a_link_is_refused() {
        let parts = [
            ("", Reason::Stores),
            ("records", Reason::Stores),
            ("blobs", Reason::Stores),
            ("spool", Reason::Spool),
        ];
        for (part, reason) in parts {
            let case = Case::new("setup-open-part");
            drop(set_up(&case, &no_stops()).expect("the set-up builds"));
            let at = if part.is_empty() {
                case.data()
            } else {
                case.data().join(part)
            };
            fs::set_permissions(&at, Permissions::from_mode(0o750)).expect("a mode");
            let before = listing(&case.data());
            let refused = if part.is_empty() {
                refusal(&case, "data: 0750")
            } else {
                set_up(&case, &no_stops()).err()
            };
            assert_eq!(refused, Some(reason), "{part}: 0750");
            assert_eq!(listing(&case.data()), before, "{part}: nothing changes");
            fs::set_permissions(&at, Permissions::from_mode(0o700)).expect("a mode");
            case.finish(&[], &[]);
        }
        let case = Case::new("setup-spool-link");
        drop(set_up(&case, &no_stops()).expect("the set-up builds"));
        let (spool, away) = (case.data().join("spool"), case.dir().join("spool"));
        fs::rename(&spool, &away).expect("the spool moves away");
        symlink(&away, &spool).expect("a link at the spool");
        let inside = listing(&away);
        assert_eq!(set_up(&case, &no_stops()).err(), Some(Reason::Spool));
        assert_eq!(listing(&away), inside, "the linked spool is left");
        fs::remove_file(&spool).expect("the link is removed");
        fs::rename(&away, &spool).expect("the spool moves back");
        case.finish(&[], &[]);
    }

    #[test]
    fn a_var_or_var_tod_left_without_an_owner_bit_is_given_mode_0700() {
        for (at, masked) in [("var", 0o500), ("var/tod", 0o300)] {
            let case = Case::new("setup-masked");
            make_tod(&case);
            fs::set_permissions(case.dir().join(at), Permissions::from_mode(masked))
                .expect("a mode");
            drop(set_up(&case, &no_stops()).expect("the set-up builds"));
            let dirs = [case.dir().join("var"), case.tod(), case.data()];
            assert_eq!(dirs.map(|dir| mode(&dir)), [0o700; 3], "{at}");
            case.finish(&[], &[]);
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_data_whose_path_the_system_refuses_answers_stores_and_draws_no_staging_name() {
        const LONGEST: usize = 4095;
        let case = Case::new("setup-long");
        let room = LONGEST - "/var/tod".len();
        let mut root = case.dir().to_path_buf();
        let mut made = Vec::new();
        while root.as_os_str().len() < room {
            let left = room - root.as_os_str().len() - 1;
            let take = left.min(255);
            let take = take - usize::from(left - take == 1);
            root.push("d".repeat(take));
            fs::create_dir(&root).expect("a nested directory");
            made.push(root.clone());
        }
        let layout = Layout::new(&root).expect("the long root resolves");
        assert_eq!(layout.tod().as_os_str().len(), LONGEST);
        let clock = InMemoryClock::new(Timestamp::from_millis(IDS));
        let (entropy, publish) = (case.entropy(), BTreeSet::new());
        let ids: (&dyn tod_core::ports::clock::Clock, &dyn Entropy) = (&clock, &entropy);
        let refused = setup::set_up(
            &layout,
            &store_clock(START),
            &publish,
            ids,
            &no_stops(),
            fns(),
        );
        assert_eq!(refused.err(), Some(Reason::Stores));
        assert_eq!(
            fs::symlink_metadata(layout.data())
                .map_err(|error| error.kind())
                .err(),
            Some(std::io::ErrorKind::InvalidFilename),
            "the control: the system refuses the path of data and takes the path of var/tod"
        );
        assert_eq!(
            entropy.next_u128(),
            case.draws().0,
            "the refused set-up draws no staging name"
        );
        assert_eq!(listing(layout.tod()), Vec::new(), "nothing is built");
        made.reverse();
        let dirs = [vec![layout.tod().to_path_buf(), root.join("var")], made].concat();
        case.finish(&[], &dirs);
    }

    #[test]
    fn a_var_or_var_tod_that_is_a_link_or_that_others_can_write_is_refused() {
        for at in ["var", "var/tod"] {
            let case = Case::new("setup-link");
            let outside = case.dir().join("outside");
            DirBuilder::new()
                .mode(0o700)
                .create(&outside)
                .expect("a directory outside");
            if at == "var/tod" {
                DirBuilder::new()
                    .mode(0o700)
                    .create(case.dir().join("var"))
                    .expect("var");
            }
            symlink(&outside, case.dir().join(at)).expect("a link");
            assert_eq!(
                set_up(&case, &no_stops()).err(),
                Some(Reason::Stores),
                "{at}"
            );
            assert!(
                case.layout().make().is_err(),
                "{at}: the health file's directory is refused"
            );
            assert_eq!(
                listing(&outside),
                Vec::new(),
                "{at}: nothing is written outside"
            );
            let link = case.dir().join(at);
            case.finish(&[link], &[outside]);
        }
        for at in ["var", "var/tod"] {
            let case = Case::new("setup-open");
            make_tod(&case);
            fs::set_permissions(case.dir().join(at), Permissions::from_mode(0o777))
                .expect("a mode");
            let before = listing(&case.tod());
            assert_eq!(
                set_up(&case, &no_stops()).err(),
                Some(Reason::Stores),
                "{at}"
            );
            assert_eq!(listing(&case.tod()), before, "{at}: nothing is built");
            fs::set_permissions(case.dir().join(at), Permissions::from_mode(0o700))
                .expect("a mode");
            case.finish(&[], &[]);
        }
    }

    /// `shared` duplicates the first descriptor it finds for `target`; the duplicate shares that descriptor's open
    /// file description, and with it the description's lock.
    ///
    /// # Safety
    ///
    /// The caller keeps the descriptor of `target` open from the call to its return.
    #[cfg(target_os = "linux")]
    unsafe fn shared(target: &Path) -> std::os::fd::OwnedFd {
        use std::os::fd::BorrowedFd;
        let table = fs::read_dir("/proc/self/fd").expect("the descriptor table");
        let entry = table
            .map(|entry| entry.expect("an entry"))
            .find(|entry| fs::read_link(entry.path()).is_ok_and(|named| named == target))
            .expect("a descriptor of the target");
        let number = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse().ok());
        let number = number.expect("a descriptor's number");
        // SAFETY: The descriptor owner must keep `number` open from the `target` match through
        // `try_clone_to_owned`.
        let held = unsafe { BorrowedFd::borrow_raw(number) };
        held.try_clone_to_owned()
            .expect("a duplicate of the descriptor")
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn before_the_rename_the_process_holds_under_var_tod_the_lease_s_descriptor_alone_and_the_staging_directory_becomes_data()
     {
        let case = Case::new("setup-descriptors");
        let (tod, data) = (case.tod(), case.data());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let staged = Arc::new(Mutex::new(None));
        let (log, at) = (Arc::clone(&seen), Arc::clone(&staged));
        let stops: Stops = Arc::new(move |stop| {
            let mut log = locked(&log);
            let real = fs::canonicalize(&tod).expect("var/tod resolves");
            let under = watch::descriptors_under;
            match stop {
                Stop::Spool => log.push(("spool", under(&real), None, data.exists())),
                Stop::Dropped(path) => {
                    *locked(&at) = Some((path.to_path_buf(), identity(path)));
                    log.push(("dropped", under(&real), None, data.exists()));
                }
                Stop::Renamed => {
                    let records = listing(&data.join("records"));
                    let engine = records
                        .iter()
                        .filter(|(name, _)| name.contains('-'))
                        .count();
                    log.push(("renamed", under(&real), Some(engine), data.exists()));
                }
                _ => {}
            }
        });
        drop(set_up(&case, &stops).expect("the set-up builds"));
        let seen = locked(&seen).clone();
        assert_eq!(seen.len(), 3, "{seen:?}");
        let (path, staging) = locked(&staged).clone().expect("the staging directory");
        let real = fs::canonicalize(case.tod()).expect("var/tod resolves");
        let staged = real.join(path.file_name().expect("the staging directory's name"));
        let (_, at_spool, _, data_stood) = &seen[0];
        assert!(
            at_spool
                .iter()
                .any(|held| held.starts_with(&staged) && *held != staged)
                && !data_stood,
            "the control: the open parts hold descriptors under the staging directory: {seen:?}"
        );
        assert_eq!(
            &seen[1..],
            [
                ("dropped", vec![staged], None, false),
                ("renamed", vec![real.join("data")], Some(0), true)
            ]
        );
        assert_eq!(
            identity(&case.data()),
            staging,
            "data is the staging directory"
        );
        assert!(!path.exists(), "the staging name is gone");
        case.finish(&[], &[]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_set_up_keeps_its_one_open_of_the_staging_directory_through_the_rename_and_the_open() {
        for duplicate_first in [true, false] {
            let case = Case::new("setup-one-lease");
            let copy = Arc::new(Mutex::new(None));
            let kept = Arc::clone(&copy);
            let stops: Stops = Arc::new(move |stop| {
                if let Stop::Staging(path) = stop {
                    let real = fs::canonicalize(path).expect("the staging directory resolves");
                    // SAFETY: The set-up keeps the lease descriptor open throughout `shared(&real)`.
                    *locked(&kept) = Some(unsafe { shared(&real) });
                }
            });
            let opened = set_up(&case, &stops);
            let duplicate = locked(&copy)
                .take()
                .expect("a duplicate of the lease's descriptor");
            let opened =
                opened.expect("the set-up keeps the lease's open through the rename and the open");
            let contention = || tod::stores::lock(&case.data()).err();
            let held = Some(tod::stores::Unlocked::Held);
            if duplicate_first {
                drop(duplicate);
                assert_eq!(contention(), held, "the opened value holds the lease");
                drop(opened);
            } else {
                drop(opened);
                assert_eq!(contention(), held, "the staging duplicate holds the lease");
                drop(duplicate);
            }
            drop(tod::stores::lock(&case.data()).expect("the lease once both references drop"));
            case.finish(&[], &[]);
        }
    }

    #[test]
    fn a_failed_rename_answers_stores_and_leaves_the_staging_directory_as_it_stood() {
        let (case, donor) = (Case::new("setup-rename"), Case::new("setup-donor"));
        drop(set_up(&donor, &no_stops()).expect("the donor's set-up builds"));
        let (data, given) = (case.data(), donor.data());
        fs::write(given.join("planted"), "x").expect("a file in the donor's data");
        let installed = (identity(&given), listing(&given));
        let held = contents(&given);
        let (renamed, staged) = (Arc::new(Mutex::new(false)), Arc::new(Mutex::new(None)));
        let (reached, at) = (Arc::clone(&renamed), Arc::clone(&staged));
        let stops: Stops = Arc::new(move |stop| match stop {
            Stop::Dropped(path) => {
                *locked(&at) = Some((identity(path), listing(path)));
                fs::rename(&given, &data).expect("a data that opens moves in");
            }
            Stop::Renamed => *locked(&reached) = true,
            _ => {}
        });
        assert_eq!(set_up(&case, &stops).err(), Some(Reason::Stores));
        assert!(!*locked(&renamed));
        assert_eq!((identity(&case.data()), listing(&case.data())), installed);
        assert_eq!(
            fs::read(case.data().join("planted")).expect("the planted file"),
            b"x"
        );
        assert_eq!(contents(&case.data()), held, "each file keeps its bytes");
        let staging = case.staging();
        let staged = locked(&staged).clone();
        assert_eq!(staged, Some((identity(&staging), listing(&staging))));
        fs::rename(case.data(), donor.data()).expect("the donor's data moves back");
        case.finish(&[], &[]);
        let planted = donor.data().join("planted");
        donor.finish(&[planted], &[]);
    }

    #[test]
    fn an_engine_file_left_beside_a_closed_store_holds_the_rename() {
        let scope = ScopeId::mint(Timestamp::from_millis(IDS), seeded(SEED).1);
        let hex = CompartmentId::of(scope.expect("an id")).scope();
        let rows = [
            ("records/store.db-wal".to_owned(), Reason::Stores),
            ("spool/spool.db-shm".to_owned(), Reason::Spool),
            (format!("blobs/{hex}.db-journal"), Reason::Stores),
            ("records/store.db-journal".to_owned(), Reason::Stores),
            ("spool/spool.db-wal".to_owned(), Reason::Spool),
            (format!("blobs/{hex}.db-shm"), Reason::Stores),
        ];
        for (at, (planted, reason)) in rows.into_iter().enumerate() {
            let case = Case::new("setup-engine-file");
            let renamed = Arc::new(Mutex::new(false));
            let (reached, name) = (Arc::clone(&renamed), planted.clone());
            let stops: Stops = Arc::new(move |stop| match stop {
                Stop::Dropped(path) => fs::write(path.join(&name), "x").expect("an engine file"),
                Stop::Renamed => *locked(&reached) = true,
                _ => {}
            });
            assert_eq!(set_up(&case, &stops).err(), Some(reason), "{planted}");
            assert!(!*locked(&renamed), "{planted}");
            let staging = case.staging();
            let stage = staging
                .file_name()
                .and_then(|name| name.to_str())
                .expect("a name");
            assert_eq!(names(&listing(&case.tod())), [stage], "{planted}");
            let kept = fs::read(staging.join(&planted)).expect("the engine file stays");
            assert_eq!(kept, b"x", "{planted}");
            if at > 0 {
                case.finish(&[], &[]);
                continue;
            }
            let before = (identity(&staging), listing(&staging));
            let opened = set_up_seeded(&case, SEED + 1, &no_stops());
            drop(opened.expect("a retry under another name builds"));
            assert_eq!(
                (identity(&staging), listing(&staging)),
                before,
                "the stage is left"
            );
            let other = ScopeId::mint(Timestamp::from_millis(IDS), seeded(SEED + 1).1);
            let other = CompartmentId::of(other.expect("an id"));
            let first = CompartmentId::of(case.scope());
            let parts = [(staging, first), (case.data(), other)];
            case.finish_parts(&parts, &[], &[]);
        }
    }

    #[test]
    fn an_entry_at_the_staging_name_answers_stores_before_the_build() {
        let case = Case::new("setup-occupied");
        make_tod(&case);
        let staging = case.staging();
        DirBuilder::new()
            .mode(0o700)
            .create(&staging)
            .expect("an entry at the staging name");
        fs::write(staging.join("planted"), "x").expect("a file in it");
        let (before, inside) = (listing(&case.tod()), listing(&staging));
        let stopped = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&stopped);
        let stops: Stops = Arc::new(move |stop| {
            locked(&seen).push(format!("{stop:?}"));
        });
        assert_eq!(set_up(&case, &stops).err(), Some(Reason::Stores));
        assert_eq!(*locked(&stopped), Vec::<String>::new());
        assert_eq!((listing(&case.tod()), listing(&staging)), (before, inside));
        case.finish(&[staging.join("planted")], &[staging]);
    }

    #[test]
    fn a_failed_sink_or_spool_of_the_build_answers_its_reason_and_leaves_the_stage() {
        for planted_dir in [true, false] {
            let case = Case::new("setup-build-sink");
            let seen = Arc::new(Mutex::new(Vec::new()));
            let log = Arc::clone(&seen);
            let stops: Stops = Arc::new(move |stop| {
                if let Stop::Staging(path) = stop {
                    let sink = path.join("sink.jsonl");
                    if planted_dir {
                        fs::create_dir(&sink).expect("a directory at the sink's name");
                    } else {
                        fs::write(&sink, "sentinel\n").expect("a file at the sink's name");
                        fs::set_permissions(&sink, Permissions::from_mode(0o640)).expect("a mode");
                    }
                    locked(&log).push((identity(path), identity(&sink)));
                }
                if let Stop::Sink = stop {
                    locked(&log).push(((0, 0), (0, 0)));
                }
            });
            assert_eq!(
                set_up(&case, &stops).err(),
                Some(Reason::Sink),
                "{planted_dir}"
            );
            assert!(!case.data().exists());
            let staging = case.staging();
            let sink = staging.join("sink.jsonl");
            let seen = locked(&seen).clone();
            assert_eq!(
                seen,
                [(identity(&staging), identity(&sink))],
                "no sink stop"
            );
            assert_eq!(names(&listing(&staging)), ["sink.jsonl"]);
            if planted_dir {
                case.finish(&[], &[sink]);
            } else {
                assert_eq!(fs::read(&sink).expect("the planted file"), b"sentinel\n");
                assert_eq!(mode(&sink), 0o640);
                case.finish(&[], &[]);
            }
        }
        let case = Case::new("setup-build-spool");
        let staging = case.staging();
        let at = staging.clone();
        let stops: Stops = Arc::new(move |stop| {
            if let Stop::Stores = stop {
                fs::write(at.join("spool"), "x").expect("a file at the spool's name");
            }
        });
        assert_eq!(set_up(&case, &stops).err(), Some(Reason::Spool));
        assert!(!case.data().exists());
        let stage = staging
            .file_name()
            .and_then(|name| name.to_str())
            .expect("a name");
        assert_eq!(names(&listing(&case.tod())), [stage]);
        assert_eq!(
            names(&listing(&staging)),
            ["blobs", "records", "sink.jsonl", "spool"]
        );
        case.finish(&[staging.join("spool")], &[]);
    }

    #[test]
    fn each_stop_of_the_build_sees_its_part_made() {
        let case = Case::new("setup-stops");
        let (staging, data) = (case.staging(), case.data());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        let stops: Stops = Arc::new(move |stop| {
            let dir = if let Stop::Renamed = stop {
                &data
            } else {
                &staging
            };
            let parts: Vec<String> = names(&listing(dir))
                .iter()
                .map(|n| (*n).to_owned())
                .collect();
            let blobs = dir.join("blobs");
            let stored: Vec<String> = if blobs.exists() {
                let found = listing(&blobs);
                let kept = names(&found)
                    .into_iter()
                    .filter(|n| n.ends_with(".db") || *n == "LAYOUT");
                kept.map(str::to_owned).collect()
            } else {
                Vec::new()
            };
            let word = format!("{stop:?}");
            let word = word.split('(').next().unwrap_or_default().to_owned();
            locked(&log).push((word, parts, stored));
        });
        drop(set_up(&case, &stops).expect("the set-up builds"));
        let hex = format!("{}.db", CompartmentId::of(case.scope()).scope());
        let four = ["blobs", "records", "sink.jsonl", "spool"];
        let owned = |words: &[&str]| words.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>();
        let expected = vec![
            ("Staging".to_owned(), owned(&[]), owned(&[])),
            ("Sink".to_owned(), owned(&["sink.jsonl"]), owned(&[])),
            (
                "Stores".to_owned(),
                owned(&["blobs", "records", "sink.jsonl"]),
                owned(&["LAYOUT"]),
            ),
            ("Spool".to_owned(), owned(&four), owned(&["LAYOUT"])),
            ("BlobPut".to_owned(), owned(&four), owned(&[&hex, "LAYOUT"])),
            (
                "Registered".to_owned(),
                owned(&four),
                owned(&[&hex, "LAYOUT"]),
            ),
            ("Dropped".to_owned(), owned(&four), owned(&[&hex, "LAYOUT"])),
            ("Renamed".to_owned(), owned(&four), owned(&[&hex, "LAYOUT"])),
        ];
        assert_eq!(*locked(&seen), expected);
        case.finish(&[], &[]);
    }

    fn paused(pause: fn(Duration)) -> HostFns {
        HostFns { pause, ..fns() }
    }

    const ALONE: &str = "TOD_SERVE_PARTS_SV05_ALONE";
    const ENTERED: &str = "@sv05 alone";

    fn reran_alone(name: &str) -> bool {
        let (_, module) = module_path!().split_once("::").expect("the case's module");
        let name = format!("{module}::{name}");
        let thread = std::thread::current();
        let caller = thread.name().expect("the test case's name");
        let flags = ["--include-ignored", "--nocapture", "--test-threads=1"];
        let exact = ["--exact", caller].into_iter().chain(flags);
        if let Ok(parent) = std::env::var(ALONE)
            && std::env::args_os().skip(1).eq(exact)
        {
            assert_eq!(parent, caller, "the guard names its own case");
            assert_eq!(name, caller, "the guard names its own case");
            println!("\n{ENTERED}");
            return false;
        }
        let ran =
            std::process::Command::new(std::env::current_exe().expect("the test binary's path"))
                .args(["--exact", &name])
                .args(flags)
                .env(ALONE, caller)
                .output()
                .expect("the isolated case runs");
        let out = String::from_utf8_lossy(&ran.stdout);
        let err = String::from_utf8_lossy(&ran.stderr);
        let entered = out.lines().filter(|line| *line == ENTERED).count();
        assert_eq!(
            (ran.status.code(), entered),
            (Some(0), 1),
            "{name}: {}\n{out}\n{err}",
            ran.status
        );
        eprint!("{err}");
        true
    }

    #[test]
    fn a_start_waits_for_a_word_s_lease_and_goes_on() {
        if reran_alone("a_start_waits_for_a_word_s_lease_and_goes_on") {
            return;
        }

        thread_local! {
            static LEASE: RefCell<Option<tod::stores::Lock>> = const { RefCell::new(None) };
            static PAUSES: RefCell<Vec<Duration>> = const { RefCell::new(Vec::new()) };
        }
        fn released(pause: Duration) {
            PAUSES.with_borrow_mut(|pauses| pauses.push(pause));
            if PAUSES.with_borrow(Vec::len) == 3 {
                drop(LEASE.take());
            }
        }
        let case = Case::new("setup-lease-waits");
        drop(set_up(&case, &no_stops()).expect("the set-up builds"));
        let lease = tod::stores::lock(&case.data()).expect("the word's lease");
        LEASE.set(Some(lease));
        let opened = set_up_with(&case, START, paused(released), &no_stops());
        drop(opened.expect("the set-up takes the lease at its fourth ask"));
        assert_eq!(PAUSES.take(), [setup::LEASE_PAUSE; 3]);
        case.finish(&[], &[]);
    }

    #[test]
    fn a_lease_held_past_the_bound_ends_the_set_up_with_stores() {
        if reran_alone("a_lease_held_past_the_bound_ends_the_set_up_with_stores") {
            return;
        }

        thread_local! {
            static PAUSES: RefCell<Vec<Duration>> = const { RefCell::new(Vec::new()) };
        }
        fn counted(pause: Duration) {
            PAUSES.with_borrow_mut(|pauses| pauses.push(pause));
        }
        let case = Case::new("setup-lease-bound");
        drop(set_up(&case, &no_stops()).expect("the set-up builds"));
        let data = case.data();
        let lease = tod::stores::lock(&data).expect("the word's lease");
        let parts = ["blobs", "records", "spool"].map(|part| data.join(part));
        let watched = [&[data.clone()][..], &parts[..]].concat();
        let start = || set_up_with(&case, START, paused(counted), &no_stops()).err();
        let (refused, used) = uses(&case, &watched, start);
        assert_eq!(refused, Some(Reason::Stores));
        let bound = usize::try_from(setup::LEASE_TRIES).expect("a count");
        let figures = (setup::LEASE_TRIES, setup::LEASE_PAUSE);
        assert_eq!(figures, (2_000, Duration::from_millis(1)), "entry 382");
        assert_eq!(PAUSES.take(), vec![setup::LEASE_PAUSE; bound]);
        assert_eq!(used, watch::looked(&data), "one open and one close of data");
        drop(lease);
        case.finish(&[], &[]);
    }

    #[test]
    fn a_lease_won_on_a_moved_data_ends_the_set_up_with_stores() {
        if reran_alone("a_lease_won_on_a_moved_data_ends_the_set_up_with_stores") {
            return;
        }

        thread_local! {
            static LEASE: RefCell<Option<(tod::stores::Lock, PathBuf)>> =
                const { RefCell::new(None) };
        }
        fn swapped(_: Duration) {
            let (_word, tod) = LEASE.take().expect("the word's lease");
            for (from, to) in [("data", "moved"), (ASIDE, "data")] {
                fs::rename(tod.join(from), tod.join(to)).expect("a move");
            }
        }
        const ASIDE: &str = "setup-00000000000000000000000000000001";
        let case = Case::new("setup-lease-moved");
        let [data, other, moved] = ["data", ASIDE, "moved"].map(|name| case.tod().join(name));
        drop(set_up(&case, &no_stops()).expect("the set-up builds"));
        fs::rename(&data, &other).expect("data moves aside");
        drop(set_up(&case, &no_stops()).expect("a second build"));
        let lease = tod::stores::lock(&data).expect("the word's lease");
        LEASE.set(Some((lease, case.tod())));
        let watched = ["blobs", "records", "spool"].map(|part| other.join(part));
        let start = || set_up_with(&case, START, paused(swapped), &no_stops()).err();
        let (refused, used) = uses(&case, &watched, start);
        assert_eq!(refused, Some(Reason::Stores));
        assert!(used.is_empty(), "no open of the other data: {used:?}");
        drop(set_up(&case, &no_stops()).expect("the other data opens"));
        let compartment = CompartmentId::of(case.scope());
        case.finish_parts(&[(data, compartment), (moved, compartment)], &[], &[]);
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

    fn staged_records(staging: &Path) -> SqliteStore {
        SqliteStore::open(&staging.join("records"), store_clock(START)).expect("a second handle")
    }

    #[test]
    fn at_the_put_the_blob_stands_and_the_store_holds_no_scope_and_no_cursor() {
        let case = Case::new("register-put");
        let (staging, compartment) = (case.staging(), CompartmentId::of(case.scope()));
        let read = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&read);
        let stops: Stops = Arc::new(move |stop| {
            let counts = || {
                let (scopes, cursors) = registration(&staged_records(&staging));
                (scopes.len(), cursors.len())
            };
            let mut seen = locked(&seen);
            match stop {
                Stop::BlobPut => {
                    let blobs = FsBlobStore::open(&staging.join("blobs")).expect("a blob handle");
                    let empty = blobs.get(compartment, &ContentHash::of(&[]));
                    seen.push((counts(), empty.ok().flatten()));
                }
                Stop::Registered => seen.push((counts(), None)),
                _ => {}
            }
        });
        drop(set_up(&case, &stops).expect("the set-up builds"));
        let read = locked(&read).clone();
        assert_eq!(read, [((0, 0), Some(Vec::new())), ((1, 1), None)]);
        case.finish(&[], &[]);
    }

    /// `commits` reads the record store's write-ahead log: its two salts, and the count of frames that carry
    /// those salts and a database size, which the engine writes on the last frame of each commit.
    fn commits(staging: &Path) -> (Vec<u8>, usize) {
        let name = format!("{}-wal", tod_store_sqlite::FILE_NAME);
        let log = fs::read(staging.join("records").join(name)).expect("the record store's log");
        let page = u32::from_be_bytes(log[8..12].try_into().expect("four bytes"));
        let salts = log[16..24].to_vec();
        let frames = log[32..].chunks_exact(24 + page as usize);
        let ours = frames.take_while(|frame| frame[8..16] == salts[..]);
        let count = ours.filter(|frame| frame[4..8] != [0; 4]).count();
        (salts, count)
    }

    #[test]
    fn the_registration_is_one_commit_of_the_record_store() {
        let case = Case::new("register-commit");
        let staging = case.staging();
        let read = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&read);
        let stops: Stops = Arc::new(move |stop| {
            if let Stop::BlobPut | Stop::Registered = stop {
                locked(&seen).push(commits(&staging));
            }
        });
        drop(set_up(&case, &stops).expect("the set-up builds"));
        let read = locked(&read).clone();
        let [(at_put, before), (at_end, after)] = &read[..] else {
            panic!("two stops: {read:?}")
        };
        assert_eq!(at_put, at_end, "one log across the registration");
        assert_eq!(
            *after,
            before + 1,
            "the scope and the cursor are one commit"
        );
        case.finish(&[], &[]);
    }

    fn planted(case: &Case, now: Timestamp) -> (Scope, SourceCursor) {
        let (scope, compartment) = (case.scope(), CompartmentId::of(case.scope()));
        let authority = Authority::empty().with_read(compartment);
        let budget = Budget::capped_at(Cost::from_billionths(0));
        let record = Scope::new(scope, authority, budget, compartment, now);
        let cursor = SourceCursor::new(setup::source(), 60_000, scope, compartment, now);
        (record, cursor)
    }

    #[test]
    fn a_standing_scope_or_cursor_fails_the_one_commit_and_the_other_stays_absent() {
        for scope_first in [true, false] {
            let case = Case::new("register-conflict");
            let staging = case.staging();
            let (scope, cursor) = planted(&case, Timestamp::from_millis(START - 1));
            let plant = if scope_first {
                Record::Scope(scope)
            } else {
                Record::SourceCursor(cursor)
            };
            let (row, read) = (plant.clone(), Arc::new(Mutex::new(Vec::new())));
            let kind = if scope_first {
                RecordKind::Scope
            } else {
                RecordKind::SourceCursor
            };
            let held = Arc::clone(&read);
            let stops: Stops = Arc::new(move |stop| {
                if let Stop::BlobPut = stop {
                    let records = staged_records(&staging);
                    let planting = Transaction::new().put(row.clone(), Expect::Absent);
                    records.commit(planting).expect("the planted row commits");
                    *locked(&held) = scan(&records, kind);
                }
            });
            assert_eq!(
                set_up(&case, &stops).err(),
                Some(Reason::Stores),
                "{scope_first}"
            );
            assert!(!case.data().exists());
            let (scopes, cursors) = registration(&staged_records(&case.staging()));
            let (stood, absent) = if scope_first {
                (scopes, cursors)
            } else {
                (cursors, scopes)
            };
            assert_eq!(absent.len(), 0, "{scope_first}: the other row stays absent");
            assert_eq!(
                stood,
                *locked(&read),
                "{scope_first}: the planted row stands"
            );
            assert_eq!(stood[0].record(), &plant, "{scope_first}");
            case.finish(&[], &[]);
        }
    }

    #[test]
    fn a_second_set_up_puts_no_blob_and_changes_neither_record() {
        let case = Case::new("register-twice");
        let opened = set_up(&case, &no_stops()).expect("the set-up builds");
        let base = Position::new(START << 20).expect("a position");
        assert_eq!(
            opened.spool.last(&setup::source()),
            Ok(base),
            "the spool's base"
        );
        drop(opened);
        let blobs = case.data().join("blobs");
        let first = (registration(&records(&case)), listing(&blobs));
        let later = START + 60_000;
        let opened = set_up_at(&case, later, &no_stops()).expect("the set-up opens");
        assert_eq!(opened.records.now().map(Timestamp::as_millis), Ok(later));
        drop(opened);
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
        assert_eq!(
            scope.id,
            case.scope(),
            "the scope's id is minted from the id clock"
        );
        assert_eq!(
            u128::from_be_bytes(scope.id.to_bytes()) >> 80,
            u128::from(IDS)
        );
        assert_eq!(
            (scope.created_at, cursor.created_at),
            (Timestamp::from_millis(START), Timestamp::from_millis(START)),
            "the records take the store's clock"
        );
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
        assert_eq!(cursor.source, SourceId::new("intake").expect("a name"));
        assert_eq!(cursor.stale_after_ms, 60_000);
        assert_eq!(scope.budget.cap(), Cost::from_billionths(0));
        let store = FsBlobStore::open(&blobs).expect("the blob store opens");
        assert_eq!(
            store.get(scope.compartment, &ContentHash::of(&[])),
            Ok(Some(Vec::new())),
            "the blob of no bytes"
        );
        drop(store);
        let row = records(&case)
            .get(&Key::Scope(ScopeId::STORE))
            .expect("a read");
        assert!(row.is_none(), "the store's own row is the operator's");
        case.finish(&[], &[]);
    }

    #[test]
    fn a_second_set_up_makes_no_compartment_file_again() {
        let case = Case::new("register-no-put");
        drop(set_up(&case, &no_stops()).expect("the set-up builds"));
        let name = format!("{}.db", CompartmentId::of(case.scope()).scope());
        let (file, aside) = (
            case.data().join("blobs").join(&name),
            case.dir().join(&name),
        );
        fs::rename(&file, &aside).expect("the compartment's file moves aside");
        drop(set_up(&case, &no_stops()).expect("the set-up opens"));
        let absent = fs::symlink_metadata(&file).map_err(|error| error.kind());
        assert_eq!(
            absent.err(),
            Some(std::io::ErrorKind::NotFound),
            "the open puts no blob"
        );
        fs::rename(&aside, &file).expect("the compartment's file moves back");
        case.finish(&[], &[]);
    }

    #[test]
    fn the_publish_set_comes_through_the_set_ups_argument() {
        let case = Case::new("register-publish");
        let destination = DestinationId::new("drill").expect("a name");
        let second = DestinationId::new("audit").expect("a name");
        let clock = InMemoryClock::new(Timestamp::from_millis(IDS));
        let entropy = case.entropy();
        let publish = BTreeSet::from([destination.clone(), second]);
        let opened = setup::set_up(
            &case.layout(),
            &store_clock(START),
            &publish,
            (&clock, &entropy),
            &no_stops(),
            fns(),
        );
        drop(opened.expect("the set-up builds"));
        let scopes = scan(&records(&case), RecordKind::Scope);
        let Record::Scope(scope) = scopes[0].record() else {
            panic!("a scope")
        };
        assert!(scope.authority.can_publish(&destination));
        let granted: BTreeSet<DestinationId> = scope.authority.publish_set().cloned().collect();
        assert_eq!(granted, publish, "the publish set is the argument's");
        case.finish(&[], &[]);
    }

    struct Draws(Mutex<Vec<u128>>);

    impl Entropy for Draws {
        fn next_u128(&self) -> u128 {
            locked(&self.0).remove(0)
        }
    }

    #[test]
    fn a_scope_id_at_the_stores_own_key_is_refused_before_the_put() {
        let last = (1_u64 << 48) - 1;
        for (draw, built) in [(u128::MAX, false), (u128::MAX - 1, true)] {
            let case = Case::new("register-store-key");
            let clock = InMemoryClock::new(Timestamp::from_millis(last));
            let entropy = Draws(Mutex::new(vec![7, draw]));
            let opened = setup::set_up(
                &case.layout(),
                &store_clock(START),
                &BTreeSet::new(),
                (&clock, &entropy),
                &no_stops(),
                fns(),
            );
            let staging = case.tod().join(format!("setup-{:032x}", 7));
            let scope = ScopeId::mint(Timestamp::from_millis(last), draw).expect("an id");
            assert_eq!(scope == ScopeId::STORE, !built);
            let compartment = CompartmentId::of(scope);
            if built {
                drop(opened.expect("a neighbouring draw registers"));
                let row = records(&case)
                    .get(&Key::Scope(ScopeId::STORE))
                    .expect("a read");
                assert!(row.is_none());
                let (scopes, cursors) = registration(&records(&case));
                let ids = scopes.iter().map(|row| match row.record() {
                    Record::Scope(found) => found.id,
                    _ => panic!("a scope"),
                });
                assert_eq!(ids.collect::<Vec<_>>(), [scope], "the scope is registered");
                let owners = cursors.iter().map(|row| match row.record() {
                    Record::SourceCursor(found) => (found.scope, found.compartment),
                    _ => panic!("a cursor"),
                });
                assert_eq!(
                    owners.collect::<Vec<_>>(),
                    [(scope, compartment)],
                    "the cursor is registered"
                );
                let blobs = FsBlobStore::open(&case.data().join("blobs")).expect("a blob handle");
                assert_eq!(
                    blobs.get(compartment, &ContentHash::of(&[])),
                    Ok(Some(Vec::new())),
                    "the blob of no bytes"
                );
            } else {
                assert_eq!(opened.err(), Some(Reason::Stores));
                assert!(!case.data().exists());
                let records = staged_records(&staging);
                assert_eq!(
                    records.get(&Key::Scope(ScopeId::STORE)).expect("a read"),
                    None
                );
                let (scopes, cursors) = registration(&records);
                assert_eq!((scopes.len(), cursors.len()), (0, 0), "no row is written");
                drop(records);
                let blobs = listing(&staging.join("blobs"));
                assert_eq!(names(&blobs), ["LAYOUT"], "no blob is put");
            }
            let parts = [(staging, compartment), (case.data(), compartment)];
            case.finish_parts(&parts, &[], &[]);
        }
    }
}

mod sv_25_replaced_by_rename_on_a_change_alone {
    use super::*;

    fn health(case: &Case, stops: Stops) -> (HealthFile, Arc<InMemoryClock>) {
        case.layout().make().expect("var/tod is made");
        let parsed = args::parse(words(&LINE)).expect("the deployment's line");
        let clock = Arc::new(InMemoryClock::new(Timestamp::from_millis(START + 7)));
        let file = HealthFile::new(
            &case.layout(),
            parsed.region().clone(),
            clock.clone(),
            stops,
        );
        (file, clock)
    }

    fn path(case: &Case) -> PathBuf {
        case.dir().join("var/tod/health.json")
    }

    fn temporary(case: &Case) -> PathBuf {
        case.dir().join("var/tod/health.json.new")
    }

    fn paste(text: &str) -> serde_json::Value {
        let pasted = text.lines().collect::<Vec<_>>().join(" ");
        serde_json::from_str(&pasted).expect("the pasted line parses as JSON")
    }

    fn read(case: &Case) -> serde_json::Value {
        paste(&fs::read_to_string(path(case)).expect("the health file reads"))
    }

    fn inode(case: &Case) -> u64 {
        fs::metadata(path(case)).expect("the health file").ino()
    }

    const KEYS: [&str; 8] = [
        "v",
        "status",
        "reason",
        "at_ms",
        "started_at_ms",
        "pid",
        "mode",
        "region",
    ];

    fn members(text: &str) -> usize {
        text.matches(':').count()
    }

    #[test]
    fn a_line_with_a_repeated_member_fails_the_member_count() {
        let line = "{\"v\":1,\"status\":\"healthy\",\"reason\":null,\"at_ms\":1,\"started_at_ms\":1,\"pid\":1,\"mode\":\"shadow\",\"region\":\"r\",\"status\" :\"starting\"}";
        assert_eq!(
            paste(line)["status"],
            "starting",
            "the parser keeps the last member"
        );
        assert_ne!(members(line), KEYS.len());
    }

    #[test]
    fn each_status_is_one_line_with_exactly_the_listed_keys() {
        let case = Case::new("health-keys");
        let (mut file, clock) = health(&case, no_stops());
        let rows = [
            (Status::Starting, "starting", serde_json::Value::Null),
            (Status::Healthy, "healthy", serde_json::Value::Null),
            (
                Status::Unhealthy(Reason::Spool),
                "unhealthy",
                "spool".into(),
            ),
        ];
        for (at, (status, word, reason)) in rows.into_iter().enumerate() {
            clock.advance(1_000);
            file.write(status).expect("a write");
            let text = fs::read_to_string(path(&case)).expect("the file reads");
            assert_eq!(text.lines().count(), 1, "{text}");
            assert_eq!(members(&text), KEYS.len(), "{text}");
            let value = paste(&text);
            let keys: BTreeSet<&str> = value
                .as_object()
                .expect("an object")
                .keys()
                .map(String::as_str)
                .collect();
            assert_eq!(keys, BTreeSet::from(KEYS));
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
            let written = START + 7 + 1_000 * (at as u64 + 1);
            assert_eq!(
                (value["at_ms"].clone(), value["started_at_ms"].clone()),
                (written.into(), (START + 7).into())
            );
            assert_eq!(value["pid"], std::process::id());
            assert_eq!(mode(&path(&case)), 0o600);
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
        let reasons = [
            (Reason::Stores, "stores"),
            (Reason::Sink, "sink"),
            (Reason::Connections, "connections"),
            (Reason::Listener, "listener"),
            (Reason::Gate, "gate"),
            (Reason::Spool, "spool"),
        ];
        for (reason, word) in reasons {
            file.write(Status::Unhealthy(reason)).expect("a write");
            let value = read(&case);
            assert_eq!(
                (value["status"].as_str(), value["reason"].as_str()),
                (Some("unhealthy"), Some(word)),
                "{reason:?}"
            );
        }
        case.finish(&[], &[]);
    }

    #[test]
    fn the_line_holds_the_region_that_the_parse_read() {
        let widest = format!("9{}b", "-a".repeat(15));
        for region in ["r", "eu-9", widest.as_str()] {
            let case = Case::new("health-region");
            let mut line = LINE;
            line[9] = region;
            let parsed = args::parse(words(&line)).expect("the line parses");
            let clock = Arc::new(InMemoryClock::new(Timestamp::from_millis(START)));
            let layout = case.layout();
            let mut file = HealthFile::new(&layout, parsed.region().clone(), clock, no_stops());
            for status in [Status::Starting, Status::Healthy] {
                file.write(status).expect("a write");
                assert_eq!(read(&case)["region"], region, "{status:?}");
            }
            case.finish(&[], &[]);
        }
    }

    #[test]
    fn a_first_write_makes_var_and_var_tod_where_they_are_absent() {
        let case = Case::new("health-absent");
        let parsed = args::parse(words(&LINE)).expect("the deployment's line");
        let clock = Arc::new(InMemoryClock::new(Timestamp::from_millis(START)));
        let mut file = HealthFile::new(&case.layout(), parsed.region().clone(), clock, no_stops());
        assert_eq!(
            listing(case.dir()),
            Vec::new(),
            "the control: no var stands"
        );
        file.write(Status::Starting)
            .expect("a first write makes the directories");
        assert_eq!(read(&case)["status"], "starting");
        let dirs = [case.dir().join("var"), case.tod()];
        assert_eq!(dirs.map(|dir| mode(&dir)), [0o700; 2]);
        assert_eq!(mode(&path(&case)), 0o600);
        case.finish(&[], &[]);
    }

    #[test]
    fn a_var_or_var_tod_opened_to_a_group_or_to_others_fails_each_write_and_leaves_the_line() {
        let rows = [
            ("var", 0o770),
            ("var", 0o707),
            ("var/tod", 0o770),
            ("var/tod", 0o707),
        ];
        for (at, opened) in rows {
            let case = Case::new("health-opened");
            let (mut file, _) = health(&case, no_stops());
            let dir = case.dir().join(at);
            let set = |mode: u32| {
                fs::set_permissions(&dir, Permissions::from_mode(mode)).expect("a mode");
            };
            let before = listing(&case.tod());
            set(opened);
            let first = file.write(Status::Starting);
            assert!(first.is_err(), "{at} at {opened:o}: a first write");
            assert_eq!(listing(&case.tod()), before, "{at}: nothing is written");
            assert_eq!(listing(&case.tod()), Vec::new(), "{at}: nothing is written");
            set(0o700);
            file.write(Status::Starting)
                .expect("the control writes under a private tree");
            let live = (inode(&case), fs::read(path(&case)).expect("the file"));
            set(opened);
            let later = file.write(Status::Healthy);
            assert!(later.is_err(), "{at} at {opened:o}: a later write");
            let now = (inode(&case), fs::read(path(&case)).expect("the file"));
            assert_eq!(now, live, "{at}: the live line stands");
            assert_eq!(names(&listing(&case.tod())), ["health.json"], "{at}");
            set(0o700);
            file.write(Status::Healthy)
                .expect("the same status writes under a private tree");
            assert_eq!(read(&case)["status"], "healthy");
            case.finish(&[], &[]);
        }
    }

    type Written = Vec<(Status, String, Option<String>, (u64, u64))>;

    #[test]
    fn a_write_renames_a_new_file_and_a_repeated_status_writes_nothing() {
        let case = Case::new("health-inode");
        let (live, staged) = (path(&case), temporary(&case));
        let seen: Arc<Mutex<Written>> = Arc::new(Mutex::new(Vec::new()));
        let started = Arc::new(Mutex::new(None));
        let (log, start) = (Arc::clone(&seen), Arc::clone(&started));
        let stops: Stops = Arc::new(move |stop| {
            if let Stop::Written(status) = stop {
                let text = fs::read_to_string(&staged).expect("the temporary file reads");
                let before = match fs::read_to_string(&live) {
                    Ok(text) => Some(text),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                    Err(error) => panic!("the live file reads: {error}"),
                };
                locked(&log).push((status, text, before, identity(&staged)));
            }
            if let Stop::Starting = stop {
                let text = fs::read_to_string(&live).expect("the live file reads");
                *locked(&start) = Some((text, identity(&live)));
            }
        });
        let (mut file, clock) = health(&case, stops);
        let mut last: Option<(u64, Vec<u8>)> = None;
        let rows = [
            (Status::Starting, true),
            (Status::Starting, false),
            (Status::Healthy, true),
            (Status::Healthy, false),
            (Status::Unhealthy(Reason::Stores), true),
            (Status::Unhealthy(Reason::Stores), false),
            (Status::Unhealthy(Reason::Spool), true),
        ];
        for (status, changed) in rows {
            clock.advance(1_000);
            let (end, tod) = (case.dir().join("watch-end"), [case.tod()]);
            let (written, moved) = watch::during(&end, &tod, watch::NAMES, || file.write(status));
            written.expect("a write");
            let moved: Vec<(u32, &str)> = moved
                .iter()
                .map(|(_, bits, name)| (bits & watch::NAMES, name.as_str()))
                .collect();
            let now = (inode(&case), fs::read(path(&case)).expect("the file"));
            if changed {
                assert_ne!(
                    last.map(|(inode, _)| inode),
                    Some(now.0),
                    "{status:?} renames a new file"
                );
                let (_, text, _, staged) = locked(&seen).last().cloned().expect("a write");
                let published = (identity(&path(&case)), now.1.clone());
                assert_eq!(
                    published,
                    (staged, text.into_bytes()),
                    "{status:?}: the staged file"
                );
                let one_rename = [
                    (watch::CREATE, "health.json.new"),
                    (watch::MOVED_FROM, "health.json.new"),
                    (watch::MOVED_TO, "health.json"),
                ];
                if cfg!(target_os = "linux") {
                    assert_eq!(
                        moved, one_rename,
                        "{status:?}: one rename onto the live name"
                    );
                }
            } else {
                assert_eq!(last.as_ref(), Some(&now), "{status:?} leaves the file");
                assert_eq!(moved, Vec::new(), "{status:?} makes and moves no entry");
            }
            last = Some(now);
        }
        assert_eq!(
            read(&case)["reason"],
            "spool",
            "a change of reason alone is written"
        );
        let written = locked(&seen).clone();
        let statuses: Vec<Status> = written.iter().map(|(status, ..)| *status).collect();
        assert_eq!(
            statuses,
            [
                Status::Starting,
                Status::Healthy,
                Status::Unhealthy(Reason::Stores),
                Status::Unhealthy(Reason::Spool)
            ]
        );
        let (first, staged) = (written[0].1.clone(), written[0].3);
        assert_eq!(
            *locked(&started),
            Some((first, staged)),
            "starting is renamed in place"
        );
        let mut previous = None;
        for (status, text, before, _) in written {
            assert!(text.ends_with('\n') && text.lines().count() == 1, "{text}");
            assert_eq!(paste(&text)["status"], status.word());
            let reason = match status {
                Status::Unhealthy(reason) => reason.word().into(),
                Status::Starting | Status::Healthy => serde_json::Value::Null,
            };
            assert_eq!(paste(&text)["reason"], reason, "{status:?}");
            assert_eq!(
                before, previous,
                "{status:?}: the live file holds the line before"
            );
            previous = Some(text);
        }
        assert!(
            !temporary(&case).exists(),
            "the temporary name is renamed away"
        );
        case.finish(&[], &[]);
    }

    #[test]
    fn a_stale_temporary_file_of_another_mode_leaves_the_file_at_0600() {
        let case = Case::new("health-stale");
        let (mut file, _) = health(&case, no_stops());
        fs::write(temporary(&case), "a stale line\nand another\n").expect("a stale file");
        fs::set_permissions(temporary(&case), Permissions::from_mode(0o644)).expect("a mode");
        file.write(Status::Starting)
            .expect("a write over a stale file");
        assert_eq!(read(&case)["status"], "starting");
        assert_eq!(mode(&path(&case)), 0o600);
        assert_eq!(names(&listing(&case.tod())), ["health.json"]);
        case.finish(&[], &[]);
    }

    #[test]
    fn a_client_home_that_the_layout_would_refuse_leaves_each_write_of_the_health_file() {
        let case = Case::new("health-client");
        let (mut file, _) = health(&case, no_stops());
        let client = case.tod().join("client");
        fs::write(&client, "a file at the client's home").expect("a file");
        let rows = [
            (Status::Starting, "starting", serde_json::Value::Null),
            (Status::Healthy, "healthy", serde_json::Value::Null),
            (
                Status::Unhealthy(Reason::Stores),
                "unhealthy",
                "stores".into(),
            ),
        ];
        for (status, word, reason) in rows {
            file.write(status).expect("a write beside the file");
            assert_eq!(read(&case)["status"], word);
            assert_eq!(read(&case)["reason"], reason, "{word}");
        }
        fs::remove_file(&client).expect("the file is removed");
        case.finish(&[], &[]);
    }

    #[test]
    fn the_deployments_read_takes_the_file_and_a_file_of_two_lines_fails_the_paste() {
        let case = Case::new("health-read");
        let (mut file, _) = health(&case, no_stops());
        file.write(Status::Starting).expect("a write");
        file.write(Status::Healthy).expect("a write");
        assert_eq!(read(&case)["status"], "healthy");
        let line = fs::read_to_string(path(&case)).expect("the file reads");
        let pasted = [line.as_str(), line.as_str()]
            .concat()
            .lines()
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            serde_json::from_str::<serde_json::Value>(&pasted).is_err(),
            "the control fails the paste"
        );
        case.finish(&[], &[]);
    }

    #[test]
    fn a_status_out_of_order_is_refused_and_leaves_the_file() {
        let case = Case::new("health-order");
        let stopped = Arc::new(Mutex::new(0));
        let written = Arc::new(Mutex::new(Vec::new()));
        let (count, log) = (Arc::clone(&stopped), Arc::clone(&written));
        let stops: Stops = Arc::new(move |stop| {
            if let Stop::Written(_) | Stop::Cleared = stop {
                *locked(&count) += 1;
            }
            if let Stop::Written(status) = stop {
                locked(&log).push(status);
            }
        });
        let (mut file, _) = health(&case, stops.clone());
        let marker = temporary(&case);
        fs::write(&marker, "marker\n").expect("a stale temporary file");
        let stale = (identity(&marker), fs::read(&marker).expect("the marker"));
        let refuse = |file: &mut HealthFile, status: Status| {
            let refused = file.write(status).expect_err("a status out of order");
            assert_eq!(
                refused.kind(),
                std::io::ErrorKind::InvalidInput,
                "{status:?}"
            );
            assert_eq!(
                (identity(&marker), fs::read(&marker).expect("the marker")),
                stale
            );
        };
        for first in [Status::Healthy, Status::Unhealthy(Reason::Stores)] {
            refuse(&mut file, first);
            assert!(!path(&case).exists(), "{first:?}");
        }
        assert_eq!(*locked(&stopped), 0, "a refusal reaches no stop");
        let (mut healthy, _) = health(&case, stops.clone());
        healthy.write(Status::Starting).expect("a write");
        healthy.write(Status::Healthy).expect("a write");
        let mut writes = *locked(&stopped);
        fs::write(&marker, "marker\n").expect("a stale temporary file");
        let stale = (identity(&marker), fs::read(&marker).expect("the marker"));
        let live = (inode(&case), fs::read(path(&case)).expect("the file"));
        let refused = healthy
            .write(Status::Starting)
            .expect_err("starting after healthy");
        assert_eq!(refused.kind(), std::io::ErrorKind::InvalidInput);
        assert_eq!(
            (identity(&marker), fs::read(&marker).expect("the marker")),
            stale
        );
        assert_eq!(
            (inode(&case), fs::read(path(&case)).expect("the file")),
            live
        );
        assert_eq!(*locked(&stopped), writes, "a refusal reaches no stop");
        let direct = locked(&written).len();
        file.write(Status::Starting).expect("a write");
        file.write(Status::Unhealthy(Reason::Sink))
            .expect("a write");
        assert_eq!(read(&case)["reason"], "sink");
        writes = *locked(&stopped);
        fs::write(&marker, "marker\n").expect("a stale temporary file");
        let stale = (identity(&marker), fs::read(&marker).expect("the marker"));
        let before = (inode(&case), fs::read(path(&case)).expect("the file"));
        for late in [Status::Healthy, Status::Starting] {
            let refused = file.write(late).expect_err("a status out of order");
            assert_eq!(refused.kind(), std::io::ErrorKind::InvalidInput, "{late:?}");
            assert_eq!(
                (inode(&case), fs::read(path(&case)).expect("the file")),
                before
            );
            assert_eq!(
                (identity(&marker), fs::read(&marker).expect("the marker")),
                stale
            );
        }
        assert_eq!(*locked(&stopped), writes, "a refusal reaches no stop");
        assert_eq!(locked(&written).len() - direct, 2);
        assert_eq!(
            locked(&written)[direct..],
            [Status::Starting, Status::Unhealthy(Reason::Sink)]
        );
        let (mut again, _) = health(&case, no_stops());
        again
            .write(Status::Starting)
            .expect("a new start writes starting over the last file");
        assert_eq!(read(&case)["status"], "starting");
        case.finish(&[], &[]);
    }

    #[test]
    fn an_entry_that_appears_at_the_temporary_name_fails_the_write_and_is_left() {
        for published in [false, true] {
            let case = Case::new("health-cleared");
            let sentinel = case.dir().join("sentinel");
            fs::write(&sentinel, "kept\n").expect("a sentinel");
            let armed = Arc::new(Mutex::new(!published));
            let (link, target, arm) = (temporary(&case), sentinel.clone(), Arc::clone(&armed));
            let stops: Stops = Arc::new(move |stop| {
                if let Stop::Cleared = stop
                    && std::mem::take(&mut *locked(&arm))
                {
                    symlink(&target, &link).expect("a link at the temporary name");
                }
            });
            let (mut file, _) = health(&case, stops);
            let status = if published {
                file.write(Status::Starting).expect("a first write");
                *locked(&armed) = true;
                Status::Healthy
            } else {
                Status::Starting
            };
            let live = fs::read(path(&case))
                .ok()
                .map(|bytes| (inode(&case), bytes));
            let refused = file.write(status).expect_err("the write fails");
            assert_eq!(refused.kind(), std::io::ErrorKind::AlreadyExists);
            assert_eq!(fs::read(&sentinel).expect("the sentinel"), b"kept\n");
            assert_eq!(fs::read_link(temporary(&case)).expect("the link"), sentinel);
            if !published {
                assert!(!path(&case).exists(), "no line is placed");
            }
            let now = fs::read(path(&case))
                .ok()
                .map(|bytes| (inode(&case), bytes));
            assert_eq!(now, live, "{published}: the live line stands");
            file.write(status)
                .expect("the next write removes the entry");
            assert_eq!(read(&case)["status"], status.word());
            assert!(!temporary(&case).exists());
            assert_eq!(fs::read(&sentinel).expect("the sentinel"), b"kept\n");
            case.finish(&[sentinel], &[]);
        }
    }

    #[test]
    fn a_health_file_under_a_var_or_var_tod_that_is_a_link_or_open_to_others_is_refused() {
        for at in ["var", "var/tod"] {
            let case = Case::new("health-link");
            let outside = case.dir().join("outside");
            fs::create_dir_all(outside.join("tod")).expect("a usable tree outside");
            for dir in [outside.clone(), outside.join("tod")] {
                fs::set_permissions(&dir, Permissions::from_mode(0o700)).expect("a mode");
            }
            fs::write(outside.join("tod/health.json"), "kept\n").expect("a sentinel");
            if at == "var/tod" {
                DirBuilder::new()
                    .mode(0o700)
                    .create(case.dir().join("var"))
                    .expect("var");
            }
            let target = if at == "var" {
                outside.clone()
            } else {
                outside.join("tod")
            };
            symlink(&target, case.dir().join(at)).expect("a link");
            let before = (listing(&outside), listing(&outside.join("tod")));
            let parsed = args::parse(words(&LINE)).expect("the deployment's line");
            let clock = Arc::new(InMemoryClock::new(Timestamp::from_millis(START)));
            let layout = case.layout();
            let mut file = HealthFile::new(&layout, parsed.region().clone(), clock, no_stops());
            assert!(file.write(Status::Starting).is_err(), "{at}");
            assert_eq!(
                (listing(&outside), listing(&outside.join("tod"))),
                before,
                "{at}"
            );
            let sentinel = fs::read(outside.join("tod/health.json")).expect("the sentinel");
            assert_eq!(sentinel, b"kept\n", "{at}");
            let link = case.dir().join(at);
            let files = [link, outside.join("tod/health.json")];
            case.finish(&files, &[outside.join("tod"), outside]);
        }
        let case = Case::new("health-open");
        let tod = make_tod(&case);
        let before = listing(&tod);
        fs::set_permissions(&tod, Permissions::from_mode(0o777)).expect("a mode");
        let parsed = args::parse(words(&LINE)).expect("the deployment's line");
        let clock = Arc::new(InMemoryClock::new(Timestamp::from_millis(START)));
        let mut file = HealthFile::new(&case.layout(), parsed.region().clone(), clock, no_stops());
        assert!(file.write(Status::Starting).is_err(), "var/tod at 0777");
        assert_eq!(listing(&tod), before, "nothing is written");
        assert_eq!(names(&listing(&tod)), ["client"], "nothing is written");
        fs::set_permissions(&tod, Permissions::from_mode(0o700)).expect("a mode");
        file.write(Status::Starting)
            .expect("the control writes under a private var/tod");
        assert_eq!(read(&case)["status"], "starting");
        case.finish(&[], &[]);
    }

    #[test]
    fn the_document_holds_the_hosts_clock_and_the_span_of_a_store_ahead() {
        let case = Case::new("health-host");
        let (file, clock) = health(&case, no_stops());
        let figures = |at_ms| tod::serve::health::Figures {
            at_ms,
            paused: Some(false),
            leases_held: 0,
            state: "quiet",
            accepted: Some(0),
            pending: Some(0),
            oldest_pending_age_ms: None,
            append_failure_kind: None,
            append_failure_age_ms: None,
            unread: Some(0),
            pending_after_ms: Some(60_000),
            old_work: at_ms.map(|_| false),
            refused_direct: 0,
            refused_verified: 0,
            passes: 0,
        };
        let read = |at_ms| {
            let document = file.document(&figures(at_ms));
            let value: serde_json::Value =
                serde_json::from_slice(document.bytes()).expect("the document parses");
            let member = |name: &str| {
                let held = value.get(name).cloned();
                held.unwrap_or_else(|| panic!("the document holds no member {name}"))
            };
            (member("host_ms"), member("store_ahead_ms"))
        };
        assert_eq!(
            read(Some(START + 60_007)),
            ((START + 7).into(), 60_000.into())
        );
        assert_eq!(
            read(Some(START + 3)),
            ((START + 7).into(), 0.into()),
            "a store behind the host"
        );
        assert_eq!(read(None), ((START + 7).into(), serde_json::Value::Null));
        clock.advance(1_000);
        assert_eq!(
            read(Some(START + 60_007)),
            ((START + 1_007).into(), 59_000.into()),
            "the host's clock read at the document"
        );
        case.finish(&[], &[]);
    }

    #[test]
    fn a_progress_line_is_written_for_a_higher_tenth_alone_and_only_under_starting() {
        use serde_json::Value;
        let case = Case::new("health-walked");
        let armed = Arc::new(Mutex::new(false));
        let (planted, arm) = (temporary(&case), Arc::clone(&armed));
        let stops: Stops = Arc::new(move |stop| {
            if let Stop::Cleared = stop
                && std::mem::take(&mut *locked(&arm))
            {
                fs::write(&planted, "planted\n").expect("an entry at the temporary name");
            }
        });
        let (mut file, clock) = health(&case, stops);
        #[cfg(target_os = "linux")]
        let kept = || {
            let tod = fs::canonicalize(case.tod()).expect("var/tod resolves");
            let held = fs::read_dir("/proc/self/fd").expect("the process's descriptors");
            let held = held.filter_map(|entry| fs::read_link(entry.ok()?.path()).ok());
            held.filter(|target| *target == tod).count()
        };
        let figures = tod::serve::health::Figures {
            at_ms: None,
            paused: Some(false),
            leases_held: 0,
            state: "quiet",
            accepted: Some(0),
            pending: Some(0),
            oldest_pending_age_ms: None,
            append_failure_kind: None,
            append_failure_age_ms: None,
            unread: Some(0),
            pending_after_ms: Some(60_000),
            old_work: None,
            refused_direct: 0,
            refused_verified: 0,
            passes: 0,
        };
        let pair = |value: &Value| (value["status"].clone(), value["reason"].clone());
        let both = |file: &HealthFile| {
            let document = serde_json::from_slice(file.document(&figures).bytes());
            (
                pair(&read(&case)),
                pair(&document.expect("the document parses")),
            )
        };
        let starting = |reason: &str| (Value::from("starting"), Value::from(reason));
        let null = (Value::from("starting"), Value::Null);
        file.walked(1, 2);
        assert_eq!(listing(&case.tod()), Vec::new(), "ahead of the first write");
        file.write(Status::Starting).expect("a write of starting");
        assert_eq!(both(&file), (null.clone(), null));
        let before = inode(&case);
        file.walked(0, 0);
        assert_eq!(inode(&case), before, "an empty range");
        clock.advance(1_000);
        file.walked(0, 5);
        assert_ne!(inode(&case), before, "a new file");
        let text = fs::read_to_string(path(&case)).expect("the health file reads");
        assert_eq!(pair(&paste(&text)), starting("spool-check-0-of-10"));
        assert_eq!(members(&text), KEYS.len(), "{text}");
        let value = paste(&text);
        let keys = ["v", "at_ms", "started_at_ms", "pid", "mode", "region"];
        let others = Value::from(keys.map(|key| value[key].clone()).to_vec());
        let id = std::process::id();
        let held = serde_json::json!([1, START + 1_007, START + 7, id, "shadow", "test-1"]);
        assert_eq!(others, held, "the members at the clock of this write");
        assert_eq!(mode(&path(&case)), 0o600);
        let before = inode(&case);
        file.walked(0, 5);
        assert_eq!(inode(&case), before, "the same tenth");
        file.walked(1, 5);
        assert_ne!(inode(&case), before, "a higher tenth");
        let two = starting("spool-check-2-of-10");
        assert_eq!(both(&file), (two.clone(), two.clone()));
        #[cfg(target_os = "linux")]
        assert_eq!(kept(), 1, "the kept descriptor behind a progress write");
        let before = (
            inode(&case),
            fs::read(path(&case)).expect("the health file"),
        );
        *locked(&armed) = true;
        file.walked(2, 5);
        let after = (
            inode(&case),
            fs::read(path(&case)).expect("the health file"),
        );
        assert_eq!(after, before, "a failed write leaves the last file");
        assert_eq!(both(&file), (two.clone(), two), "the last successful write");
        #[cfg(target_os = "linux")]
        assert_eq!(kept(), 1, "the kept descriptor behind a failed create");
        file.walked(2, 5);
        assert_eq!(inode(&case), before.0, "a tenth already tried");
        let left = fs::read(temporary(&case)).expect("the planted entry");
        assert_eq!(left, b"planted\n", "no write removed the planted entry");
        file.walked(3, 5);
        assert_ne!(
            inode(&case),
            before.0,
            "a higher tenth over the planted entry"
        );
        assert_eq!(pair(&read(&case)), starting("spool-check-6-of-10"));
        assert_eq!(names(&listing(&case.tod())), ["health.json"]);
        let before = inode(&case);
        file.walked(1, 5);
        assert_eq!(inode(&case), before, "a lower tenth");
        file.write(Status::Starting).expect("a repeated status");
        assert_eq!(inode(&case), before, "a repeated status");
        file.write(Status::Healthy).expect("a write of healthy");
        let healthy = (Value::from("healthy"), Value::Null);
        let no_time = ("degraded".into(), "store_clock_unreadable".into());
        let healthy = (healthy, no_time);
        assert_eq!(both(&file), healthy);
        let before = inode(&case);
        file.walked(5, 5);
        assert_eq!(inode(&case), before, "behind healthy");
        assert_eq!(both(&file), healthy);
        drop(file);
        let rows = [
            (30, 31, 9),
            (6, 5, 10),
            (128, 5, 10),
            (u64::MAX, 1, 10),
            (u64::MAX, u64::MAX - 1, 10),
        ];
        for (done, of, tenth) in rows {
            let (mut file, _) = health(&case, no_stops());
            file.write(Status::Starting).expect("a write of starting");
            file.walked(done, of);
            let reason = format!("spool-check-{tenth}-of-10");
            assert_eq!(pair(&read(&case)), starting(&reason), "{done} of {of}");
        }
        let (mut file, _) = health(&case, no_stops());
        file.write(Status::Starting).expect("a write of starting");
        file.walked(1, 5);
        let refused = Status::Unhealthy(Reason::Spool);
        file.write(refused).expect("a write of unhealthy");
        let unhealthy = (Value::from("unhealthy"), Value::from("spool"));
        assert_eq!(both(&file), (unhealthy.clone(), unhealthy.clone()));
        let before = inode(&case);
        file.walked(5, 5);
        assert_eq!(inode(&case), before, "behind unhealthy");
        assert_eq!(both(&file), (unhealthy.clone(), unhealthy));
        drop(file);
        let calls = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&calls);
        let stops: Stops = Arc::new(move |stop| locked(&log).push(format!("{stop:?}")));
        let (mut file, _) = health(&case, stops);
        file.write(Status::Starting).expect("a write of starting");
        file.stage();
        let next = case.tod().join("health.json.next");
        let pin = fs::File::open(&next).expect("the staged file");
        let staged = identity(&next);
        locked(&calls).clear();
        file.walked(0, 5);
        assert_eq!(*locked(&calls), ["Cleared"], "one stop point");
        assert_eq!(identity(&next), staged, "the staged file keeps its name");
        assert_ne!(identity(&path(&case)), staged, "the progress line");
        assert_eq!(pair(&read(&case)), starting("spool-check-0-of-10"));
        file.walked(0, 5);
        assert_eq!(*locked(&calls), ["Cleared"], "a tenth already tried");
        file.write(Status::Healthy).expect("a write of healthy");
        assert_eq!(identity(&path(&case)), staged, "the staged file");
        drop((pin, file));
        case.finish(&[], &[]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_create_that_fails_takes_the_kept_descriptor_again() {
        let case = Case::new("health-kept");
        let armed = Arc::new(Mutex::new(false));
        let (planted, arm) = (temporary(&case), Arc::clone(&armed));
        let stops: Stops = Arc::new(move |stop| {
            if let Stop::Cleared = stop
                && std::mem::take(&mut *locked(&arm))
            {
                fs::write(&planted, "planted\n").expect("an entry at the temporary name");
            }
        });
        let (mut file, _) = health(&case, stops);
        let tod = fs::canonicalize(case.tod()).expect("var/tod resolves");
        let kept = || {
            let held = fs::read_dir("/proc/self/fd").expect("the process's descriptors");
            let held = held.filter_map(|entry| fs::read_link(entry.ok()?.path()).ok());
            held.filter(|target| *target == tod).count()
        };
        file.write(Status::Starting).expect("a first write");
        assert_eq!(kept(), 1, "the kept descriptor behind a write");
        *locked(&armed) = true;
        let refused = file.write(Status::Healthy).expect_err("the create fails");
        assert_eq!(refused.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(kept(), 1, "the kept descriptor behind a failed create");
        assert_eq!(read(&case)["status"], "starting");
        fs::remove_file(temporary(&case)).expect("the planted entry is removed");
        file.write(Status::Healthy).expect("the same change again");
        assert_eq!(read(&case)["status"], "healthy");
        assert_eq!(kept(), 1, "the kept descriptor behind the second write");
        case.finish(&[], &[]);
    }

    #[test]
    fn a_failed_staging_names_itself_in_a_failed_write_and_a_removed_staged_name_stages_nothing() {
        let planting = |case: &Case| {
            let armed = Arc::new(Mutex::new(false));
            let (planted, arm) = (temporary(case), Arc::clone(&armed));
            let stops: Stops = Arc::new(move |stop| {
                if let Stop::Cleared = stop
                    && std::mem::take(&mut *locked(&arm))
                {
                    fs::write(&planted, "planted\n").expect("an entry at the temporary name");
                }
            });
            (stops, armed)
        };
        let refusal = |case: &Case| {
            fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(temporary(case))
                .expect_err("a create over the planted entry fails")
        };
        let case = Case::new("health-unstaged");
        let (stops, armed) = planting(&case);
        let (mut file, _) = health(&case, stops);
        file.write(Status::Starting).expect("a first write");
        let next = case.tod().join("health.json.next");
        fs::create_dir(&next).expect("a directory at the staged name");
        file.stage();
        *locked(&armed) = true;
        let refused = file.write(Status::Healthy).expect_err("the create fails");
        let removal = fs::remove_file(&next).expect_err("a removal of the directory fails");
        let create = refusal(&case);
        let clause = format!("{create}: no file was staged ahead of this write: {removal}");
        assert_eq!(refused.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(refused.to_string(), clause);
        assert_eq!(read(&case)["status"], "starting");
        fs::remove_file(temporary(&case)).expect("the planted entry is removed");
        fs::remove_dir(&next).expect("the planted directory is removed");
        file.write(Status::Healthy).expect("the same change again");
        assert_eq!(read(&case)["status"], "healthy");
        assert_eq!(names(&listing(&case.tod())), ["health.json"]);
        *locked(&armed) = true;
        let unhealthy = Status::Unhealthy(Reason::Stores);
        let refused = file.write(unhealthy).expect_err("a later create fails");
        assert_eq!(refused.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(
            refused.to_string(),
            clause,
            "the staging's error stays held"
        );
        fs::write(&next, "another\n").expect("a file at the staged name");
        drop(file);
        let kept = fs::read_to_string(&next).expect("the file at the staged name");
        assert_eq!(kept, "another\n", "a drop behind a failed staging");
        fs::remove_file(&next).expect("the file is removed");
        case.finish(&[], &[]);
        let case = Case::new("health-unlinked");
        let (stops, armed) = planting(&case);
        let (mut file, _) = health(&case, stops);
        file.write(Status::Starting).expect("a first write");
        file.stage();
        let next = case.tod().join("health.json.next");
        let pin = fs::File::open(&next).expect("the staged file");
        fs::remove_file(&next).expect("the staged name is removed");
        file.write(Status::Healthy)
            .expect("a write behind the removed name");
        #[cfg(target_os = "linux")]
        assert_eq!(
            holding(&pin),
            1,
            "the write behind a removed name closes the staged file"
        );
        drop(pin);
        assert_eq!(read(&case)["status"], "healthy");
        assert_eq!(names(&listing(&case.tod())), ["health.json"]);
        *locked(&armed) = true;
        let refused = file.write(unhealthy).expect_err("a later create fails");
        assert_eq!(refused.to_string(), refusal(&case).to_string(), "no clause");
        file.stage();
        let pin = fs::File::open(&next).expect("the staged file");
        *locked(&armed) = true;
        let refused = file.write(unhealthy).expect_err("the link fails");
        #[cfg(target_os = "linux")]
        assert_eq!(holding(&pin), 1, "a refused link closes the staged file");
        drop(pin);
        let link = fs::hard_link(path(&case), temporary(&case)).expect_err("a refused link");
        assert_eq!(
            (refused.kind(), refused.to_string()),
            (std::io::ErrorKind::AlreadyExists, link.to_string())
        );
        let listed = names(&listing(&case.tod())).join(",");
        assert_eq!(
            listed, "health.json,health.json.new",
            "the staged name is removed"
        );
        let planted = fs::read_to_string(temporary(&case)).expect("the planted entry");
        assert_eq!(
            (planted.as_str(), read(&case)["status"].as_str()),
            ("planted\n", Some("healthy"))
        );
        fs::write(&next, "another\n").expect("a file at the staged name");
        drop(file);
        let kept = fs::read_to_string(&next).expect("the file at the staged name");
        assert_eq!(kept, "another\n", "a drop with nothing staged");
        fs::remove_file(&next).expect("the file is removed");
        case.finish(&[], &[]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_second_staging_takes_the_slot_of_the_staged_file_it_replaces() {
        let case = Case::new("health-restaged");
        let (mut file, _) = health(&case, no_stops());
        file.write(Status::Starting).expect("a first write");
        let next = fs::canonicalize(case.tod()).expect("var/tod resolves");
        let next = next.join("health.json.next");
        let slots = || {
            let held = fs::read_dir("/proc/self/fd").expect("the process's descriptors");
            let held = held.filter_map(|entry| {
                let entry = entry.ok()?;
                (fs::read_link(entry.path()).ok()? == next).then(|| entry.file_name())
            });
            held.collect::<Vec<_>>()
        };
        file.stage();
        let first = slots();
        assert_eq!(first.len(), 1, "one descriptor of the staged file");
        let pin = fs::File::open(&next).expect("the first staged file");
        file.stage();
        assert_eq!(
            slots(),
            first,
            "the second staging reuses the slot of the first"
        );
        let pinned = pin.metadata().expect("the first staged file");
        assert_eq!(
            pinned.nlink(),
            0,
            "the second staging removes the first's name"
        );
        let staged = fs::symlink_metadata(&next).expect("a staged file").ino();
        assert_ne!(staged, pinned.ino(), "the second staging makes a new file");
        file.write(Status::Healthy).expect("a staged write");
        assert_eq!(
            inode(&case),
            staged,
            "the write fills the second staged file"
        );
        assert_eq!(read(&case)["status"], "healthy");
        drop(file);
        case.finish(&[], &[]);
    }

    fn replace_the_staged_name(case: &Case) -> PathBuf {
        let (other, next) = (
            case.tod().join("other"),
            case.tod().join("health.json.next"),
        );
        fs::write(&other, "other\n").expect("another file");
        fs::set_permissions(&other, Permissions::from_mode(0o644)).expect("another mode");
        fs::rename(&other, &next).expect("the staged name is replaced");
        next
    }

    #[test]
    fn a_staged_write_over_a_replaced_staged_name_fails_and_leaves_the_health_file() {
        let case = Case::new("health-replaced");
        let (mut file, _) = health(&case, no_stops());
        file.write(Status::Starting).expect("a first write");
        file.stage();
        let stood = (
            inode(&case),
            fs::read(path(&case)).expect("the health file"),
        );
        replace_the_staged_name(&case);
        let refused = file.write(Status::Healthy).expect_err("the write fails");
        assert_eq!(refused.to_string(), "the staged name names another file");
        let stands = (
            inode(&case),
            fs::read(path(&case)).expect("the health file"),
        );
        assert_eq!(
            stands, stood,
            "the health file keeps its inode and its bytes"
        );
        assert_eq!(names(&listing(&case.tod())), ["health.json"]);
        file.write(Status::Healthy).expect("the same change again");
        assert_eq!(read(&case)["status"], "healthy");
        drop(file);
        case.finish(&[], &[]);
    }

    #[test]
    fn a_drop_leaves_a_file_that_replaced_the_staged_name() {
        let case = Case::new("health-replaced-drop");
        let (mut file, _) = health(&case, no_stops());
        file.write(Status::Starting).expect("a first write");
        file.stage();
        let staged = identity(&case.tod().join("health.json.next"));
        let made =
            fs::symlink_metadata(case.tod().join("health.json.next")).expect("a staged file");
        assert_eq!(
            (made.mode() & 0o7777, made.len()),
            (0o600, 0),
            "the staged file is empty at mode 0600"
        );
        #[cfg(target_os = "linux")]
        assert_eq!(holders(staged), 1, "the value holds the staged file");
        let next = replace_the_staged_name(&case);
        assert_ne!(
            identity(&next),
            staged,
            "another file stands at the staged name"
        );
        drop(file);
        let kept = fs::read_to_string(&next).expect("the replacement survives");
        assert_eq!(kept, "other\n");
        fs::remove_file(&next).expect("the replacement is removed");
        case.finish(&[], &[]);
    }

    fn identity(path: &Path) -> (u64, u64) {
        let found = fs::symlink_metadata(path).expect("an entry at the name");
        (found.dev(), found.ino())
    }

    #[cfg(target_os = "linux")]
    fn holders(identity: (u64, u64)) -> usize {
        let table = fs::read_dir("/proc/self/fd").expect("the process's descriptors");
        let held = table.filter_map(|entry| fs::metadata(entry.ok()?.path()).ok());
        held.filter(|found| (found.dev(), found.ino()) == identity)
            .count()
    }

    #[cfg(target_os = "linux")]
    fn holding(file: &fs::File) -> usize {
        let found = file.metadata().expect("the held file");
        holders((found.dev(), found.ino()))
    }

    #[test]
    fn a_staged_write_over_bytes_put_into_the_staged_file_publishes_one_line_at_mode_0600() {
        let case = Case::new("health-filled");
        let (mut file, _) = health(&case, no_stops());
        file.write(Status::Starting).expect("a first write");
        file.stage();
        let next = case.tod().join("health.json.next");
        let staged = identity(&next);
        let long = "x".repeat(1024);
        fs::write(&next, format!("{long}\n{long}\n")).expect("bytes put into the staged file");
        fs::set_permissions(&next, Permissions::from_mode(0o644)).expect("another mode");
        assert_eq!(identity(&next), staged, "the staged file keeps its inode");
        file.write(Status::Healthy).expect("a staged write");
        assert_eq!(
            identity(&path(&case)),
            staged,
            "the write fills the staged file"
        );
        let published = fs::read_to_string(path(&case)).expect("the health file");
        let (line, rest) = published.split_once('\n').expect("a line end");
        assert_eq!(rest, "", "the health file holds one line alone");
        let value: serde_json::Value = serde_json::from_str(line).expect("the line parses");
        assert_eq!(
            (value["status"].as_str(), value["reason"].clone()),
            (Some("healthy"), serde_json::Value::Null)
        );
        assert_eq!(mode(&path(&case)), 0o600);
        drop(file);
        case.finish(&[], &[]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_staged_write_whose_rename_fails_closes_its_staged_file_and_stages_nothing() {
        let case = Case::new("health-rename-refused");
        let armed = Arc::new(Mutex::new(false));
        let (planted, arm) = (path(&case), Arc::clone(&armed));
        let stops: Stops = Arc::new(move |stop| {
            if let Stop::Written(_) = stop
                && std::mem::take(&mut *locked(&arm))
            {
                let tod = planted.parent().expect("var/tod");
                assert_eq!(
                    names(&listing(tod)),
                    ["health.json", "health.json.new"],
                    "the staged name is removed ahead of the write's stop point"
                );
                fs::remove_file(&planted).expect("the health file is removed");
                fs::create_dir(&planted).expect("a directory at the health file's name");
            }
        });
        let (mut file, _) = health(&case, stops);
        file.write(Status::Starting).expect("a first write");
        file.stage();
        let staged = identity(&case.tod().join("health.json.next"));
        assert_eq!(holders(staged), 1, "the value holds the staged file");
        *locked(&armed) = true;
        let refused = file.write(Status::Healthy).expect_err("the rename fails");
        let rename = fs::rename(temporary(&case), path(&case)).expect_err("a refused rename");
        assert_eq!(
            (refused.kind(), refused.to_string()),
            (rename.kind(), rename.to_string())
        );
        assert_eq!(
            holders(staged),
            0,
            "the failed write closes the staged file"
        );
        assert_eq!(
            names(&listing(&case.tod())),
            ["health.json", "health.json.new"],
            "nothing is staged behind a failed rename"
        );
        fs::remove_dir(path(&case)).expect("the planted directory is removed");
        file.write(Status::Healthy).expect("the same change again");
        assert_eq!(read(&case)["status"], "healthy");
        assert_eq!(names(&listing(&case.tod())), ["health.json"]);
        drop(file);
        case.finish(&[], &[]);
    }

    fn link_the_staged_name(case: &Case) -> (PathBuf, PathBuf) {
        let (other, next) = (
            case.tod().join("other"),
            case.tod().join("health.json.next"),
        );
        fs::hard_link(&next, &other).expect("a second name of the staged file");
        fs::remove_file(&next).expect("the staged name is removed");
        symlink(&other, &next).expect("a symlink at the staged name");
        (other, next)
    }

    #[test]
    fn a_staged_write_over_a_symlink_to_the_staged_file_fails_and_leaves_the_health_file() {
        let case = Case::new("health-symlinked");
        let (mut file, _) = health(&case, no_stops());
        file.write(Status::Starting).expect("a first write");
        file.stage();
        let stood = (
            identity(&path(&case)),
            fs::read(path(&case)).expect("the health file"),
        );
        let (other, _) = link_the_staged_name(&case);
        let refused = file.write(Status::Healthy).expect_err("the write fails");
        assert_eq!(
            (refused.kind(), refused.to_string().as_str()),
            (
                std::io::ErrorKind::Other,
                "the staged name names another file"
            )
        );
        let stands = (
            identity(&path(&case)),
            fs::read(path(&case)).expect("the health file"),
        );
        assert_eq!(
            stands, stood,
            "the health file keeps its inode and its bytes"
        );
        assert_eq!(names(&listing(&case.tod())), ["health.json", "other"]);
        let filled = fs::read_to_string(&other).expect("the staged file's second name");
        assert_eq!(filled, "", "no line goes into the staged file");
        file.write(Status::Healthy).expect("the same change again");
        assert_eq!(read(&case)["status"], "healthy");
        drop(file);
        fs::remove_file(&other).expect("the second name is removed");
        case.finish(&[], &[]);
    }

    #[test]
    fn a_drop_leaves_a_symlink_that_replaced_the_staged_name() {
        let case = Case::new("health-symlinked-drop");
        let (mut file, _) = health(&case, no_stops());
        file.write(Status::Starting).expect("a first write");
        file.stage();
        let (other, next) = link_the_staged_name(&case);
        drop(file);
        assert_eq!(fs::read_link(&next).expect("the symlink survives"), other);
        fs::remove_file(&next).expect("the symlink is removed");
        fs::remove_file(&other).expect("the second name is removed");
        case.finish(&[], &[]);
    }

    #[cfg(all(
        target_os = "linux",
        any(
            target_arch = "aarch64",
            target_arch = "arm",
            target_arch = "x86",
            target_arch = "x86_64",
            target_arch = "riscv64"
        )
    ))]
    #[test]
    fn the_status_reads_the_health_file_beside_its_data_directory() {
        use std::os::unix::fs::OpenOptionsExt;
        use tod::operator::{LastWord, Process};
        use tod::serve::health::beside;
        let case = Case::new("health-beside");
        let (mut file, _) = health(&case, no_stops());
        let data = case.data();
        fs::create_dir(&data).expect("a directory data");
        assert_eq!(beside(&data), None, "a root with no file");
        file.write(Status::Starting).expect("a write");
        file.write(Status::Unhealthy(Reason::Spool))
            .expect("a write");
        let word = |status: &str, reason: Option<&str>, pid, process| LastWord {
            status: Some(status.to_owned()),
            reason: reason.map(str::to_owned),
            pid: Some(pid),
            process,
            at_ms: Some(START + 7),
        };
        let own = std::process::id();
        let unhealthy = word("unhealthy", Some("spool"), own, Process::Live);
        assert_eq!(beside(&data), Some(unhealthy.clone()));
        assert_eq!(
            beside(&case.dir().join("var/tod/./data/")),
            Some(unhealthy),
            "the resolved name"
        );
        assert_eq!(beside(case.dir()), None, "a root that is no data directory");
        assert_eq!(beside(&case.tod()), None, "var/tod itself");
        let client = case.tod().join("client");
        fs::create_dir(&client).expect("a directory beside data");
        assert_eq!(beside(&client), None, "a directory beside data");
        let other = case.dir().join("other");
        fs::create_dir_all(other.join("data")).expect("a directory data outside var/tod");
        fs::copy(path(&case), other.join("health.json")).expect("a health file beside it");
        assert_eq!(
            beside(&other.join("data")),
            None,
            "a directory data outside var/tod"
        );
        let mut reaped = std::process::Command::new("true").spawn().expect("a child");
        let gone = reaped.id();
        assert!(reaped.wait().expect("the child is reaped").success());
        let line = |pid: u32| {
            format!(
                "{{\"v\":1,\"status\":\"healthy\",\"reason\":null,\"at_ms\":{},\"started_at_ms\":1,\"pid\":{pid},\"mode\":\"shadow\",\"region\":\"test-1\"}}\n",
                START + 7
            )
        };
        fs::write(path(&case), line(gone)).expect("a line by hand");
        assert_eq!(
            beside(&data),
            Some(word("healthy", None, gone, Process::Gone))
        );
        let dashes = Some(LastWord::default());
        fs::write(path(&case), line(own).repeat(2)).expect("a file of two lines");
        assert_eq!(beside(&data), dashes, "a file of two lines");
        let split = line(own).replacen(",\"reason\"", ",\n\"reason\"", 1);
        fs::write(path(&case), split).expect("one object over two lines");
        assert_eq!(beside(&data), dashes, "one object over two lines");
        let long = format!("{}{}", " ".repeat(4_096), line(own));
        fs::write(path(&case), long).expect("a long file");
        assert_eq!(beside(&data), dashes, "a file past 4,096 bytes");
        let target = case.dir().join("target.json");
        fs::write(&target, line(own)).expect("a regular file");
        fs::remove_file(path(&case)).expect("the file is removed");
        symlink(&target, path(&case)).expect("a link at the file's name");
        assert_eq!(beside(&data), dashes, "a link to a regular file");
        fs::remove_file(path(&case)).expect("the link is removed");
        symlink(case.dir().join("absent.json"), path(&case)).expect("a link to no entry");
        assert_eq!(beside(&data), dashes, "a link to an absent target");
        fs::remove_file(path(&case)).expect("the link is removed");
        fs::create_dir(path(&case)).expect("a directory at the file's name");
        assert_eq!(beside(&data), dashes, "a directory at the file's name");
        fs::remove_dir(path(&case)).expect("the directory is removed");
        super::sv_05_setup_acts_by_what_it_finds::make_pipe(&path(&case));
        assert_eq!(beside(&data), dashes, "a named pipe with no writer");
        fs::set_permissions(path(&case), Permissions::from_mode(0o600))
            .expect("the pipe takes a writer");
        let reader = fs::OpenOptions::new()
            .read(true)
            .custom_flags(0o4000)
            .open(path(&case))
            .expect("a reader that keeps the pipe's bytes");
        fs::write(path(&case), line(own)).expect("a line into the pipe");
        assert_eq!(beside(&data), dashes, "a named pipe that holds a line");
        drop(reader);
        fs::remove_file(path(&case)).expect("the pipe is removed");
        let padded = |size: usize| {
            let line = line(own);
            format!("{}{line}", " ".repeat(size - line.len()))
        };
        fs::write(path(&case), padded(4_096)).expect("a file of 4,096 bytes");
        assert_eq!(
            beside(&data),
            Some(word("healthy", None, own, Process::Live)),
            "a file of 4,096 bytes"
        );
        fs::write(path(&case), padded(4_096) + " ").expect("a file of 4,097 bytes");
        assert_eq!(beside(&data), dashes, "a file of 4,097 bytes");
        let refused = [
            (
                "no pid",
                line(own).replacen(&format!(",\"pid\":{own}"), "", 1),
            ),
            ("no reason", line(own).replacen("\"reason\":null,", "", 1)),
            (
                "no status",
                line(own).replacen("\"status\":\"healthy\",", "", 1),
            ),
            (
                "no at_ms",
                line(own).replacen(&format!("\"at_ms\":{},", START + 7), "", 1),
            ),
            ("no v", line(own).replacen("\"v\":1,", "", 1)),
            ("no final newline", line(own).trim_end().to_owned()),
            ("v 2", line(own).replacen("\"v\":1,", "\"v\":2,", 1)),
            (
                "an array",
                format!("[1,\"healthy\",null,{},{own}]\n", START + 7),
            ),
        ];
        for (name, text) in refused {
            fs::write(path(&case), text).expect("a line by hand");
            assert_eq!(beside(&data), dashes, "{name}");
        }
        fs::write(path(&case), line(own)).expect("a control line");
        assert_eq!(
            beside(&data),
            Some(word("healthy", None, own, Process::Live)),
            "the control"
        );
        let health = other.join("health.json");
        case.finish(&[target, health], &[data, other.join("data"), other]);
    }
}

mod cq_17_one_lock_a_directory_at_a_time {
    use super::*;
    use std::io::ErrorKind;
    use tod::stores::{self, Unlocked};

    #[test]
    fn a_lock_is_exclusive_until_it_drops_follows_its_directory_across_a_rename_and_answers_the_open_s_error()
     {
        let case = Case::new("lock-rules");
        let (dir, moved) = (case.dir().join("held"), case.dir().join("moved"));
        fs::create_dir(&dir).expect("a directory");
        let first = stores::lock(&dir).expect("the first lock");
        assert_eq!(
            stores::lock(&dir).err(),
            Some(Unlocked::Held),
            "a second ask"
        );
        drop(first);
        let again = stores::lock(&dir).expect("the lock is given once the first dropped");
        fs::rename(&dir, &moved).expect("the directory moves");
        assert_eq!(
            stores::lock(&moved).err(),
            Some(Unlocked::Held),
            "the lock stands across the rename"
        );
        let alias = case.dir().join("alias");
        symlink(&moved, &alias).expect("a link to the moved directory");
        assert_eq!(
            stores::lock(&alias).err(),
            Some(Unlocked::Held),
            "a link's lock is its target's"
        );
        drop(again);
        let through = stores::lock(&alias).expect("a free directory's lock through a link");
        assert_eq!(
            stores::lock(&moved).err(),
            Some(Unlocked::Held),
            "the lock through the link holds the directory"
        );
        drop(through);
        drop(stores::lock(&moved).expect("the moved directory's lock once the holder dropped"));
        let (absent, file) = (case.dir().join("absent"), case.dir().join("file"));
        fs::write(&file, "x").expect("a regular file");
        assert_eq!(
            stores::lock(Path::new("")).err(),
            Some(Unlocked::Failed(ErrorKind::InvalidInput)),
            "the empty path does not resolve"
        );
        assert_eq!(
            stores::lock(&absent).err(),
            Some(Unlocked::Failed(ErrorKind::NotFound))
        );
        assert_eq!(
            stores::lock(&file).err(),
            Some(Unlocked::Failed(ErrorKind::NotADirectory))
        );
        case.finish(&[file, alias], &[moved]);
    }

    #[test]
    fn a_lock_that_asks_again_pauses_only_behind_a_held_lock() {
        let case = Case::new("lock-again");
        let (dir, file) = (case.dir().join("held"), case.dir().join("file"));
        fs::create_dir(&dir).expect("a directory");
        fs::write(&file, "x").expect("a regular file");
        let first = stores::lock(&dir).expect("the first lock");
        let (held, mut pauses) = (Some(Unlocked::Held), 0);
        let once = stores::lock_within(&dir, 0, || pauses += 1).err();
        assert_eq!((once, pauses), (held, 0), "no further try");
        let twice = stores::lock_within(&dir, 2, || pauses += 1).err();
        assert_eq!((twice, pauses), (held, 2), "two further tries");
        let failed = stores::lock_within(&file, 2, || pauses += 1).err();
        let refused = Some(Unlocked::Failed(ErrorKind::NotADirectory));
        assert_eq!((failed, pauses), (refused, 2), "no directory");
        let (mut first, mut asked) = (Some(first), 0);
        let last = stores::lock_within(&dir, 1, || drop((asked += 1, first.take())));
        let last = last.expect("the ask behind the last pause takes the lock");
        assert_eq!(asked, 1, "one pause behind the held lock");
        assert_eq!(stores::lock(&dir).err(), held, "the last ask won");
        drop(last);
        drop(stores::lock_within(&dir, 2, || pauses += 1).expect("a free lock"));
        assert_eq!(pauses, 2, "a free lock takes no pause");
        case.finish(&[file], &[dir]);
    }

    #[test]
    fn a_lock_won_behind_a_pause_stands_only_where_its_name_still_names_its_directory() {
        let case = Case::new("lock-named");
        let [dir, other, gone] = ["held", "other", "gone"].map(|name| case.dir().join(name));
        let missing = Some(Unlocked::Failed(ErrorKind::NotFound));
        fs::create_dir(&dir).expect("a directory");
        fs::create_dir(&other).expect("another directory");
        let mut word = stores::lock(&dir).ok();
        let swap = || {
            drop(word.take().expect("the held lock"));
            fs::rename(&dir, &gone).expect("the held directory moves away");
            fs::rename(&other, &dir).expect("another directory takes the name");
        };
        let swapped = stores::lock_within(&dir, 1, swap).err();
        assert_eq!(swapped, missing, "the name denotes another directory");
        let mut word = stores::lock(&dir).ok();
        let leave = || {
            drop(word.take().expect("the held lock"));
            fs::rename(&dir, &other).expect("the held directory moves away");
        };
        let left = stores::lock_within(&dir, 1, leave).err();
        assert_eq!(left, missing, "the name denotes no directory");
        case.finish(&[], &[gone, other]);
    }
}

mod the_host_reads {
    #[cfg(target_os = "linux")]
    use super::*;
    use tod::serve::host::{mask, mount_type};

    fn dev(major: u64, minor: u64) -> u64 {
        ((major & 0xffff_f000) << 32)
            | ((major & 0xfff) << 8)
            | ((minor & 0xffff_ff00) << 12)
            | (minor & 0xff)
    }

    fn line(device: &str, behind: &str) -> String {
        format!("29 1 {device} / /srv/tod rw,noatime shared:1{behind}")
    }

    #[test]
    fn the_lines_of_the_device_of_the_directory_alone_give_its_type() {
        let ours = |behind: &str| line("259:1", behind);
        let xfs = ours(" - xfs /dev/nvme0n1p1 rw,attr2");
        let bind = line("259:1", " master:3 - xfs /dev/nvme0n1p1 rw");
        let odd = line("8:1", " no separator");
        let rows = [
            (xfs.clone(), Some("xfs"), "a line of the device"),
            (
                ours(" - ext4 /dev/nvme0n1p1 rw"),
                Some("ext4"),
                "another type",
            ),
            (
                line("259:10", " - xfs /dev/nvme0n1p2 rw"),
                None,
                "no line of the device",
            ),
            (format!("{xfs}\n{}", ours(" xfs rw")), None, "no separator"),
            (
                format!("{xfs}\n{}", ours(" - ")),
                None,
                "no type behind the separator",
            ),
            (format!("{xfs}\n{bind}"), Some("xfs"), "two lines, one type"),
            (
                format!("{xfs}\n{}", ours(" - ext4 x rw")),
                None,
                "two types",
            ),
            (
                format!("odd\n{odd}\n{xfs}"),
                Some("xfs"),
                "odd lines of another device",
            ),
            (
                ours(" - xfs - rw"),
                Some("xfs"),
                "a source that reads as a second separator",
            ),
            (String::new(), None, "an empty table"),
        ];
        for (table, kind, row) in &rows {
            let answer = mount_type(table.as_bytes(), dev(259, 1));
            assert_eq!(answer.as_deref(), *kind, "{row}");
        }
        let mut raw = b"30 1 8:1 /media/\xff\xfe /media rw - vfat /dev/sdb1 rw\n".to_vec();
        raw.extend_from_slice(xfs.as_bytes());
        let answer = mount_type(&raw, dev(259, 1));
        assert_eq!(answer.as_deref(), Some("xfs"), "no UTF-8 on another line");
        let damaged = b"29 1 259:1 / /srv/tod rw - x\xfffs /dev/x rw";
        let answer = mount_type(damaged, dev(259, 1));
        assert_eq!(answer, None, "a type of no UTF-8");
        let mut two = damaged.to_vec();
        two.extend_from_slice(b"\n29 1 259:1 / /srv/tod rw - x\xfefs /dev/x rw");
        assert_eq!(mount_type(&two, dev(259, 1)), None, "two types of no UTF-8");
        let named = b"29 1 259:1 / /srv/\xff rw - xfs /dev/\xfe rw";
        let answer = mount_type(named, dev(259, 1));
        assert_eq!(answer.as_deref(), Some("xfs"), "a path of no UTF-8");
        let bare = line("259:1", " - ");
        assert_eq!(
            mount_type(bare.as_bytes(), dev(259, 1)),
            None,
            "no type alone"
        );
        let lone = ours(" xfs /dev/nvme0n1p1 rw");
        assert_eq!(
            mount_type(lone.as_bytes(), dev(259, 1)),
            None,
            "no separator alone"
        );
        let wide = line("4100:70000", " - xfs /dev/wide rw");
        assert_eq!(
            mount_type(wide.as_bytes(), dev(4100, 70_000)).as_deref(),
            Some("xfs"),
            "wide numbers"
        );
        assert_eq!(
            mount_type(wide.as_bytes(), dev(4, 112)),
            None,
            "the low bits alone"
        );
    }

    #[test]
    fn the_limits_files_max_file_size_line_gives_the_soft_limit() {
        use tod::serve::host::limit;
        let limits = |soft: &str, hard: &str| {
            let head =
                "Limit                     Soft Limit           Hard Limit           Units     \n";
            let cpu =
                "Max cpu time              unlimited            unlimited            seconds   \n";
            let size = format!("Max file size             {soft:<21}{hard:<21}bytes     \n");
            let data =
                "Max data size             unlimited            unlimited            bytes     \n";
            format!("{head}{cpu}{size}{data}")
        };
        let rows = [
            (limits("unlimited", "unlimited"), Some(u64::MAX), "no limit"),
            (limits("0", "0"), Some(0), "a limit of 0"),
            (limits("4096", "4096"), Some(4096), "a limit of 4096"),
            (
                limits("18446744073709551616", "unlimited"),
                None,
                "a value past u64",
            ),
            (limits("4096", "unlimited"), Some(4096), "the soft limit"),
            (
                limits("+4096", "unlimited"),
                None,
                "a sign ahead of the digits",
            ),
            (
                limits("18446744073709551615", "unlimited"),
                Some(u64::MAX),
                "the largest u64 reads as no limit",
            ),
        ];
        for (text, answer, row) in &rows {
            assert_eq!(limit(text.as_bytes()), *answer, "{row}");
        }
        let none = "Limit                     Soft Limit           Hard Limit           Units     \n\
                    Max cpu time              unlimited            unlimited            seconds   \n";
        assert_eq!(limit(none.as_bytes()), None, "no line of the file size");
        let unlimited =
            "Max file size             unlimited            unlimited            bytes     \n";
        let twice = format!("{}{unlimited}", limits("4096", "unlimited"));
        assert_eq!(
            limit(twice.as_bytes()),
            Some(4096),
            "the first line of the file size"
        );
        let bare = format!("Max file size\n{}", limits("4096", "unlimited"));
        assert_eq!(
            limit(bare.as_bytes()),
            None,
            "a first line with no soft field"
        );
        let mut torn = limits("4096", "unlimited").into_bytes();
        let at = torn
            .windows(4)
            .position(|window| window == b"4096")
            .expect("the soft field");
        torn[at + 1] = 0xff;
        assert_eq!(limit(&torn), None, "a soft field with a byte of no UTF-8");
        assert_eq!(limit(b"Max file size   4096   \xff   bytes\n"), Some(4096));
    }

    #[test]
    fn the_status_files_umask_line_gives_the_mask() {
        let status = |value: &str| format!("Name:\ttod\nUmask:\t{value}\nState:\tR (running)\n");
        let read = [
            ("0022", 0o022),
            ("0077", 0o077),
            ("0277", 0o277),
            ("0477", 0o477),
            ("0100", 0o100),
        ];
        for (value, answer) in read {
            assert_eq!(mask(status(value).as_bytes()), Some(answer), "{value}");
        }
        let unread = [
            "",
            "0x22",
            "0089",
            "22 7",
            "-022",
            "+022",
            "40000000000",
            "40000000022",
        ];
        for value in unread {
            assert_eq!(mask(status(value).as_bytes()), None, "{value:?}");
        }
        assert_eq!(
            mask(b"Name:\ttod\nState:\tR (running)\n"),
            None,
            "no Umask line"
        );
        let twice = b"Umask:\t0277\nUmask:\t0022\n";
        assert_eq!(mask(twice), Some(0o277), "the first Umask line");
        let held = b"Name:\tUmask:\t0000\nUmask:\t0277\n";
        assert_eq!(mask(held), Some(0o277), "a name that holds Umask:");
        let named = b"Name:\t\xff\xfe\nUmask:\t0022\nState:\tR (running)\n";
        assert_eq!(mask(named), Some(0o022), "a name of no UTF-8");
        assert_eq!(mask(b"Umask:\t0\xff22\n"), None, "a value of no UTF-8");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_hosts_own_reads_answer_for_the_scratch_directory_and_for_proc() {
        let case = Case::new("host-reads");
        let system = HostFns::system();
        let (kind, mask) = ((system.file_system)(case.dir()), (system.umask)());
        println!("the scratch directory's file system: {kind:?}");
        println!("the process's mask: {mask:?}");
        assert!(mask.is_some(), "the mask reads");
        let proc = Path::new("/proc");
        assert_eq!((system.file_system)(proc).as_deref(), Some("proc"));
        let spelled = (system.file_system)(Path::new("/proc/"));
        assert_eq!(spelled.as_deref(), Some("proc"), "a trailing separator");
        for other in ["/proc/self", "/proc/self/status"] {
            assert_eq!((system.file_system)(Path::new(other)), None, "{other}");
        }
        let link = case.dir().join("link");
        symlink(proc, &link).expect("a link to a directory");
        for spelled in [link.clone(), link.join(""), link.join(".")] {
            let answer = (system.file_system)(&spelled);
            assert_eq!(answer, None, "{}", spelled.display());
        }
        fs::remove_file(&link).expect("the link is removed");
        let dir = fs::File::open(case.dir()).expect("the scratch directory opens");
        (system.sync)(&dir).expect("a directory syncs");
        let (read, _write) = std::io::pipe().expect("a pipe");
        let pipe = fs::File::from(std::os::fd::OwnedFd::from(read));
        assert!((system.sync)(&pipe).is_err(), "a pipe refuses a sync");
        case.finish(&[], &[]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_hosts_own_lease_and_advice_answer_for_a_file_of_the_case_and_a_pipe() {
        let case = Case::new("host-leases");
        let system = HostFns::system();
        let path = case.dir().join("leased");
        fs::write(&path, "x").expect("a file of the case");
        let (read, _write) = std::io::pipe().expect("a pipe");
        let pipe = fs::File::from(std::os::fd::OwnedFd::from(read));
        let on_pipe = (system.advise)(&pipe).map_err(|error| error.raw_os_error());
        let plain = fs::File::open(&path).expect("a plain descriptor");
        let on_plain = (system.leased)(&plain).map_err(|error| error.raw_os_error());
        drop(plain);
        let held = (system.sole)(&path).expect("the lease's call");
        let on_lease = held.as_ref().map(|file| {
            let advice = (system.advise)(file).map_err(|error| error.raw_os_error());
            let read_back = (system.leased)(file).map_err(|error| error.raw_os_error());
            (advice, read_back)
        });
        drop(held);
        #[cfg(feature = "host-os")]
        let expected = (Err(Some(29)), Ok(false), Some((Ok(true), Ok(true))));
        #[cfg(not(feature = "host-os"))]
        let expected = (Ok(false), Ok(false), None);
        assert_eq!((on_pipe, on_plain, on_lease), expected);
        fs::remove_file(&path).expect("the file is removed");
        case.finish(&[], &[]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_hosts_own_range_read_counts_its_bytes_to_the_ranges_end_or_the_files() {
        let case = Case::new("host-range");
        let path = case.dir().join("range");
        fs::write(&path, vec![7; (1 << 20) + 5_000]).expect("a file of the case");
        let file = fs::File::open(&path).expect("the file opens");
        let range = HostFns::system().read_range;
        let read = |offset, length| range(&file, offset, length).map_err(|error| error.kind());
        let length = (1 << 20) + 5_000;
        assert_eq!(read(0, length), Ok(length), "the whole range");
        assert_eq!(read(4_096, length), Ok(length - 4_096), "a second piece");
        assert_eq!(read(4_096, u64::MAX), Ok(length - 4_096), "past the end");
        assert_eq!(read(4_096, 8_192), Ok(8_192), "inside the file");
        let written = fs::OpenOptions::new().write(true).open(&path);
        let written = written.expect("a descriptor that no read passes");
        let none = range(&written, 0, 0);
        assert_eq!(none.ok(), Some(0), "a range of no bytes makes no read");
        assert!(range(&written, 0, 1).is_err());
        case.finish(&[path], &[]);
    }

    #[test]
    fn the_hosts_own_range_read_ends_at_a_ranges_end_inside_the_files_second_piece() {
        let case = Case::new("host-range-second-piece");
        let path = case.dir().join("range");
        fs::write(&path, vec![7; (1 << 20) + 5_000]).expect("a file of the case");
        let file = fs::File::open(&path).expect("the file opens");
        let length = (1 << 20) + 100;
        let read = (HostFns::system().read_range)(&file, 0, length);
        assert_eq!(read.ok(), Some(length), "100 bytes of the second piece");
        case.finish(&[path], &[]);
    }

    #[cfg(target_os = "linux")]
    const MASKED: &str = "serve-parts-host-mask-child";

    #[cfg(target_os = "linux")]
    #[test]
    fn the_hosts_own_mask_read_answers_the_mask_that_a_shell_sets() {
        const CASE: &str =
            "the_host_reads::the_hosts_own_mask_read_answers_the_mask_that_a_shell_sets";
        if std::env::args().any(|arg| arg == MASKED) {
            println!("{MASKED} {:?}", (HostFns::system().umask)());
            return;
        }
        for mask in [0o022, 0o277] {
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
            let line = format!("{MASKED} Some({mask})\n");
            assert!(out.contains(&line), "{mask:o}: {out}");
        }
    }
}

mod the_mask_at_the_set_up {
    use super::*;
    use std::cell::Cell;

    thread_local! {
        static MASK: Cell<Option<u32>> = const { Cell::new(None) };
    }

    fn answered() -> Option<u32> {
        MASK.get()
    }

    fn set_up_under(case: &Case, mask: Option<u32>) -> Result<Opened, Reason> {
        MASK.set(mask);
        let fns = HostFns {
            umask: answered,
            ..fns()
        };
        set_up_with(case, START, fns, &no_stops())
    }

    #[test]
    fn a_mask_that_takes_a_bit_from_the_owner_or_does_not_read_is_refused_ahead_of_every_open() {
        for mask in [Some(0o277), Some(0o477), Some(0o100), None] {
            let case = Case::new("setup-mask");
            let refused = set_up_under(&case, mask).err();
            assert_eq!(
                refused,
                Some(Reason::Stores),
                "{mask:?} on a root with no data"
            );
            assert_eq!(listing(case.dir()), Vec::new(), "{mask:?}: no var");
            drop(set_up(&case, &no_stops()).expect("the set-up builds"));
            let data = case.data();
            let parts = ["blobs", "records", "spool"].map(|part| data.join(part));
            let watched = [&[case.tod(), data.clone()][..], &parts[..]].concat();
            let (refused, used) = uses(&case, &watched, || set_up_under(&case, mask).err());
            assert_eq!(refused, Some(Reason::Stores), "{mask:?} on a built root");
            assert_eq!(used, Vec::new(), "{mask:?}: no adapter opens");
            case.finish(&[], &[]);
        }
        for mask in [0o022, 0o077] {
            let case = Case::new("setup-mask-kept");
            drop(set_up_under(&case, Some(mask)).expect("the set-up builds"));
            drop(set_up_under(&case, Some(mask)).expect("the parts open again"));
            case.finish(&[], &[]);
        }
    }

    #[test]
    fn a_refused_mask_is_named_with_its_value() {
        for (mask, found) in [
            (Some(0o277), "0277"),
            (Some(0o100), "0100"),
            (None, "unreadable"),
        ] {
            let case = Case::new("setup-mask-named");
            MASK.set(mask);
            let fns = HostFns {
                umask: answered,
                ..fns()
            };
            let line = format!("stores: the process's mask: {found}");
            assert_eq!(named(&case, fns), Some(line), "{mask:?}");
            assert_eq!(listing(case.dir()), Vec::new(), "{mask:?}: no var");
            case.finish(&[], &[]);
        }
    }
}

mod the_file_limit_at_the_set_up {
    use super::*;
    use std::cell::Cell;

    thread_local! {
        static LIMIT: Cell<Option<u64>> = const { Cell::new(None) };
    }

    fn answered() -> Option<u64> {
        LIMIT.get()
    }

    fn set_up_under(case: &Case, limit: Option<u64>) -> Result<Opened, Reason> {
        LIMIT.set(limit);
        let fns = HostFns {
            file_limit: answered,
            ..fns()
        };
        set_up_with(case, START, fns, &no_stops())
    }

    #[test]
    fn a_finite_limit_or_one_that_does_not_read_is_refused_ahead_of_every_open() {
        let rows = [
            (Some(4096), "4096 bytes"),
            (Some(0), "0 bytes"),
            (Some(u64::MAX - 1), "18446744073709551614 bytes"),
            (None, "unreadable"),
        ];
        for (limit, found) in rows {
            let case = Case::new("setup-file-limit");
            let refused = set_up_under(&case, limit).err();
            assert_eq!(
                refused,
                Some(Reason::Stores),
                "{limit:?} on a root with no data"
            );
            assert_eq!(listing(case.dir()), Vec::new(), "{limit:?}: no var");
            let fns = HostFns {
                file_limit: answered,
                ..fns()
            };
            let line = format!("stores: the process's file size limit: {found}");
            assert_eq!(named(&case, fns), Some(line), "{limit:?}");
            assert_eq!(
                listing(case.dir()),
                Vec::new(),
                "{limit:?}: no var behind the line"
            );
            drop(set_up(&case, &no_stops()).expect("the set-up builds"));
            let data = case.data();
            let parts = ["blobs", "records", "spool"].map(|part| data.join(part));
            let watched = [&[case.tod(), data.clone()][..], &parts[..]].concat();
            let (refused, used) = uses(&case, &watched, || set_up_under(&case, limit).err());
            assert_eq!(refused, Some(Reason::Stores), "{limit:?} on a built root");
            assert_eq!(used, Vec::new(), "{limit:?}: no adapter opens");
            case.finish(&[], &[]);
        }
        let case = Case::new("setup-file-limit-none");
        drop(set_up_under(&case, Some(u64::MAX)).expect("the set-up builds"));
        drop(set_up_under(&case, Some(u64::MAX)).expect("the parts open again"));
        case.finish(&[], &[]);
    }

    #[test]
    fn a_refused_mask_is_named_ahead_of_a_refused_limit_and_the_limit_stays_unread() {
        thread_local! {
            static READ: Cell<bool> = const { Cell::new(false) };
        }
        fn read() -> Option<u64> {
            READ.set(true);
            Some(4096)
        }
        let case = Case::new("setup-file-limit-behind-mask");
        let fns = HostFns {
            umask: || Some(0o277),
            file_limit: read,
            ..fns()
        };
        let line = "stores: the process's mask: 0277".to_owned();
        assert_eq!(named(&case, fns), Some(line));
        assert!(
            !READ.get(),
            "the set-up reads no limit behind a refused mask"
        );
        assert_eq!(listing(case.dir()), Vec::new(), "no var");
        case.finish(&[], &[]);
    }
}

#[cfg(target_os = "linux")]
mod the_file_system_at_the_set_up {
    use super::*;
    use std::cell::RefCell;

    type Asked = Vec<(PathBuf, Vec<PathBuf>)>;

    thread_local! {
        static ASKS: RefCell<Asked> = const { RefCell::new(Vec::new()) };
        static ANSWER: RefCell<Option<(PathBuf, Option<&'static str>)>> =
            const { RefCell::new(None) };
    }

    fn asked(dir: &Path) -> Option<String> {
        let tod = dir.ancestors().find(|above| above.ends_with("var/tod"));
        let held = watch::descriptors_under(tod.expect("a directory under var/tod"));
        ASKS.with_borrow_mut(|asks| asks.push((dir.to_path_buf(), held)));
        ANSWER.with_borrow(|answer| match answer {
            Some((at, answer)) if at == dir => answer.map(str::to_owned),
            _ => Some(XFS.to_owned()),
        })
    }

    fn answering(case: &Case, at: &Path, answer: Option<&'static str>) -> (Option<Reason>, Asked) {
        ANSWER.set(Some((at.to_path_buf(), answer)));
        let (refused, asks) = set_up_asked(case);
        (refused.err(), asks)
    }

    fn set_up_asked(case: &Case) -> (Result<Opened, Reason>, Asked) {
        ASKS.with_borrow_mut(Vec::clear);
        let fns = HostFns {
            file_system: asked,
            ..fns()
        };
        let set_up = set_up_with(case, START, fns, &no_stops());
        ANSWER.set(None);
        (set_up, ASKS.take())
    }

    pub(super) fn dirs(case: &Case) -> [PathBuf; 4] {
        let data = case.data();
        [
            data.clone(),
            data.join("records"),
            data.join("blobs"),
            data.join("spool"),
        ]
    }

    fn unheld(dirs: &[PathBuf]) -> Asked {
        dirs.iter().map(|dir| (dir.clone(), Vec::new())).collect()
    }

    fn leased(case: &Case, dirs: &[PathBuf]) -> Asked {
        let lease = vec![case.data()];
        dirs.iter()
            .map(|dir| (dir.clone(), lease.clone()))
            .collect()
    }

    fn parts_hold(case: &Case) -> bool {
        let data = case.data();
        let held = watch::descriptors_under(&case.tod());
        held.iter()
            .any(|path| path.starts_with(&data) && *path != data)
    }

    #[test]
    fn on_a_root_with_no_data_another_type_or_none_for_var_tod_builds_nothing() {
        for answer in [Some("ext4"), Some("xfsx"), Some("xf"), Some("XFS"), None] {
            let case = Case::new("setup-fs-first");
            let (refused, asks) = answering(&case, &case.tod(), answer);
            assert_eq!(refused, Some(Reason::Stores), "{answer:?}");
            assert_eq!(asks, unheld(&[case.tod()]), "{answer:?}");
            let left = listing(&case.tod());
            assert_eq!(
                left,
                Vec::new(),
                "{answer:?}: no data and no staging directory"
            );
            let (built, asks) = set_up_asked(&case);
            let opened = built.expect("the control builds");
            let first = [unheld(&[case.tod()]), leased(&case, &dirs(&case))].concat();
            assert_eq!(asks, first, "a first start asks five times");
            assert!(parts_hold(&case), "the opened parts hold descriptors");
            drop(opened);
            case.finish(&[], &[]);
        }
    }

    #[test]
    fn on_a_built_root_another_type_for_data_or_a_store_directory_opens_no_adapter() {
        let case = Case::new("setup-fs-built");
        drop(set_up(&case, &no_stops()).expect("the set-up builds"));
        let dirs = dirs(&case);
        let reasons = [
            Reason::Stores,
            Reason::Stores,
            Reason::Stores,
            Reason::Spool,
        ];
        for (at, (dir, reason)) in dirs.iter().zip(reasons).enumerate() {
            let watched = || answering(&case, dir, Some("ext4"));
            let ((refused, asks), used) = uses(&case, &dirs, watched);
            assert_eq!(refused, Some(reason), "{}", dir.display());
            assert_eq!(asks, leased(&case, &dirs[..=at]), "{}", dir.display());
            assert_eq!(
                used,
                watch::looked(&case.data()),
                "{}: no adapter opens",
                dir.display()
            );
            let ((opened, asks), used) = uses(&case, &dirs, || set_up_asked(&case));
            let opened = opened.expect("the control opens");
            assert!(
                used.iter().any(|(path, mask, name)| *path == dirs[1]
                    && mask & watch::OPEN != 0
                    && name == tod_store_sqlite::FILE_NAME),
                "the control: the watch sees the open of the record store's file: {used:?}"
            );
            assert!(parts_hold(&case), "the opened parts hold descriptors");
            drop(opened);
            assert_eq!(asks, leased(&case, &dirs), "a later start asks four times");
        }
        let watched = || answering(&case, &case.data(), None);
        let ((refused, asks), used) = uses(&case, &dirs, watched);
        assert_eq!(refused, Some(Reason::Stores), "an unreadable type for data");
        assert_eq!(
            asks,
            leased(&case, &dirs[..1]),
            "an unreadable type for data"
        );
        assert_eq!(
            used,
            watch::looked(&case.data()),
            "an unreadable type: no adapter opens"
        );
        case.finish(&[], &[]);
    }

    #[test]
    fn on_a_built_root_the_file_system_is_judged_ahead_of_the_checks_of_the_parts() {
        let case = Case::new("setup-fs-parts");
        drop(set_up(&case, &no_stops()).expect("the set-up builds"));
        let dirs = dirs(&case);
        let sink = case.data().join("sink.jsonl");
        fs::set_permissions(&sink, Permissions::from_mode(0o640)).expect("a mode");
        let (refused, asks) = set_up_asked(&case);
        assert_eq!(
            refused.err(),
            Some(Reason::Sink),
            "the control: the sink's own refusal"
        );
        assert_eq!(asks, leased(&case, &dirs), "the control asks four times");
        let (refused, asks) = answering(&case, &dirs[3], Some("ext4"));
        assert_eq!(
            refused,
            Some(Reason::Spool),
            "the last ask refuses ahead of the sink's check"
        );
        assert_eq!(
            asks,
            leased(&case, &dirs),
            "four asks ahead of the sink's check"
        );
        fs::set_permissions(&sink, Permissions::from_mode(0o600)).expect("a mode");
        let main = dirs[1].join(tod_store_sqlite::FILE_NAME);
        let away = case.dir().join("records-main");
        fs::rename(&main, &away).expect("the records main file moves away");
        let (refused, asks) = answering(&case, &dirs[3], Some("ext4"));
        assert_eq!(
            refused,
            Some(Reason::Spool),
            "the last ask refuses ahead of the check of a records main file that is absent"
        );
        assert_eq!(
            asks,
            leased(&case, &dirs),
            "four asks ahead of the records main file's check"
        );
        let (refused, asks) = set_up_asked(&case);
        assert_eq!(
            refused.err(),
            Some(Reason::Stores),
            "the control: the records main file's own refusal"
        );
        assert_eq!(asks, leased(&case, &dirs), "the control asks four times");
        fs::rename(&away, &main).expect("the records main file moves back");
        drop(set_up(&case, &no_stops()).expect("the parts open again"));
        case.finish(&[], &[]);
    }

    #[test]
    fn a_refused_file_system_is_named_with_its_directory_and_type() {
        let case = Case::new("setup-fs-named");
        let fns = HostFns {
            file_system: asked,
            ..fns()
        };
        let tod = case.tod();
        ANSWER.set(Some((tod.clone(), Some("tmpfs"))));
        let line = format!("stores: {}: file system tmpfs", tod.display());
        assert_eq!(
            named(&case, fns),
            Some(line),
            "var/tod on a root with no data"
        );
        ANSWER.set(None);
        drop(set_up(&case, &no_stops()).expect("the set-up builds"));
        let words = ["stores", "stores", "stores", "spool"];
        for (dir, word) in dirs(&case).iter().zip(words) {
            for (answer, found) in [(Some("ext4"), "ext4"), (None, "unreadable")] {
                ANSWER.set(Some((dir.clone(), answer)));
                let line = format!("{word}: {}: file system {found}", dir.display());
                assert_eq!(named(&case, fns), Some(line), "{}", dir.display());
            }
        }
        ANSWER.set(None);
        drop(set_up(&case, &no_stops()).expect("the parts open again"));
        case.finish(&[], &[]);
    }
}

mod the_compartment_files_at_the_reopen {
    use super::*;

    fn file_of(case: &Case, scope: ScopeId) -> PathBuf {
        let name = format!("{scope}.db");
        case.data().join("blobs").join(name)
    }

    fn refused_ahead_of_every_open(case: &Case, row: &str) {
        let data = case.data();
        let adapters = ["records", "spool", "blobs/LAYOUT", "sink.jsonl"];
        let watched = adapters.map(|part| data.join(part));
        let (refused, used) = uses(case, &watched, || set_up(case, &no_stops()).err());
        assert_eq!(refused, Some(Reason::Stores), "{row}");
        assert_eq!(used, Vec::new(), "{row}: no adapter opens");
    }

    #[test]
    fn a_link_or_a_directory_at_a_compartments_name_is_refused_ahead_of_every_open() {
        let case = Case::new("setup-compartments");
        drop(set_up(&case, &no_stops()).expect("the set-up builds"));
        let registered = file_of(&case, case.scope());
        let found = fs::symlink_metadata(&registered).expect("the registered compartment's file");
        assert!(found.is_file(), "a regular file");
        let away = case.dir().join("away.db");
        fs::rename(&registered, &away).expect("the file moves");
        symlink(&away, &registered).expect("a link at the compartment's name");
        refused_ahead_of_every_open(&case, "a link to a regular file");
        let index = sv_05_setup_acts_by_what_it_finds::spool_index(&case);
        fs::remove_file(&index).expect("the kept index is removed");
        DirBuilder::new()
            .mode(0o700)
            .create(&index)
            .expect("a directory at the spool's index");
        let blobs = [case.data().join("blobs")];
        let (refused, used) = uses(&case, &blobs, || set_up(&case, &no_stops()).err());
        assert_eq!(
            refused,
            Some(Reason::Spool),
            "an index of another kind beside the link"
        );
        assert_eq!(
            used,
            Vec::new(),
            "the spool's checks stand ahead of the listing"
        );
        fs::remove_dir(&index).expect("the index's directory is removed");
        let main = case.data().join("spool").join(tod_intake_spool::FILE_NAME);
        fs::set_permissions(&main, Permissions::from_mode(0o400)).expect("a mode");
        let (refused, used) = uses(&case, &blobs, || set_up(&case, &no_stops()).err());
        assert_eq!(
            refused,
            Some(Reason::Spool),
            "a spool main file without its owner's write bit beside the link"
        );
        assert_eq!(
            used,
            Vec::new(),
            "the check of the spool's main file stands ahead of the listing"
        );
        fs::set_permissions(&main, Permissions::from_mode(0o600)).expect("a mode");
        refused_ahead_of_every_open(&case, "the control: the link alone behind the spool's rows");
        fs::remove_file(&registered).expect("the link is removed");
        fs::rename(&away, &registered).expect("the file moves back");
        let scope = ScopeId::mint(Timestamp::from_millis(IDS), 9).expect("an id");
        let second = file_of(&case, scope);
        DirBuilder::new()
            .mode(0o700)
            .create(&second)
            .expect("a directory at a second compartment's name");
        refused_ahead_of_every_open(&case, "a directory");
        fs::remove_dir(&second).expect("the directory is removed");
        sv_05_setup_acts_by_what_it_finds::make_pipe(&second);
        refused_ahead_of_every_open(&case, "a named pipe");
        fs::remove_file(&second).expect("the named pipe is removed");
        drop(set_up(&case, &no_stops()).expect("the untouched root opens"));
        let private = case.data().join("blobs").join(".new-1-0.db");
        fs::hard_link(&registered, &private).expect("a builder's private name");
        let named = (identity(&registered), identity(&private));
        assert_eq!(named.0, named.1, "one file under two names");
        let opened = set_up(&case, &no_stops()).expect("a second name is not read");
        let compartment = CompartmentId::of(case.scope());
        let empty = opened.blobs.get(compartment, &ContentHash::of(&[]));
        assert_eq!(
            empty.ok().flatten(),
            Some(Vec::new()),
            "the compartment reads"
        );
        drop(opened);
        assert_eq!(
            (
                fs::symlink_metadata(&private)
                    .map(drop)
                    .map_err(|error| error.kind()),
                fs::symlink_metadata(&registered)
                    .map(|found| found.nlink())
                    .ok(),
                identity(&registered),
            ),
            (Err(std::io::ErrorKind::NotFound), Some(1), named.0),
            "the get removes the private name, and the registered file keeps one name and its identity"
        );
        case.finish(&[], &[]);
    }

    #[test]
    fn a_refused_compartment_file_is_named() {
        let case = Case::new("setup-compartments-named");
        drop(set_up(&case, &no_stops()).expect("the set-up builds"));
        let registered = file_of(&case, case.scope());
        let away = case.dir().join("away.db");
        fs::rename(&registered, &away).expect("the file moves");
        symlink(&away, &registered).expect("a link at the compartment's name");
        let line = format!("stores: {}: a link", registered.display());
        assert_eq!(named(&case, fns()), Some(line), "a link");
        fs::remove_file(&registered).expect("the link is removed");
        fs::rename(&away, &registered).expect("the file moves back");
        let scope = ScopeId::mint(Timestamp::from_millis(IDS), 9).expect("an id");
        let second = file_of(&case, scope);
        DirBuilder::new()
            .mode(0o700)
            .create(&second)
            .expect("a directory at a second compartment's name");
        let uid = user(&case);
        let line = format!(
            "stores: {}: a directory, mode 0700, user {uid}",
            second.display()
        );
        assert_eq!(named(&case, fns()), Some(line), "a directory");
        fs::remove_dir(&second).expect("the directory is removed");
        drop(set_up(&case, &no_stops()).expect("the untouched root opens"));
        case.finish(&[], &[]);
    }
}

#[cfg(target_os = "linux")]
mod the_set_ups_syncs {
    use super::*;
    use std::cell::RefCell;

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Seen {
        Synced((u64, u64), Vec<PathBuf>),
        Asked(PathBuf),
        Stop(&'static str),
        #[cfg(feature = "host-os")]
        Sole(PathBuf, Result<bool, std::io::ErrorKind>),
        #[cfg(feature = "host-os")]
        Advised(Log, Vec<PathBuf>, Vec<String>),
        #[cfg(feature = "host-os")]
        ReadBack((u64, u64), Result<bool, std::io::ErrorKind>),
    }

    #[cfg(feature = "host-os")]
    type Log = ((u64, u64), u64);

    thread_local! {
        static SEEN: RefCell<Vec<Seen>> = const { RefCell::new(Vec::new()) };
        static DATA: RefCell<PathBuf> = const { RefCell::new(PathBuf::new()) };
    }

    fn logged(file: &fs::File) -> std::io::Result<()> {
        let found = file.metadata()?;
        let held = DATA.with_borrow(|data| watch::descriptors_under(data));
        let seen = Seen::Synced((found.dev(), found.ino()), held);
        SEEN.with_borrow_mut(|log| log.push(seen));
        file.sync_all()
    }

    fn asked(dir: &Path) -> Option<String> {
        SEEN.with_borrow_mut(|log| log.push(Seen::Asked(dir.to_path_buf())));
        Some(XFS.to_owned())
    }

    const fn named(stop: Stop<'_>) -> &'static str {
        match stop {
            Stop::Staging(_) => "staging",
            Stop::Sink => "sink",
            Stop::Stores => "stores",
            Stop::Spool => "spool",
            Stop::BlobPut => "blob put",
            Stop::Registered => "registered",
            Stop::Dropped(_) => "dropped",
            Stop::Renamed => "renamed",
            _ => "another",
        }
    }

    fn logged_set_up(case: &Case) -> (Opened, Vec<Seen>) {
        DATA.set(case.data());
        SEEN.with_borrow_mut(Vec::clear);
        let stops: Stops =
            Arc::new(|stop| SEEN.with_borrow_mut(|log| log.push(Seen::Stop(named(stop)))));
        let fns = HostFns {
            sync: logged,
            file_system: asked,
            ..fns()
        };
        let opened = set_up_with(case, START, fns, &stops).expect("the set-up builds or opens");
        (opened, SEEN.take())
    }

    #[test]
    fn a_first_start_syncs_the_sink_and_the_staging_directory_ahead_of_the_rename_and_var_tod_behind_it()
     {
        let case = Case::new("setup-syncs");
        let (opened, seen) = logged_set_up(&case);
        let data = case.data();
        let stop = Seen::Stop;
        let asks = the_file_system_at_the_set_up::dirs(&case).map(Seen::Asked);
        let expected = [
            Seen::Asked(case.tod()),
            stop("staging"),
            Seen::Synced(identity(&data.join("sink.jsonl")), Vec::new()),
            Seen::Synced(identity(&data), Vec::new()),
            stop("sink"),
            stop("stores"),
            stop("spool"),
            stop("blob put"),
            stop("registered"),
            stop("dropped"),
            stop("renamed"),
            Seen::Synced(identity(&case.tod()), vec![data.clone()]),
        ];
        assert_eq!(seen, [&expected[..], &asks[..]].concat());
        assert!(
            watch::descriptors_under(&data)
                .iter()
                .any(|held| *held != data),
            "the control: the opened parts hold descriptors under data"
        );
        drop(opened);
        let (opened, seen) = logged_set_up(&case);
        let synced = [Seen::Synced(identity(&case.tod()), vec![data.clone()])];
        assert_eq!(seen, [&synced[..], &asks[..]].concat(), "a later start");
        drop(opened);
        case.finish(&[], &[]);
    }

    type Handed = ((u64, u64), u32);

    thread_local! {
        static HANDED: RefCell<Vec<Handed>> = const { RefCell::new(Vec::new()) };
    }

    fn handed(file: &fs::File) -> std::io::Result<()> {
        let found = file.metadata()?;
        let handed = ((found.dev(), found.ino()), found.mode() & 0o7777);
        HANDED.with_borrow_mut(|log| log.push(handed));
        file.sync_all()
    }

    const MASKED: &str = "serve-parts-sync-mode-child";

    #[test]
    fn under_a_mask_that_takes_a_bit_from_the_owner_the_sink_is_synced_at_its_final_mode() {
        const CASE: &str = "the_set_ups_syncs::under_a_mask_that_takes_a_bit_from_the_owner_the_sink_is_synced_at_its_final_mode";
        if std::env::args().any(|arg| arg == MASKED) {
            let case = Case::new("setup-sync-mode");
            let fns = HostFns {
                sync: handed,
                ..fns()
            };
            drop(set_up_with(&case, START, fns, &no_stops()).expect("the set-up builds"));
            let data = case.data();
            let synced = [data.join("sink.jsonl"), data, case.tod()].map(|path| identity(&path));
            let (at, modes): (Vec<_>, Vec<_>) = HANDED.take().into_iter().unzip();
            assert_eq!(at, synced, "the sink, the staging directory and var/tod");
            let modes = modes.iter().map(|mode| format!("{mode:o}"));
            println!("{MASKED} {}", modes.collect::<Vec<_>>().join(" "));
            case.finish(&[], &[]);
            return;
        }
        for mask in [0o277, 0o477] {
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
            let line = format!("{MASKED} 600 700 700\n");
            assert!(out.contains(&line), "{mask:o}: {out}");
        }
    }

    const ROLE: &str = "serve-parts-step-role";

    fn role() -> Option<(String, PathBuf)> {
        let mut args = std::env::args().skip_while(|arg| arg != ROLE).skip(1);
        Some((args.next()?, PathBuf::from(args.next()?)))
    }

    fn announced(role: &str) {
        use std::io::Write;
        let mut out = std::io::stdout().lock();
        writeln!(out, "\n{ROLE} {role}")
            .and_then(|()| out.flush())
            .expect("the line");
    }

    fn waited() {
        let mut rest = Vec::new();
        let _ = std::io::Read::read_to_end(&mut std::io::stdin(), &mut rest);
    }

    #[cfg(feature = "host-os")]
    const ALONE: &str = "alone";

    #[cfg(feature = "host-os")]
    fn alone(test: &str) {
        let ran = std::process::Command::new(std::env::current_exe().expect("the test binary"))
            .args([
                "--exact",
                test,
                "--nocapture",
                "--test-threads=1",
                ROLE,
                ALONE,
                "-",
            ])
            .stdin(std::process::Stdio::null())
            .output()
            .expect("the case runs in a process of its own");
        let mark = format!("{ROLE} {ALONE}");
        let out = String::from_utf8_lossy(&ran.stdout);
        let marks = out.lines().filter(|line| *line == mark).count();
        let err = String::from_utf8_lossy(&ran.stderr);
        assert_eq!((ran.status.code(), marks), (Some(0), 1), "{test}: {err}");
    }

    fn hold_root(dir: &Path) {
        let layout = Layout::new(dir).expect("the case root resolves");
        let clock = InMemoryClock::new(Timestamp::from_millis(IDS));
        let entropy = InMemoryEntropy::new(SEED);
        let ids = (
            &clock as &dyn tod_core::ports::clock::Clock,
            &entropy as &dyn Entropy,
        );
        let publish = BTreeSet::new();
        let at = store_clock(START);
        let opened = setup::set_up(&layout, &at, &publish, ids, &no_stops(), fns());
        let opened = opened.expect("the held root's set-up");
        let (_, scope) = setup::intake_root(&*opened.records).expect("the registration");
        let now = opened.records.now().expect("the store's clock");
        let other = ScopeId::mint(Timestamp::from_millis(IDS), 1).expect("an id");
        let compartment = CompartmentId::of(other);
        let authority = Authority::empty().with_read(compartment);
        let budget = Budget::capped_at(Cost::from_billionths(0));
        let record = Scope::new(other, authority, budget, compartment, now);
        let commit = Transaction::new().put(Record::Scope(record), Expect::Absent);
        opened.records.commit(commit).expect("a record commits");
        opened
            .blobs
            .put(scope.compartment, b"held")
            .expect("a payload");
        let envelope =
            r#"{"v":1,"feed":"mail","port":"p","source":"s","id":"held","at":1,"body":"b"}"#;
        let arrival = tod_core::ports::intake::Arrival::new(
            tod_core::records::DeliveryKey::new("held").expect("a delivery key"),
            tod_core::records::EventKind::new("feed.mail").expect("an event kind"),
            Vec::new(),
            envelope.as_bytes().to_vec(),
        );
        let appended = opened.spool.append(&setup::source(), &arrival);
        appended.expect("an arrival");
        announced("held");
        waited();
        drop(opened);
    }

    fn child(role: &str, path: &Path) {
        match role {
            "held" => hold_root(path),
            "file" => {
                let file = fs::File::open(path).expect("the held file opens");
                announced(role);
                waited();
                drop(file);
            }
            _ => {
                let connection = rusqlite::Connection::open(path).expect("a connection");
                let tables: i64 = connection
                    .query_row("SELECT count(*) FROM sqlite_master", [], |row| row.get(0))
                    .expect("the connection reads");
                assert!(tables > 0, "the store's tables");
                announced(role);
                waited();
                drop(connection);
            }
        }
    }
    fn started(test: &str, role: &str, path: &Path) -> std::process::Child {
        use std::io::BufRead;
        let mut child =
            std::process::Command::new(std::env::current_exe().expect("the test binary"))
                .args([
                    "--exact",
                    test,
                    "--nocapture",
                    "--test-threads=1",
                    ROLE,
                    role,
                ])
                .arg(path)
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .spawn()
                .expect("the child starts");
        let out = child.stdout.take().expect("the child's output");
        let mark = format!("{ROLE} {role}");
        let mut lines = std::io::BufReader::new(out).lines();
        let found = lines.any(|line| line.is_ok_and(|line| line == mark));
        assert!(found, "{role}: the child writes its line");
        child
    }

    fn killed(mut child: std::process::Child) {
        child.kill().expect("the kill is sent");
        let ended = child.wait().expect("the child ends");
        assert_eq!(
            std::os::unix::process::ExitStatusExt::signal(&ended),
            Some(9)
        );
    }

    fn files(case: &Case) -> [PathBuf; 6] {
        let data = case.data();
        let name = format!("{}.db", CompartmentId::of(case.scope()).scope());
        let compartment = data.join("blobs").join(name);
        let records = data.join("records").join("store.db");
        let spool = data.join("spool").join("spool.db");
        let log = |main: &PathBuf| PathBuf::from(format!("{}-wal", main.display()));
        [
            compartment.clone(),
            log(&compartment),
            records.clone(),
            log(&records),
            spool.clone(),
            log(&spool),
        ]
    }

    fn length(path: &Path) -> u64 {
        fs::symlink_metadata(path).expect("the file's length").len()
    }

    fn held_root(name: &str, test: &str) -> Case {
        let case = Case::new(name);
        killed(started(test, "held", case.dir()));
        for log in files(&case).iter().skip(1).step_by(2) {
            assert!(length(log) > 0, "{log:?} holds bytes behind the kill");
        }
        case
    }
    #[cfg(feature = "host-os")]
    fn logged_sole(path: &Path) -> std::io::Result<Option<fs::File>> {
        let answer = tod_host_os::cache::sole(path);
        let seen = answer
            .as_ref()
            .map(Option::is_some)
            .map_err(std::io::Error::kind);
        SEEN.with_borrow_mut(|log| log.push(Seen::Sole(path.to_path_buf(), seen)));
        answer
    }

    #[cfg(feature = "host-os")]
    fn logged_advice(log: &fs::File) -> std::io::Result<bool> {
        let found = log.metadata()?;
        let held = DATA.with_borrow(|data| store_descriptors(data));
        let at = ((found.dev(), found.ino()), found.len());
        let leases = own_leases(&held);
        let seen = Seen::Advised(at, held, leases);
        SEEN.with_borrow_mut(|log| log.push(seen));
        tod_host_os::cache::drop_cached(log)
    }

    #[cfg(feature = "host-os")]
    fn logged_read_back(file: &fs::File) -> std::io::Result<bool> {
        let found = file.metadata()?;
        let answer = tod_host_os::cache::leased(file);
        let seen = answer.as_ref().copied().map_err(std::io::Error::kind);
        let read = Seen::ReadBack((found.dev(), found.ino()), seen);
        SEEN.with_borrow_mut(|log| log.push(read));
        answer
    }

    #[cfg(feature = "host-os")]
    fn store_descriptors(data: &Path) -> Vec<PathBuf> {
        let parts = ["records", "blobs", "spool"].map(|part| data.join(part));
        let mut held: Vec<PathBuf> = parts
            .iter()
            .flat_map(|dir| watch::descriptors_under(dir))
            .collect();
        held.sort();
        held
    }

    #[cfg(feature = "host-os")]
    fn own_leases(files: &[PathBuf]) -> Vec<String> {
        let pid = std::process::id().to_string();
        let mut held: Vec<String> = own_files(files)
            .iter()
            .flat_map(|(_, info)| info.lines())
            .filter_map(|line| line.strip_prefix("lock:"))
            .map(|line| line.split_whitespace().collect::<Vec<_>>())
            .filter(|fields| {
                fields.get(1) == Some(&"LEASE") && fields.get(4) == Some(&pid.as_str())
            })
            .map(|fields| {
                let file = fields.get(5).copied().unwrap_or_default();
                let inode = file.rsplit(':').next().unwrap_or_default();
                format!("{} {} {inode}", fields[2], fields[3])
            })
            .collect();
        held.sort();
        held
    }

    #[cfg(feature = "host-os")]
    fn own_files(paths: &[PathBuf]) -> Vec<(PathBuf, String)> {
        let table = fs::read_dir("/proc/self/fd").expect("the descriptor table");
        let mut found = Vec::new();
        for entry in table {
            let entry = entry.expect("an entry");
            let Ok(target) = fs::read_link(entry.path()) else {
                continue;
            };
            if paths.contains(&target) {
                let info = format!("/proc/self/fdinfo/{}", entry.file_name().to_string_lossy());
                found.push((
                    target,
                    fs::read_to_string(info).expect("the descriptor's fdinfo"),
                ));
            }
        }
        found.sort();
        found
    }

    #[cfg(feature = "host-os")]
    fn read_only(info: &str) -> bool {
        let flags = info.lines().find_map(|line| line.strip_prefix("flags:"));
        let flags = flags.map(|flags| u32::from_str_radix(flags.trim(), 8));
        flags.expect("the flags line").expect("octal flags") & 0o3 == 0
    }

    #[cfg(feature = "host-os")]
    fn shared_lock(info: &str) -> bool {
        info.lines()
            .filter(|line| line.starts_with("lock:"))
            .any(|line| {
                line.contains("POSIX") && line.contains("ADVISORY") && line.contains("READ")
            })
    }
    #[cfg(feature = "host-os")]
    fn step_set_up(case: &Case) -> (Result<Opened, Reason>, Vec<Seen>) {
        DATA.set(case.data());
        SEEN.with_borrow_mut(Vec::clear);
        let fns = HostFns {
            sync: logged,
            file_system: asked,
            sole: logged_sole,
            advise: logged_advice,
            leased: logged_read_back,
            ..fns()
        };
        let opened = set_up_with(case, START, fns, &no_stops());
        (opened, SEEN.take())
    }

    #[cfg(feature = "host-os")]
    fn opening(case: &Case) -> Vec<Seen> {
        let synced = Seen::Synced(identity(&case.tod()), vec![case.data()]);
        let asks = the_file_system_at_the_set_up::dirs(case).map(Seen::Asked);
        [&[synced][..], &asks[..]].concat()
    }

    #[cfg(feature = "host-os")]
    #[test]
    fn beside_another_process_that_holds_a_file_of_a_store_the_start_advises_no_log_and_refuses() {
        const CASE: &str = "the_set_ups_syncs::beside_another_process_that_holds_a_file_of_a_store_the_start_advises_no_log_and_refuses";
        match role() {
            Some((role, _)) if role == ALONE => {}
            Some((role, path)) => return child(&role, &path),
            None => return alone(CASE),
        }
        let legs = [
            ("file", 0, Reason::Stores),
            ("file", 2, Reason::Stores),
            ("file", 4, Reason::Spool),
            ("connection", 2, Reason::Stores),
            ("file", 3, Reason::Stores),
            ("file", 5, Reason::Spool),
        ];
        for (role, at, reason) in legs {
            let case = held_root(&format!("step-held-{role}-{at}"), CASE);
            let files = files(&case);
            let holder = started(CASE, role, &files[at]);
            if role == "connection" {
                assert!(
                    length(&files[3]) > 0,
                    "the log holds bytes beside the connection"
                );
            }
            let (refused, seen) = step_set_up(&case);
            assert_eq!(refused.err(), Some(reason), "{role} {at}");
            let granted = files[..at]
                .iter()
                .map(|file| Seen::Sole(file.clone(), Ok(true)));
            let held = Seen::Sole(files[at].clone(), Err(std::io::ErrorKind::WouldBlock));
            let expected: Vec<Seen> = opening(&case)
                .into_iter()
                .chain(granted)
                .chain([held])
                .collect();
            assert_eq!(seen, expected, "{role} {at}: no advice beside the holder");
            killed(holder);
            let (opened, seen) = step_set_up(&case);
            let opened = opened.expect("the set-up behind the holder's kill");
            let advised = seen.iter().filter(|seen| matches!(seen, Seen::Advised(..)));
            assert_eq!(advised.count(), 6, "{role} {at}: behind the holder's kill");
            drop(opened);
            case.finish(&[], &[]);
        }
        announced(ALONE);
    }
    #[cfg(feature = "host-os")]
    #[test]
    fn alone_behind_a_kill_a_start_leases_every_store_advises_reads_back_and_releases_ahead_of_the_first_open()
     {
        const CASE: &str = "the_set_ups_syncs::alone_behind_a_kill_a_start_leases_every_store_advises_reads_back_and_releases_ahead_of_the_first_open";
        match role() {
            Some((role, _)) if role == ALONE => {}
            Some((role, path)) => return child(&role, &path),
            None => return alone(CASE),
        }
        let case = held_root("step-alone", CASE);
        let files = files(&case);
        let ids = files.clone().map(|file| identity(&file));
        let leased_files: [_; 6] = std::array::from_fn(|at| (ids[at], length(&files[at])));
        let sorted = |files: &[PathBuf]| {
            let mut files = files.to_vec();
            files.sort();
            files
        };
        let leases = |ids: &[(u64, u64)]| {
            let mut held: Vec<String> = ids
                .iter()
                .map(|(_, ino)| format!("ACTIVE WRITE {ino}"))
                .collect();
            held.sort();
            held
        };
        let (opened, seen) = step_set_up(&case);
        let opened = opened.expect("the set-up comes up");
        let sole = |at: usize| Seen::Sole(files[at].clone(), Ok(true));
        let six = (sorted(&files), leases(&ids));
        let advised = |at: usize, held: &(Vec<PathBuf>, Vec<String>)| {
            Seen::Advised(leased_files[at], held.0.clone(), held.1.clone())
        };
        let read = |at: usize| Seen::ReadBack(ids[at], Ok(true));
        let turn = |main: usize, held| {
            let backs = [main, main + 1].map(read);
            backs
                .into_iter()
                .chain([main, main + 1].map(|at| advised(at, held)))
        };
        let expected: Vec<Seen> = opening(&case)
            .into_iter()
            .chain((0..6).map(sole))
            .chain([0, 2, 4].into_iter().flat_map(|main| turn(main, &six)))
            .chain((0..6).map(read))
            .collect();
        assert_eq!(seen, expected);
        let indexes = [0, 2, 4].map(|index| files[index].with_extension("db-shm"));
        let held = own_files(&[files.as_slice(), &indexes].concat());
        let read_only: Vec<&PathBuf> = held
            .iter()
            .filter(|(_, info)| read_only(info))
            .map(|(file, _)| file)
            .collect();
        assert_eq!(
            read_only,
            [&indexes[1], &files[3], &indexes[2], &files[5]],
            "one read-only descriptor on each live store's index and log"
        );
        for main in [&files[2], &files[4]] {
            let locked = held
                .iter()
                .any(|(file, info)| file == main && shared_lock(info));
            assert!(locked, "{main:?}: the handle's shared lock: {held:?}");
        }
        assert_eq!(length(&files[3]), 0, "the record store's log holds no byte");
        drop(opened);
        let (opened, seen) = step_set_up(&case);
        let opened = opened.expect("a later start");
        let two = (sorted(&files[..2]), leases(&ids[..2]));
        let expected: Vec<Seen> = opening(&case)
            .into_iter()
            .chain((0..2).map(sole))
            .chain(turn(0, &two))
            .chain((0..2).map(read))
            .collect();
        assert_eq!(seen, expected, "a later start: the compartment's log alone");
        drop(opened);
        case.finish(&[], &[]);
        announced(ALONE);
    }

    thread_local! {
        static ADVICES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    fn advised(answer: std::io::Result<bool>) -> std::io::Result<bool> {
        ADVICES.set(ADVICES.get() + 1);
        answer
    }

    #[test]
    fn a_call_that_proves_nothing_lets_the_start_go_on_and_a_failed_advice_or_a_lost_lease_ends_it()
    {
        const CASE: &str = "the_set_ups_syncs::a_call_that_proves_nothing_lets_the_start_go_on_and_a_failed_advice_or_a_lost_lease_ends_it";
        type Sole = fn(&Path) -> std::io::Result<Option<fs::File>>;
        type Asked = fn(&fs::File) -> std::io::Result<bool>;
        if let Some((role, path)) = role() {
            child(&role, &path);
            return;
        }
        let unproven: Sole = |_| Ok(None);
        let plain: Sole = |path| fs::File::open(path).map(Some);
        let spool_unproven: Sole = |path| match path.ends_with("spool/spool.db") {
            true => Ok(None),
            false => fs::File::open(path).map(Some),
        };
        let taken: Asked = |_| advised(Ok(true));
        let refused: Asked = |_| advised(Err(std::io::ErrorKind::Other.into()));
        let unasked: Asked = |_| advised(Ok(false));
        let spool_refused: Asked = |log| {
            use std::os::fd::AsRawFd;
            let target = fs::read_link(format!("/proc/self/fd/{}", log.as_raw_fd()))?;
            match target.ends_with("spool/spool.db-wal") {
                true => advised(Err(std::io::ErrorKind::Other.into())),
                false => advised(Ok(true)),
            }
        };
        let (standing, lost): (Asked, Asked) = (|_| Ok(true), |_| Ok(false));
        let spool_lost: Asked = |file| {
            use std::os::fd::AsRawFd;
            let target = fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))?;
            Ok(!target.ends_with("spool/spool.db"))
        };
        let spool_log_lost: Asked = |file| {
            use std::os::fd::AsRawFd;
            let target = fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))?;
            Ok(!target.ends_with("spool/spool.db-wal"))
        };
        let failed: Asked = |_| Err(std::io::ErrorKind::Other.into());
        let legs = [
            (unproven, taken, standing, None, 0),
            (spool_unproven, taken, standing, None, 0),
            (plain, refused, standing, Some(Reason::Stores), 1),
            (plain, spool_refused, standing, Some(Reason::Spool), 6),
            (plain, unasked, standing, None, 6),
            (plain, taken, lost, Some(Reason::Stores), 0),
            (plain, taken, failed, Some(Reason::Stores), 0),
            (plain, taken, spool_lost, Some(Reason::Spool), 4),
            (plain, taken, spool_log_lost, Some(Reason::Spool), 4),
        ];
        for (at, (sole, advise, leased, reason, advices)) in legs.into_iter().enumerate() {
            let case = held_root(&format!("step-own-{at}"), CASE);
            ADVICES.set(0);
            let fns = HostFns {
                sole,
                advise,
                leased,
                ..fns()
            };
            let answer = set_up_with(&case, START, fns, &no_stops());
            let refusal = answer.as_ref().err().copied();
            assert_eq!((refusal, ADVICES.get()), (reason, advices), "leg {at}");
            drop(answer);
            let open = watch::descriptors_under(&case.data());
            assert_eq!(open, Vec::<PathBuf>::new(), "leg {at}: behind the start");
            case.finish(&[], &[]);
        }
        let case = held_root("step-own-link", CASE);
        let compartment = files(&case)[0].clone();
        let aside = case.dir().join("aside.db");
        fs::rename(&compartment, &aside).expect("the compartment's main file moves aside");
        symlink(&aside, &compartment).expect("a link in its place");
        let never: Sole = |path| panic!("{path:?}: the step runs ahead of the name checks");
        let fns = HostFns {
            sole: never,
            ..fns()
        };
        let answer = set_up_with(&case, START, fns, &no_stops());
        assert_eq!(answer.err(), Some(Reason::Stores), "a linked compartment");
        fs::remove_file(&compartment).expect("the link is removed");
        fs::rename(&aside, &compartment).expect("the main file moves back");
        case.finish(&[], &[]);
    }

    type Call = (&'static str, PathBuf, std::ops::Range<u64>);

    thread_local! {
        static CALLS: RefCell<Vec<Call>> = const { RefCell::new(Vec::new()) };
    }

    fn target(file: &fs::File) -> PathBuf {
        use std::os::fd::AsRawFd;
        fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd())).expect("the file's name")
    }

    fn noted(call: &'static str, file: PathBuf, range: std::ops::Range<u64>) {
        CALLS.with_borrow_mut(|calls| calls.push((call, file, range)));
    }

    fn noted_range(file: &fs::File, offset: u64, length: u64) -> std::io::Result<u64> {
        noted("read_range", target(file), offset..offset + length);
        (HostFns::system().read_range)(file, offset, length)
    }

    fn noted_fns() -> HostFns {
        HostFns {
            sole: |path| fs::File::open(path).map(Some),
            advise: |file| {
                noted("advise", target(file), 0..0);
                Ok(true)
            },
            leased: |file| {
                noted("leased", target(file), 0..0);
                Ok(true)
            },
            read_range: noted_range,
            read_pair: |main| {
                noted("read_pair", main.to_path_buf(), 0..0);
                None
            },
            ..fns()
        }
    }

    /// The log has a 32-byte header followed by 536-byte frames. Each frame contains a 24-byte header and a 512-byte page.
    fn named_blocks(main: &Path, log: &[u8]) -> Vec<u64> {
        assert_eq!(log[8..12], 512_u32.to_be_bytes(), "the log's page size");
        let end = length(main);
        log[32..]
            .as_chunks::<536>()
            .0
            .iter()
            .take_while(|frame| frame[8..16] == log[16..24])
            .map(|frame| u32::from_be_bytes([frame[0], frame[1], frame[2], frame[3]]))
            .map(|page| u64::from(page - 1) / 8 * 4_096)
            .filter(|start| *start < end)
            .collect()
    }

    #[test]
    fn a_start_reads_back_the_blocks_that_a_compartments_log_names_behind_every_judging_read() {
        const CASE: &str = "the_set_ups_syncs::a_start_reads_back_the_blocks_that_a_compartments_log_names_behind_every_judging_read";
        if let Some((role, path)) = role() {
            child(&role, &path);
            return;
        }
        let case = held_root("read-back", CASE);
        let [main, log, ..] = files(&case);
        let second = main.with_file_name(format!("{}.db", "f".repeat(32)));
        let parts = |main: &Path| {
            ["", "-wal", "-shm"].map(|end| PathBuf::from(format!("{}{end}", main.display())))
        };
        for (file, copy) in parts(&main).iter().zip(parts(&second)) {
            fs::copy(file, copy).expect("a second compartment's file");
        }
        let named = named_blocks(&main, &fs::read(log).expect("the log"));
        assert!(!named.is_empty(), "the log names blocks of the main file");
        let opened = set_up_with(&case, START, noted_fns(), &no_stops());
        drop(opened.expect("the set-up comes up"));
        let calls = CALLS.take();
        let first = calls.iter().position(|(call, ..)| *call == "read_range");
        let (judging, reads) = calls.split_at(first.expect("a read back"));
        let pairs = judging.iter().filter(|(call, ..)| *call == "read_pair");
        assert_eq!(pairs.count(), 4, "every pair is read ahead of it");
        let mut read: Vec<_> = reads.iter().map(|(call, file, _)| (*call, file)).collect();
        read.dedup();
        let expected = [("read_range", &main), ("read_range", &second)];
        assert_eq!(read, expected, "{calls:?}");
        for main in [&main, &second] {
            for start in &named {
                let holds = |(_, file, range): &Call| {
                    file == main && range.start <= *start && start + 4_096 <= range.end
                };
                assert!(reads.iter().any(holds), "the block at {start}: {reads:?}");
            }
        }
        case.finish(&parts(&second), &[]);
    }

    #[test]
    fn a_start_over_a_long_log_leaves_its_blocks_to_the_puts_and_the_copy_begins_behind_the_last() {
        fn behind() -> HostFns {
            HostFns {
                read_range: |file, offset, length| {
                    let index = format!("{}-shm", target(file).display());
                    let word = fs::read(index).expect("the index")[132];
                    assert_eq!(word, 0, "no copy stands ahead of a piece");
                    noted_range(file, offset, length)
                },
                ..noted_fns()
            }
        }
        blocks_are_read_behind("read-back-start", |case| {
            let opened = set_up_with(case, START, behind(), &no_stops());
            opened.expect("a second start")
        });
        blocks_are_read_behind("read-back-word", |case| {
            let data = case.data();
            let lease = tod::stores::lock(&data).expect("the data directory's lock");
            let user = fs::metadata(&data).expect("the data directory").uid();
            let judged = setup::judge_as_found(&data, user, &store_clock(START), lease, behind());
            judged.expect("the road of a word")
        });
    }

    fn blocks_are_read_behind(name: &str, again: fn(&Case) -> Opened) {
        let case = Case::new(name);
        let opened = set_up_with(&case, START, fns(), &no_stops()).expect("a first start");
        let at = CompartmentId::of(case.scope());
        let put = |opened: &Opened, bytes: &[u8]| {
            let stored = opened.blobs.put(at, bytes);
            assert_eq!(stored, Ok(ContentHash::of(bytes)));
        };
        let large = vec![7; 2_200_000];
        put(&opened, &large);
        drop(opened);
        let [main, log, ..] = files(&case);
        let word = || {
            let index = format!("{}-shm", main.display());
            fs::read(index).expect("the index")[132]
        };
        assert_eq!(word(), 1, "the stop leaves an unsynced copy");
        let named = named_blocks(&main, &fs::read(log).expect("the log"));
        assert!(named.len() > 4_096, "a long log");
        let opened = again(&case);
        let mut read = Vec::new();
        let mut reads = || {
            for (_, file, range) in CALLS
                .take()
                .iter()
                .filter(|(call, ..)| *call == "read_range")
            {
                assert_eq!(*file, main);
                assert!(range.end - range.start <= 1 << 18, "{range:?}");
                read.push(range.clone());
            }
            let holds = |start: &&u64| read.iter().filter(|range| range.contains(start)).count();
            let counts: Vec<_> = named.iter().map(|start| holds(&start)).collect();
            assert!(counts.iter().all(|count| *count <= 1), "each block once");
            counts.iter().filter(|count| **count == 0).count()
        };
        assert_eq!(reads(), named.len(), "the start reads none of its blocks");
        let (mut left, mut answered) = (named.len(), 0);
        for n in 0..named.len() as u64 {
            put(&opened, &n.to_be_bytes());
            answered = n + 1;
            let ahead = left;
            left = reads();
            assert!(left < ahead, "the put reads a piece");
            assert_eq!(
                word() == 1,
                left == 0,
                "the copy begins behind the last piece"
            );
            if left == 0 {
                break;
            }
        }
        assert_eq!(left, 0, "every block is read");
        let reads_back = |opened: &Opened, bytes: &[u8]| {
            let stored = opened.blobs.get(at, &ContentHash::of(bytes));
            assert!(stored == Ok(Some(bytes.to_vec())), "{} bytes", bytes.len());
        };
        reads_back(&opened, &large);
        drop(opened);
        let opened = again(&case);
        reads_back(&opened, &large);
        for n in 0..answered {
            reads_back(&opened, &n.to_be_bytes());
        }
        drop(opened);
        drop(CALLS.take());
        case.finish(&[], &[]);
    }

    #[test]
    fn a_start_that_advised_no_store_reads_nothing_back_and_a_failed_read_back_ends_no_start() {
        const CASE: &str = "the_set_ups_syncs::a_start_that_advised_no_store_reads_nothing_back_and_a_failed_read_back_ends_no_start";
        if let Some((role, path)) = role() {
            child(&role, &path);
            return;
        }
        let case = held_root("read-back-ends", CASE);
        let records = files(&case)[2].clone();
        let told = HostFns {
            read_pair: |_| Some("cover"),
            ..noted_fns()
        };
        let unproven = HostFns {
            sole: |path| match path.ends_with("spool/spool.db") {
                true => Ok(None),
                false => fs::File::open(path).map(Some),
            },
            ..noted_fns()
        };
        let lost = HostFns {
            leased: |_| Ok(false),
            ..noted_fns()
        };
        let failing = HostFns {
            read_range: |file, offset, length| {
                noted_range(file, offset, length)?;
                Err(std::io::ErrorKind::Other.into())
            },
            ..noted_fns()
        };
        let taking = HostFns {
            read_range: |file, offset, length| {
                let main = target(file);
                let data = main.ancestors().nth(2).expect("the data directory");
                let records = data.join("records").join("store.db");
                fs::rename(&records, records.with_extension("aside"))?;
                noted_range(file, offset, length)
            },
            ..noted_fns()
        };
        for (start, fns, refusal, reads) in [
            ("a pair of two lives", told, Some(Reason::Stores), 0),
            ("the last store unproven", unproven, None, 0),
            ("a lost lease", lost, Some(Reason::Stores), 0),
            ("a failed read", failing, None, 1),
            ("no record store", taking, Some(Reason::Stores), 1),
        ] {
            let answer = set_up_with(&case, START, fns, &no_stops());
            assert_eq!(answer.as_ref().err().copied(), refusal, "{start}");
            drop(answer);
            let calls = CALLS.take();
            let found = calls.iter().filter(|(call, ..)| *call == "read_range");
            assert_eq!(found.count(), reads, "{start}: {calls:?}");
            let aside = records.with_extension("aside");
            if aside.exists() {
                fs::rename(aside, &records).expect("the store is put back");
            }
        }
        case.finish(&[], &[]);
    }

    #[test]
    fn the_step_of_the_other_words_advises_each_store_and_reads_nothing_back() {
        const CASE: &str = "the_set_ups_syncs::the_step_of_the_other_words_advises_each_store_and_reads_nothing_back";
        if let Some((role, path)) = role() {
            child(&role, &path);
            return;
        }
        let case = held_root("read-back-words", CASE);
        let [compartment, _, records, _, spool, _] = files(&case);
        let stepped = noted_fns().drop_logs(&[compartment, records, spool]);
        assert_eq!(stepped, Ok(()), "the step refuses nothing");
        let calls = CALLS.take();
        let count = |name: &str| calls.iter().filter(|(call, ..)| *call == name).count();
        assert_eq!((count("advise"), count("read_range")), (6, 0), "{calls:?}");
        case.finish(&[], &[]);
    }

    #[test]
    fn a_failed_read_back_writes_no_line_to_standard_error() {
        const CASE: &str = "the_set_ups_syncs::a_failed_read_back_writes_no_line_to_standard_error";
        const FAILING: &str = "failing";
        match role() {
            Some((role, path)) if role == FAILING => {
                let layout = Layout::new(&path).expect("the case root resolves");
                let clock = InMemoryClock::new(Timestamp::from_millis(IDS));
                let entropy = InMemoryEntropy::new(SEED);
                let ids = (
                    &clock as &dyn tod_core::ports::clock::Clock,
                    &entropy as &dyn Entropy,
                );
                let failing = HostFns {
                    read_range: |file, offset, length| {
                        noted_range(file, offset, length)?;
                        Err(std::io::ErrorKind::Other.into())
                    },
                    ..noted_fns()
                };
                let (at, publish) = (store_clock(START), BTreeSet::new());
                let opened = setup::set_up(&layout, &at, &publish, ids, &no_stops(), failing);
                drop(opened.expect("the set-up comes up"));
                let calls = CALLS.take();
                let reads = calls.iter().filter(|(call, ..)| *call == "read_range");
                assert_eq!(reads.count(), 1, "one failed call: {calls:?}");
                return;
            }
            Some((role, path)) => return child(&role, &path),
            None => {}
        }
        let case = held_root("read-back-silent", CASE);
        let ran = std::process::Command::new(std::env::current_exe().expect("the test binary"))
            .args([
                "--exact",
                CASE,
                "--nocapture",
                "--test-threads=1",
                ROLE,
                FAILING,
            ])
            .arg(case.dir())
            .stdin(std::process::Stdio::null())
            .output()
            .expect("the start runs in a process of its own");
        let err = String::from_utf8_lossy(&ran.stderr);
        assert_eq!(
            (ran.status.code(), &*err),
            (Some(0), ""),
            "the start's own lines"
        );
        case.finish(&[], &[]);
    }

    #[test]
    fn a_log_that_no_longer_opens_behind_the_pair_reads_ends_its_own_read_back_alone() {
        const CASE: &str = "the_set_ups_syncs::a_log_that_no_longer_opens_behind_the_pair_reads_ends_its_own_read_back_alone";
        if let Some((role, path)) = role() {
            child(&role, &path);
            return;
        }
        let case = held_root("read-back-shut-log", CASE);
        let log = files(&case)[1].clone();
        let before = fs::symlink_metadata(&log).expect("the log").permissions();
        let shut = HostFns {
            read_pair: |main| {
                if main.parent().is_some_and(|dir| dir.ends_with("blobs")) {
                    let log = format!("{}-wal", main.display());
                    let none = Permissions::from_mode(0o000);
                    fs::set_permissions(log, none).expect("the log admits no open");
                }
                None
            },
            ..noted_fns()
        };
        let opened = set_up_with(&case, START, shut, &no_stops());
        fs::set_permissions(&log, before).expect("the log's mode is put back");
        drop(opened.expect("the set-up comes up"));
        let calls = CALLS.take();
        let reads = calls.iter().filter(|(call, ..)| *call == "read_range");
        assert_eq!(reads.count(), 0, "{calls:?}");
        case.finish(&[], &[]);
    }

    thread_local! {
        static VOLUME: RefCell<(PathBuf, Vec<u8>)> = const { RefCell::new((PathBuf::new(), Vec::new())) };
    }

    #[test]
    fn the_step_cuts_an_index_under_the_host_s_lock_and_a_build_without_the_host_cuts_none() {
        let case = Case::new("step-lock");
        let main = case.dir().join("a.db");
        let beside = |end: &str| PathBuf::from(format!("{}{end}", main.display()));
        let [log, index] = ["-wal", "-shm"].map(beside);
        let connection = rusqlite::Connection::open(&main).expect("a connection");
        let no_pass = rusqlite::config::DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE;
        let set = connection.set_db_config(no_pass, true);
        assert_eq!(set, Ok(true), "a close that runs no pass");
        let word = |text: &str| connection.query_row(text, [], |row| row.get::<_, String>(0));
        let pass = |text: &str| connection.query_row(text, [], |row| row.get::<_, i64>(0));
        assert_eq!(word("PRAGMA journal_mode = WAL").as_deref(), Ok("wal"));
        let made = connection.execute_batch("CREATE TABLE t (v); INSERT INTO t VALUES (1);");
        made.expect("a table of one row");
        assert_eq!(
            pass("PRAGMA wal_checkpoint(TRUNCATE)"),
            Ok(0),
            "a log of no byte"
        );
        let lost = fs::read(&main).expect("the main file ahead of the pass");
        let changed = connection.execute("UPDATE t SET v = 2", []);
        assert_eq!(changed, Ok(1), "a commit in the log");
        assert_eq!(pass("PRAGMA wal_checkpoint(PASSIVE)"), Ok(0), "a pass");
        drop(connection);
        let whole = fs::read(&index).expect("the index behind the close");
        assert!(whole.len() > 3 && length(&log) > 0, "an index and a log");
        let held = [&main, &log].map(|path| fs::File::open(path).expect("a held file"));
        let cached = tod_store_sqlite::read_held(&held[0], &held[1], &main);
        assert_eq!(cached, Some(tod_store_sqlite::HeldRead::Silent));
        drop(held);
        VOLUME.set((main.clone(), lost));
        let fns = HostFns {
            sole: |path| fs::File::open(path).map(Some),
            advise: |_| {
                VOLUME.with_borrow(|(main, lost)| fs::write(main, lost))?;
                Ok(true)
            },
            leased: |_| Ok(true),
            ..fns()
        };
        let answer = fns.drop_logs(std::slice::from_ref(&main));
        let stands = fs::read(&index).expect("the index behind the step");
        #[cfg(all(feature = "host-os", target_os = "linux"))]
        let expected = (Ok(()), &whole[..3]);
        #[cfg(not(all(feature = "host-os", target_os = "linux")))]
        let expected = {
            let unlocked = std::io::ErrorKind::Unsupported;
            let uncut = tod::stores::Error::Uncut(main.clone(), unlocked);
            (Err(uncut), &whole[..])
        };
        assert_eq!((answer, &stands[..]), expected);
        case.finish(&[main, log, index], &[]);
    }
}

mod the_refusal_s_text {
    use std::error::Error;
    use std::fmt;

    use tod::serve::health::{Reason, Refusal, refused};

    #[derive(Debug)]
    struct Layer(&'static str, Option<Box<Layer>>);

    impl fmt::Display for Layer {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str(self.0)
        }
    }

    impl Error for Layer {
        fn source(&self) -> Option<&(dyn Error + 'static)> {
            self.1
                .as_deref()
                .map(|layer| layer as &(dyn Error + 'static))
        }
    }

    fn an_error(_: &impl Error) {}

    #[test]
    fn refused_joins_the_error_and_each_source_behind_it_in_order() {
        let inner = Layer("the inner cause", None);
        let middle = Layer("the middle cause", Some(Box::new(inner)));
        let chained = Layer("the outer error", Some(Box::new(middle)));
        let refusal: Refusal = refused(Reason::Spool, "/r/var/tod/data/spool")(chained);
        assert_eq!(
            refusal.to_string(),
            "spool: /r/var/tod/data/spool: the outer error: the middle cause: the inner cause"
        );
        assert_eq!(refusal.reason(), Reason::Spool);
        let alone = refused(Reason::Stores, "the process's mask")(Layer("alone", None));
        assert_eq!(alone.to_string(), "stores: the process's mask: alone");
        an_error(&alone);
    }
}
