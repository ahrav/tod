#[path = "service/support.rs"]
mod support;

use std::cell::RefCell;
use std::ffi::OsString;
use std::fs::{self, Permissions};
use std::io::{self, BufRead, BufReader, ErrorKind, Read, Write};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use tod::load::{self, Figure, Load, Word};
use tod::serve::layout::{Layout, SINK, SPOOL};
use tod::stores::{BLOBS, RECORDS, Scratch};
use tod_core::ports::record_store::RecordStore;
use tod_core::records::{CompartmentId, ScopeId, Timestamp};
use tod_store_sqlite::HostClock;

use support::{START, words};

#[derive(Clone, Copy)]
enum LineOn {
    Stdout,
    Stderr,
}

struct Reap(std::process::Child);

impl Drop for Reap {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn capture(command: &mut Command, line_on: LineOn) -> Output {
    let mut child = Reap(command.spawn().expect("the binary runs"));
    type Stream = Box<dyn Read + Send>;
    let out = child.0.stdout.take().map(|pipe| Box::new(pipe) as Stream);
    let err = child.0.stderr.take().map(|pipe| Box::new(pipe) as Stream);
    let (selected, other) = match line_on {
        LineOn::Stdout => (out, err),
        LineOn::Stderr => (err, out),
    };
    let mut selected = BufReader::new(selected.expect("the expected line has a pipe"));
    // Drain the other stream even before the line arrives: a full pipe blocks the writer.
    let other = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut pipe) = other {
            pipe.read_to_end(&mut bytes).expect("the other pipe reads");
        }
        bytes
    });
    let mut bytes = Vec::new();
    selected
        .read_until(b'\n', &mut bytes)
        .expect("the line reads");
    assert!(
        bytes.ends_with(b"\n"),
        "expected a complete line: {bytes:?}"
    );
    if let Some(mut input) = child.0.stdin.take() {
        input
            .write_all(&bytes)
            .expect("the child receives its line");
    }
    selected
        .read_to_end(&mut bytes)
        .expect("the rest of the pipe reads");
    let status = child.0.wait().expect("the binary exits");
    let other = other.join().expect("the other pipe drains");
    let (stdout, stderr) = match line_on {
        LineOn::Stdout => (bytes, other),
        LineOn::Stderr => (other, bytes),
    };
    Output {
        status,
        stdout,
        stderr,
    }
}

fn piped(program: &str) -> Command {
    let mut command = Command::new(program);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

#[test]
fn the_child_receives_its_line_before_it_exits() {
    for (line_on, redirect) in [(LineOn::Stdout, ""), (LineOn::Stderr, ">&2")] {
        let script = format!(
            "printf 'ready\\n' {redirect}; IFS= read -r reply && [ \"$reply\" = ready ] || exit 42; printf 'done\\n' {redirect}"
        );
        let output = capture(
            piped("sh").args(["-c", &script]).stdin(Stdio::piped()),
            line_on,
        );
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        let (selected, other) = match line_on {
            LineOn::Stdout => (output.stdout, output.stderr),
            LineOn::Stderr => (output.stderr, output.stdout),
        };
        assert_eq!(selected, b"ready\ndone\n");
        assert!(other.is_empty());
    }
}

fn binary(words: &[OsString], tmpdir: &Path, cwd: &Path, line_on: LineOn) -> Output {
    capture(
        piped(env!("CARGO_BIN_EXE_tod"))
            .args(words)
            .env("TMPDIR", tmpdir)
            .current_dir(cwd),
        line_on,
    )
}

/// `Fixture` is the directory of one case with the names the case recorded under it. `remove` takes each
/// recorded name away by that name, a file with `remove_file` and a directory with `remove_dir`, the deepest
/// first, and then the fixture's directory. It lists no directory, so an entry that the case did not record
/// stays with its content and fails the removal of the directory that holds it.
struct Fixture {
    dir: PathBuf,
    made: (u64, u64),
    names: RefCell<Vec<(PathBuf, bool)>>,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let root =
            fs::canonicalize(env!("CARGO_TARGET_TMPDIR")).expect("the scratch root resolves");
        let scratch = Scratch::new(&root, name).expect("a new case directory");
        let dir = scratch.path().to_path_buf();
        let made = fs::symlink_metadata(&dir).expect("the case directory reads");
        Self {
            dir,
            made: (made.dev(), made.ino()),
            names: RefCell::default(),
        }
    }

    fn root(&self) -> &Path {
        &self.dir
    }

    fn layout(&self) -> Layout {
        Layout::new(&self.dir).expect("the case root resolves")
    }

    /// Records `path` once, as a directory where `dir` is set and as a file otherwise, and returns it.
    fn keep(&self, path: &Path, dir: bool) -> PathBuf {
        let mut names = self.names.borrow_mut();
        if !names.iter().any(|(kept, _)| kept == path) {
            names.push((path.to_path_buf(), dir));
        }
        path.to_path_buf()
    }

    fn dir(&self, name: &str, mode: u32) -> PathBuf {
        let dir = self.keep(&self.dir.join(name), true);
        fs::create_dir(&dir).expect("a new directory");
        fs::set_permissions(&dir, Permissions::from_mode(mode)).expect("the mode is set");
        dir
    }

    fn file(&self, name: &str) -> PathBuf {
        let file = self.keep(&self.dir.join(name), false);
        fs::write(&file, b"a file").expect("a file of the case");
        file
    }

    /// Records an engine's file with its `-wal`, `-shm` and `-journal` names.
    fn engine(&self, file: &Path) {
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let mut name = file.as_os_str().to_owned();
            name.push(suffix);
            self.keep(Path::new(&name), false);
        }
    }

    /// Records the names that the service's set-up, the service and a load make under `root`: the layout's
    /// directories, the health file, the sink, the spool's files, the record store's files and the blob files
    /// of the scope that `records` registers and of the store's scope.
    fn stores(&self, root: &Path, records: &dyn RecordStore) {
        let layout = Layout::new(root).expect("the case root resolves");
        let data = layout.data();
        let (blobs, rows, spool) = (data.join(BLOBS), data.join(RECORDS), data.join(SPOOL));
        for dir in [&root.join("var"), layout.tod(), data, &blobs, &rows, &spool] {
            self.keep(dir, true);
        }
        let blob = |scope: ScopeId| {
            let bytes = CompartmentId::of(scope).scope().to_bytes();
            let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
            blobs.join(hex + ".db")
        };
        let engines = [
            blob(support::registered(records)),
            blob(ScopeId::STORE),
            rows.join(tod_store_sqlite::FILE_NAME),
            spool.join(tod_intake_spool::FILE_NAME),
        ];
        for engine in &engines {
            self.engine(engine);
        }
        let files = [
            layout.health(),
            layout.health_new(),
            &blobs.join("LAYOUT"),
            &blobs.join(".new-LAYOUT"),
            &data.join(SINK),
            &spool.join(tod_intake_spool::LOCK_FILE),
        ];
        for file in files {
            self.keep(file, false);
        }
    }

    /// Removes each recorded name and then the fixture's directory. A recorded file that is absent passes; a
    /// recorded directory that is absent or holds an entry fails, and the names behind it stay recorded.
    fn remove(&self) -> io::Result<()> {
        let found = fs::symlink_metadata(&self.dir)?;
        if !found.is_dir() || (found.dev(), found.ino()) != self.made {
            return Err(ErrorKind::InvalidInput.into());
        }
        let mut names = self.names.borrow_mut();
        names.sort_by_key(|(path, _)| std::cmp::Reverse(path.components().count()));
        while let Some((path, dir)) = names.first() {
            let removed = match dir {
                true => fs::remove_dir(path),
                false => fs::remove_file(path),
            };
            match removed {
                Err(error) if *dir || error.kind() != ErrorKind::NotFound => return Err(error),
                _ => names.remove(0),
            };
        }
        fs::remove_dir(&self.dir)
    }

    fn finish(self) {
        let removed = self.remove();
        removed.unwrap_or_else(|error| panic!("{}: {error}", self.dir.display()));
    }
}

fn mode(path: &Path) -> u32 {
    fs::symlink_metadata(path).expect("the name reads").mode() & 0o7777
}

fn one_line(out: &[u8]) -> (String, serde_json::Value) {
    let text = String::from_utf8(out.to_vec()).expect("UTF-8");
    let line = text.strip_suffix('\n').filter(|line| !line.contains('\n'));
    let line = line
        .unwrap_or_else(|| panic!("one line: {text:?}"))
        .to_owned();
    let value = serde_json::from_str(&line).unwrap_or_else(|_| panic!("JSON: {line}"));
    (line, value)
}

fn store_clock(read: impl Fn(u64) -> u64 + Send + Sync + 'static) -> HostClock {
    let reads = AtomicU64::new(0);
    Arc::new(move || Timestamp::from_millis(read(reads.fetch_add(1, Ordering::SeqCst))))
}

mod teardown {
    use super::*;

    #[test]
    fn the_teardown_removes_each_recorded_name_and_leaves_an_entry_that_no_case_recorded() {
        let case = Fixture::new("load-teardown");
        let recorded = case.dir("recorded", 0o700);
        let file = case.keep(&recorded.join("file"), false);
        fs::write(&file, b"recorded").expect("a recorded file");
        let below = recorded.join("below");
        let sentinel = below.join("sentinel");
        fs::create_dir(&below).expect("a directory that the case does not record");
        fs::write(&sentinel, b"kept").expect("a file that the case does not record");
        let removed = case.remove();
        assert_eq!(
            fs::read(&sentinel).expect("the sentinel reads"),
            b"kept",
            "a file below a name that the case did not record keeps its bytes"
        );
        assert_eq!(
            removed.map_err(|error| error.kind()),
            Err(ErrorKind::DirectoryNotEmpty),
            "the recorded directory holds the entry and stays"
        );
        assert!(
            fs::symlink_metadata(&file).is_err(),
            "the recorded file is gone"
        );
        let held: Vec<String> = support::listing(&recorded)
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert_eq!(held, ["below"]);
        case.keep(&sentinel, false);
        case.keep(&below, true);
        let root = case.root().to_path_buf();
        case.finish();
        assert!(
            fs::symlink_metadata(&root).is_err(),
            "the fixture's directory is gone"
        );
    }
}

mod ld_3_one_line_and_status {
    use super::*;

    fn measured(load: Load) {
        let case = Fixture::new("load-measured");
        let (parent, cwd) = (case.dir("tmp", 0o1777), case.dir("cwd", 0o700));
        let before = (support::listing(&parent), support::listing(&cwd));
        let output = binary(
            &words(&["load", load.name(), "--json"]),
            &parent,
            &cwd,
            LineOn::Stdout,
        );
        let err = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(0), "{err}");
        assert_eq!(err, "", "the load writes nothing to standard error");
        let (line, value) = one_line(&output.stdout);
        assert_eq!(value["v"], 1, "{line}");
        assert_eq!(value["load"], load.name(), "{line}");
        let figures = value["figures"].as_object().expect("an object of figures");
        let names: Vec<&str> = figures.keys().map(String::as_str).collect();
        let mut expected = load.figures().to_vec();
        expected.sort_unstable();
        assert_eq!(names, expected, "{line}");
        for (name, figure) in figures {
            let number = figure.as_f64().unwrap_or_else(|| panic!("{name}: {line}"));
            assert!(number.is_finite() && number > 0.0, "{name}: {line}");
        }
        assert!(value.get("error").is_none(), "{line}");
        if load == Load::Concurrent {
            assert_eq!(
                figures["runs"].as_u64(),
                Some(300),
                "one finished run for each of the 300 arrivals: {line}"
            );
        }
        let after = (support::listing(&parent), support::listing(&cwd));
        assert_eq!(after, before, "the load's directory is gone: {line}");
        case.finish();
    }

    #[test]
    fn the_built_binary_prints_one_line_of_the_burst_figures() {
        measured(Load::Burst);
    }

    #[test]
    fn the_built_binary_prints_one_line_of_the_concurrent_figures() {
        measured(Load::Concurrent);
    }

    #[test]
    fn the_built_binary_prints_one_line_of_the_recovery_figures() {
        measured(Load::Recovery);
    }

    #[test]
    fn growth_over_a_prefix_of_its_mix_prints_empty_figures() {
        let case = Fixture::new("load-growth");
        let figures = load::growth(case.root(), 90);
        assert_eq!(figures, Err(Word::Reading));
        assert_eq!(
            load::line(Load::Growth, &figures),
            r#"{"v":1,"load":"growth","figures":{},"error":"reading"}"#
        );
        assert_eq!(
            support::listing(case.root()),
            [],
            "the footprint removed its run"
        );
        case.finish();
    }

    #[test]
    fn growth_over_a_prefix_makes_its_stores_ahead_of_its_reading() {
        let case = Fixture::new("load-growth-stores");
        let mut long = case.dir(&"l".repeat(200), 0o700);
        for name in ["o".repeat(200), "n".repeat(200)] {
            long = case.keep(&long.join(name), true);
            fs::create_dir(&long).expect("a long name");
            fs::set_permissions(&long, Permissions::from_mode(0o700)).expect("the mode is set");
        }
        let figures = load::growth(&long, 90);
        assert_eq!(
            figures,
            Err(Word::Workload),
            "a store path past the record store's bound fails the footprint ahead of its reading"
        );
        assert_eq!(
            load::line(Load::Growth, &figures),
            r#"{"v":1,"load":"growth","figures":{},"error":"workload"}"#
        );
        let left = support::listing(&long);
        let [(run, _)] = &left[..] else {
            panic!("the footprint's run directory stays with the store it made: {left:?}")
        };
        assert!(run.starts_with("growth-0-"), "{run}");
        let records = case.keep(&case.keep(&long.join(run), true).join(RECORDS), true);
        case.engine(&records.join(tod_store_sqlite::FILE_NAME));
        case.finish();
    }

    #[test]
    fn each_load_prints_a_reading_its_bench_takes_and_refuses_a_short_or_unbounded_one() {
        use tod::Footprint;
        use tod::burst::Reading;
        use tod::recovery::Drained;

        let refused = |load: Load| {
            let name = load.name();
            format!(r#"{{"v":1,"load":"{name}","figures":{{}},"error":"reading"}}"#)
        };
        let whole = Reading {
            stored: 1_920,
            duplicates: 640,
            burst_intake: 531.5,
            oldest_pending_age: 3.538,
        };
        let burst = |reading: Reading| load::line(Load::Burst, &load::burst_figures(&reading));
        assert_eq!(
            burst(whole),
            r#"{"v":1,"load":"burst","figures":{"burst_intake":531.5,"oldest_pending_age":3.538}}"#
        );
        for part in [
            Reading {
                stored: 1_919,
                ..whole
            },
            Reading {
                duplicates: 639,
                ..whole
            },
            Reading {
                burst_intake: f64::INFINITY,
                ..whole
            },
            Reading {
                oldest_pending_age: f64::NAN,
                ..whole
            },
            Reading {
                oldest_pending_age: 0.0,
                ..whole
            },
        ] {
            assert_eq!(burst(part), refused(Load::Burst), "{part:?}");
        }
        let drained = Drained {
            polls: 6,
            claims: 384,
            contexts: 384,
            steps: 384,
            items: 384,
            elapsed: std::time::Duration::from_millis(2_500),
        };
        let recovery =
            |drained: Drained| load::line(Load::Recovery, &load::recovery_figures(&drained));
        assert_eq!(
            recovery(drained),
            r#"{"v":1,"load":"recovery","figures":{"recovery_throughput":153.6,"items":384}}"#
        );
        for part in [
            Drained {
                items: 383,
                ..drained
            },
            Drained {
                steps: 383,
                ..drained
            },
            Drained {
                elapsed: std::time::Duration::ZERO,
                ..drained
            },
        ] {
            assert_eq!(recovery(part), refused(Load::Recovery), "{part:?}");
        }
        let footprint = Footprint {
            events: 100_000,
            writes: 75_000,
            distinct_bytes: 307_200_000,
            bytes: 400_012_345,
        };
        let growth = |taken: Footprint| load::line(Load::Growth, &load::growth_figures(&taken));
        assert_eq!(
            growth(footprint),
            r#"{"v":1,"load":"growth","figures":{"hot_bytes":400012345,"bytes_per_event":4000.12345,"events":100000}}"#
        );
        let benches = [
            tod::burst::line("burst_intake", &whole),
            tod::burst::line("oldest_pending_age", &whole),
            tod::drained_line(&drained),
            tod::measured_line("hot_bytes", &footprint),
            tod::measured_line("bytes_per_event", &footprint),
        ];
        let values = ["531.5", "3.538", "153.6", "400012345", "4000.12345"];
        let slower = Drained {
            elapsed: std::time::Duration::from_secs(5),
            ..drained
        };
        assert_eq!(
            recovery(slower),
            r#"{"v":1,"load":"recovery","figures":{"recovery_throughput":76.8,"items":384}}"#
        );
        let smaller = Footprint {
            bytes: 350_000_000,
            ..footprint
        };
        assert_eq!(
            growth(smaller),
            r#"{"v":1,"load":"growth","figures":{"hot_bytes":350000000,"bytes_per_event":3500,"events":100000}}"#
        );
        let other = Reading {
            burst_intake: 12.5,
            oldest_pending_age: 0.25,
            ..whole
        };
        assert_eq!(
            burst(other),
            r#"{"v":1,"load":"burst","figures":{"burst_intake":12.5,"oldest_pending_age":0.25}}"#
        );
        for (bench, value) in benches.iter().zip(values) {
            let bench = bench.as_deref().expect("the bench takes the reading");
            let tail = format!(r#""value": {value}}}"#);
            assert!(
                bench.ends_with(&tail),
                "each figure is its bench's value: {bench}"
            );
        }
        let case = Fixture::new("load-bench-refusals");
        for part in [
            Footprint {
                events: 99_999,
                ..footprint
            },
            Footprint {
                writes: 74_999,
                ..footprint
            },
            Footprint {
                bytes: 300_000_000,
                ..footprint
            },
        ] {
            assert_eq!(growth(part), refused(Load::Growth), "{part:?}");
            for measure in tod::MEASURED {
                let line = tod::footprint::run(measure, case.root(), |_| Ok(part));
                let unread = "the bench failed to read a line from the footprint";
                assert!(
                    line.as_ref().is_err_and(|line| line.starts_with(unread)),
                    "the footprint's bench refuses the reading that the load refuses: {line:?}"
                );
            }
        }
        for measure in tod::MEASURED {
            assert_eq!(
                tod::footprint::run(measure, case.root(), |_| Ok(footprint)),
                Ok(tod::measured_line(measure, &footprint).expect("a whole footprint's line")),
                "the footprint's bench prints the reading that the load prints"
            );
        }
        assert_eq!(
            support::listing(case.root()),
            [],
            "each run of the bench removed its directory"
        );
        case.finish();
    }

    #[test]
    fn the_line_holds_each_name_once_and_refuses_a_value_outside_finite_positive() {
        let printed = |figures: Vec<Figure>| load::line(Load::Concurrent, &Ok(figures));
        assert_eq!(
            printed(vec![Figure::Value(0.001), Figure::Count(0)]),
            r#"{"v":1,"load":"concurrent","figures":{"oldest_pending_age":0.001,"runs":0}}"#
        );
        assert_eq!(
            printed(vec![Figure::Value(1e21), Figure::Count(u64::MAX)]),
            r#"{"v":1,"load":"concurrent","figures":{"oldest_pending_age":1000000000000000000000,"runs":18446744073709551615}}"#
        );
        let refused = r#"{"v":1,"load":"concurrent","figures":{},"error":"reading"}"#;
        for figures in [
            vec![Figure::Value(f64::NAN), Figure::Count(300)],
            vec![Figure::Value(f64::INFINITY), Figure::Count(300)],
            vec![Figure::Value(f64::NEG_INFINITY), Figure::Count(300)],
            vec![Figure::Value(0.0), Figure::Count(300)],
            vec![Figure::Value(-0.0), Figure::Count(300)],
            vec![Figure::Value(-1.5), Figure::Count(300)],
            vec![Figure::Value(1.5)],
            vec![Figure::Value(1.5), Figure::Count(300), Figure::Count(1)],
            Vec::new(),
        ] {
            assert_eq!(printed(figures.clone()), refused, "{figures:?}");
        }
        for (word, said) in [
            (Word::Directory, "directory"),
            (Word::Workload, "workload"),
            (Word::Reading, "reading"),
            (Word::Stalled, "stalled"),
        ] {
            for load in Load::ALL {
                let name = load.name();
                let line = format!(r#"{{"v":1,"load":"{name}","figures":{{}},"error":"{said}"}}"#);
                assert_eq!(load::line(load, &Err(word)), line);
                let parsed: serde_json::Value = serde_json::from_str(&line).expect("JSON");
                assert_eq!(parsed["figures"], serde_json::json!({}));
            }
        }
    }

    #[test]
    fn the_burst_workload_under_clocks_that_put_the_age_at_150_prints_150() {
        use std::time::Duration;
        use tod::burst::{self, Workload};
        use tod_core::ports::wiring::InMemoryPorts;

        let workload = Workload::new(burst::SEED).expect("the workload builds");
        let memory = InMemoryPorts::new(burst::SEED);
        let (hosts, steps) = ([0, 0, 150_000], [1, 150_000, 1]);
        let calls = std::cell::Cell::new(0);
        let host = || {
            let call = calls.get();
            calls.set(call + 1);
            memory.record_store().advance(steps[call]);
            Duration::from_millis(hosts[call])
        };
        let push = |source: &_, arrival: &tod_core::ports::intake::Arrival| {
            Ok(memory.intake().push(source, arrival.clone()))
        };
        let reading = burst::drive(&memory.ports(), &workload, &push, &host);
        let reading = reading.expect("the burst takes its reading");
        assert_eq!(
            load::line(Load::Burst, &load::burst_figures(&reading)),
            r#"{"v":1,"load":"burst","figures":{"burst_intake":12.8,"oldest_pending_age":150}}"#
        );
    }

    #[test]
    fn a_failed_workload_reads_status_0_with_empty_figures_and_an_error_word() {
        let case = Fixture::new("load-failed");
        let (open, cwd) = (case.dir("open", 0o777), case.dir("cwd", 0o700));
        let sticky = case.dir("sticky", 0o1777);
        let file = case.file("file");
        for (load, parent) in [(Load::Recovery, &open), (Load::Burst, &file)] {
            let output = binary(
                &words(&["load", load.name(), "--json"]),
                parent,
                &cwd,
                LineOn::Stdout,
            );
            assert_eq!(output.status.code(), Some(0), "{output:?}");
            assert_eq!(output.stderr, b"", "{output:?}");
            let (line, value) = one_line(&output.stdout);
            let name = load.name();
            let expected =
                format!(r#"{{"v":1,"load":"{name}","figures":{{}},"error":"directory"}}"#);
            assert_eq!(line, expected);
            assert_eq!(value["figures"], serde_json::json!({}));
        }
        assert_eq!(
            support::listing(&open),
            [],
            "a parent that others can change takes no directory"
        );
        let mut long = case.dir(&"l".repeat(200), 0o700);
        for name in ["o".repeat(200), "n".repeat(200)] {
            long = case.keep(&long.join(name), true);
            fs::create_dir(&long).expect("a long name");
        }
        fs::set_permissions(&long, Permissions::from_mode(0o1777)).expect("the mode is set");
        let mut roots: Vec<String> = Vec::new();
        for load in [Load::Recovery, Load::Burst] {
            let output = binary(
                &words(&["load", load.name(), "--json"]),
                &long,
                &cwd,
                LineOn::Stdout,
            );
            assert_eq!(output.status.code(), Some(0), "{output:?}");
            assert_eq!(output.stderr, b"", "{output:?}");
            let (line, _) = one_line(&output.stdout);
            let name = load.name();
            assert_eq!(
                line,
                format!(r#"{{"v":1,"load":"{name}","figures":{{}},"error":"workload"}}"#),
                "a store path past the record store's bound fails the workload"
            );
            let left = support::listing(&long).into_iter();
            let left: Vec<String> = left.map(|(root, _)| root).collect();
            let new: Vec<&String> = left.iter().filter(|root| !roots.contains(root)).collect();
            let [root] = new[..] else {
                panic!("the failed {name} load leaves one directory of its own: {left:?}")
            };
            assert_eq!(left.len(), roots.len() + 1, "{name}: {left:?}");
            assert_eq!(mode(&long.join(root)), 0o700, "{name}: {root}");
            roots.push(root.clone());
        }
        assert_eq!(
            support::listing(&long.join(&roots[0])),
            [],
            "the recovery load's directory holds no entry"
        );
        let left = support::listing(&long);
        assert_eq!(
            left.len(),
            2,
            "each failed load's directory stays: {left:?}"
        );
        let mut runs = Vec::new();
        for (name, _) in &left {
            let dir = case.keep(&long.join(name), true);
            assert_eq!(mode(&dir), 0o700, "{name}");
            let held = support::listing(&dir).into_iter();
            runs.extend(held.map(|(run, _)| (dir.join(&run), run)));
        }
        let [(run, name)] = &runs[..] else {
            panic!(
                "the burst driver's run directory stays and the recovery load's is empty: {runs:?}"
            )
        };
        assert!(name.starts_with("burst-0-"), "{name}");
        assert!(
            run.starts_with(long.join(&roots[1])),
            "the burst driver's run stands in the burst load's directory: {run:?}"
        );
        let spool = case.keep(&case.keep(run, true).join("spool"), true);
        case.engine(&spool.join(tod_intake_spool::FILE_NAME));
        case.keep(&spool.join(tod_intake_spool::LOCK_FILE), false);
        let mask = (tod::serve::host::HostFns::system().umask)();
        assert!(
            mask.is_some_and(|mask| mask & 0o700 == 0),
            "the case needs a process mask that reads and keeps the owner's bits: {mask:?}"
        );
        let failed = load::within(&sticky, |dir| {
            let var = case.keep(&case.keep(dir, true).join("var"), true);
            support::private_dirs(&var);
            fs::write(case.keep(&var.join("tod"), false), b"a file").expect("a file at var/tod");
            load::concurrent(dir, &load::host_clock())
        });
        assert_eq!(failed, Err(Word::Workload));
        let line = load::line(Load::Concurrent, &failed);
        assert_eq!(
            line,
            r#"{"v":1,"load":"concurrent","figures":{},"error":"workload"}"#
        );
        assert!(!line.contains('/'), "the line names no path: {line}");
        let left = support::listing(&sticky);
        assert_eq!(left.len(), 1, "the failed load's directory stays: {left:?}");
        assert_eq!(mode(&sticky.join(&left[0].0)), 0o700, "{}", left[0].0);
        assert_eq!(
            support::listing(&cwd),
            [],
            "the working directory stays empty"
        );
        assert_eq!(fs::read(&file).expect("the file reads"), b"a file");
        case.finish();
    }
}

mod ld_4_private_directory {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn nanos() -> u128 {
        let since = SystemTime::now().duration_since(UNIX_EPOCH);
        since.expect("a clock past the epoch").as_nanos()
    }

    #[test]
    fn the_parent_is_an_absolute_tmpdir_and_var_tmp_otherwise() {
        let cases: [(Option<&str>, &str); 6] = [
            (None, "/var/tmp"),
            (Some(""), "/var/tmp"),
            (Some("tmp"), "/var/tmp"),
            (Some("./tmp"), "/var/tmp"),
            (Some("/srv/scratch"), "/srv/scratch"),
            (Some("/"), "/"),
        ];
        for (tmpdir, parent) in cases {
            let named = tmpdir.map(OsString::from);
            assert_eq!(load::parent(named), PathBuf::from(parent), "{tmpdir:?}");
        }
        assert_eq!(load::FALLBACK, "/var/tmp");
        let raw = OsString::from_vec(b"/srv/\xff".to_vec());
        assert_eq!(load::parent(Some(raw.clone())), PathBuf::from(raw));
    }

    #[test]
    fn a_failed_run_leaves_one_directory_of_mode_0700_under_a_sticky_parent() {
        let case = Fixture::new("load-left");
        let parent = case.dir("tmp", 0o1777);
        let before = nanos();
        let failed: Result<(), Word> = load::within(&parent, |dir| {
            let written = case.keep(&case.keep(dir, true).join("written"), false);
            fs::write(written, b"the run's bytes").expect("a file under the directory");
            Err(Word::Workload)
        });
        let after = nanos();
        assert_eq!(failed, Err(Word::Workload));
        let listed = support::listing(&parent);
        assert_eq!(listed.len(), 1, "{listed:?}");
        let name = &listed[0].0;
        let stamp = name
            .strip_prefix(&format!("tod-{}-", std::process::id()))
            .and_then(|stamp| stamp.parse::<u128>().ok())
            .unwrap_or_else(|| panic!("tod-<process id>-<nanoseconds>: {name}"));
        assert!(
            (before..=after).contains(&stamp),
            "{name}: {before} to {after}"
        );
        let dir = parent.join(name);
        assert_eq!(mode(&dir), 0o700, "{name}");
        assert_eq!(
            fs::read(dir.join("written")).expect("the file reads"),
            b"the run's bytes"
        );
        case.finish();
    }

    fn under_umask(mask: &str) {
        let case = Fixture::new("load-umask");
        let (parent, cwd) = (case.dir("tmp", 0o1777), case.dir("cwd", 0o700));
        let output = capture(
            piped("sh")
                .args(["-c", &format!("umask {mask} && exec \"$0\" \"$@\"")])
                .arg(env!("CARGO_BIN_EXE_tod"))
                .args(["load", "recovery", "--json"])
                .env("TMPDIR", &parent)
                .current_dir(&cwd),
            LineOn::Stdout,
        );
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        assert_eq!(output.stderr, b"", "{output:?}");
        let (line, value) = one_line(&output.stdout);
        assert!(value.get("error").is_none(), "{mask}: {line}");
        assert_eq!(value["figures"]["items"], 384, "{line}");
        assert_eq!(
            support::listing(&parent),
            [],
            "the directory is gone: {line}"
        );
        case.finish();
    }

    #[test]
    fn a_load_under_umask_0777_measures_and_removes_its_directory() {
        under_umask("0777");
    }

    #[test]
    fn a_load_under_umask_0022_measures_and_removes_its_directory() {
        under_umask("0022");
    }

    #[test]
    fn a_relative_parent_takes_the_directory_beneath_it() {
        let case = Fixture::new("load-relative");
        let parent = case.dir("tmp", 0o1777);
        let cwd = std::env::current_dir().expect("the working directory");
        let up: PathBuf = cwd.components().skip(1).map(|_| "..").collect();
        let relative = up.join(parent.strip_prefix("/").expect("an absolute parent"));
        assert!(relative.is_relative(), "{relative:?}");
        let made = load::within(&relative, |dir| {
            assert_eq!(
                support::listing(&parent).len(),
                1,
                "the directory stands beneath the parent"
            );
            Ok::<_, Word>(dir.to_path_buf())
        });
        let made = made.expect("the run measures");
        assert!(made.is_absolute(), "{made:?}");
        assert_eq!(support::listing(&parent), [], "the directory is gone");
        case.finish();
    }

    #[test]
    fn a_directory_under_a_set_group_id_parent_holds_mode_0700() {
        let case = Fixture::new("load-setgid");
        let parent = case.dir("tmp", 0o2700);
        assert_eq!(
            mode(&parent),
            0o2700,
            "the parent holds the set-group-id bit"
        );
        let failed: Result<(), Word> = load::within(&parent, |dir| {
            case.keep(dir, true);
            Err(Word::Workload)
        });
        assert_eq!(failed, Err(Word::Workload));
        let listed = support::listing(&parent);
        assert_eq!(listed.len(), 1, "{listed:?}");
        assert_eq!(mode(&parent.join(&listed[0].0)), 0o700, "{}", listed[0].0);
        case.finish();
    }

    #[test]
    fn a_line_that_cannot_be_written_reads_status_1_and_one_line_on_standard_error() {
        let case = Fixture::new("load-unwritten");
        let cwd = case.dir("cwd", 0o700);
        let file = case.file("file");
        let (read, write) = std::io::pipe().expect("a pipe");
        drop(read);
        let output = capture(
            piped(env!("CARGO_BIN_EXE_tod"))
                .args(["load", "burst", "--json"])
                .env("TMPDIR", &file)
                .current_dir(&cwd)
                .stdout(write),
            LineOn::Stderr,
        );
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert_eq!(
            String::from_utf8_lossy(&output.stderr),
            "tod load: standard output failed\n"
        );
        case.finish();
    }

    #[test]
    fn a_measured_run_removes_its_directory_by_name_alone() {
        let case = Fixture::new("load-removed");
        let parent = case.dir("tmp", 0o1777);
        let made = load::within(&parent, |dir| Ok::<_, Word>(dir.to_path_buf()));
        let made = made.expect("the run measures");
        assert!(made.starts_with(&parent), "{made:?}");
        assert_eq!(support::listing(&parent), [], "the directory is gone");
        let kept = load::within(&parent, |dir| {
            let kept = case.keep(&case.keep(dir, true).join("kept"), false);
            fs::write(kept, b"kept").expect("a file under the directory");
            Ok::<_, Word>(dir.to_path_buf())
        });
        assert_eq!(
            kept,
            Err(Word::Directory),
            "a directory that holds an entry stays"
        );
        let listed = support::listing(&parent);
        assert_eq!(listed.len(), 1, "{listed:?}");
        let file = parent.join(&listed[0].0).join("kept");
        assert_eq!(fs::read(file).expect("the file reads"), b"kept");
        let file = case.file("file");
        let unmade = load::within(&file, |_| -> Result<(), Word> { panic!("no run") });
        assert_eq!(unmade, Err(Word::Directory));
        let open = case.dir("open", 0o777);
        let closed = case.keep(&open.join("closed"), true);
        fs::create_dir(&closed).expect("a directory beneath the open one");
        fs::set_permissions(&closed, Permissions::from_mode(0o700)).expect("the mode is set");
        let beneath = load::within(&closed, |_| -> Result<(), Word> { panic!("no run") });
        assert_eq!(
            beneath,
            Err(Word::Directory),
            "a directory above the parent is open"
        );
        assert_eq!(
            support::listing(&closed),
            [],
            "a refused chain takes no directory"
        );
        case.finish();
    }
}

mod ld_5_concurrent_ends_300_runs {
    use super::*;
    use std::collections::BTreeMap;
    use std::sync::atomic::AtomicUsize;
    use std::sync::{Mutex, PoisonError};
    use tod::serve::run::{Wait, Woke};
    use tod::serve::setup::Opened;
    use tod::serve::wire::{self, Fixed};
    use tod_core::port_error::{PortError, PortErrorKind};
    use tod_core::ports::clock::InMemoryClock;
    use tod_core::ports::intake::{Batch, Intake};
    use tod_core::ports::record_store::{
        CommitError, DueIndex, IndexEntry, PageLimit, PendingSummary, Record, RecordKind,
        RecordStore, Transaction, Versioned,
    };
    use tod_core::ports::runner::{RunPoll, Runner, Submitted};
    use tod_core::ports::wiring::Ports;
    use tod_core::records::{
        Authority, ContentHash, CorrelationId, DeliveryId, DeliveryKey, EventId, EventStatus, Key,
        Position, SourceId, TaskId, TaskState,
    };
    use tod_core::run::RunReply;
    use tod_host_os::{OsClock, OsEntropy};
    use tod_intake_spool::IntakeSpool;

    fn grants_no_publish(records: &dyn RecordStore) {
        let scope = support::registered(records);
        let row = records.get(&Key::Scope(scope)).expect("a read");
        let Some(Record::Scope(row)) = row.map(Versioned::into_record) else {
            panic!("the registered scope's row reads")
        };
        assert_eq!(
            row.authority,
            Authority::empty().with_read(CompartmentId::of(scope)),
            "the load's set-up registers its scope with the empty publish set"
        );
    }

    fn set_up(case: &Fixture) -> support::StoreClock {
        let clock = support::StoreClock::at(START);
        let opened = load::set_up(case.root(), &clock.host()).expect("the service's set-up");
        case.stores(case.root(), &*opened.records);
        grants_no_publish(&*opened.records);
        clock
    }

    #[test]
    fn concurrent_leaves_300_events_handled_300_tasks_done_and_a_drained_spool() {
        let case = Fixture::new("load-concurrent");
        let clock = set_up(&case);
        let layout = case.layout();
        let spool = IntakeSpool::open(&layout.data().join(SPOOL)).expect("the spool opens");
        let first = spool
            .last(&support::source())
            .expect("the spool's last position");
        drop(spool);
        let ticking = store_clock(|reads| START + 1_000 + reads);
        let figures = load::concurrent(case.root(), &ticking);
        let line = load::line(Load::Concurrent, &figures);
        let figures = figures.expect("the runs end");
        assert_eq!(figures.len(), 2, "{line}");
        assert!(
            matches!(figures[0], Figure::Value(age) if age > 0.0),
            "{line}"
        );
        assert_eq!(figures[1], Figure::Count(300), "{line}");
        let records = support::open_records(&layout, &clock);
        support::ended(&records, load::ARRIVALS);
        let events = support::events(&records);
        let (seed, mix) = (tod::footprint::SEED, tod::mix::events(tod::footprint::SEED));
        let keys: BTreeMap<DeliveryId, ContentHash> = mix[..load::ARRIVALS]
            .iter()
            .map(|event| {
                let key = DeliveryKey::new(&event.delivery_key).expect("a key");
                let payload = tod::mix::payload(seed, event.payload, event.len);
                let id = DeliveryId::new(support::source(), key);
                (id, ContentHash::of(&payload))
            })
            .collect();
        let stored: BTreeMap<DeliveryId, ContentHash> = events
            .iter()
            .map(|event| (event.delivery_id.clone(), event.payload_hash))
            .collect();
        assert_eq!(
            stored, keys,
            "each arrival is a mix event's delivery key with its payload"
        );
        for event in &events {
            assert_eq!(event.kind.as_str(), load::KIND);
            assert_eq!(event.status, EventStatus::Handled);
            assert!(event.subjects.is_empty() && event.correlation_id.is_none());
        }
        grants_no_publish(&records);
        drop(records);
        let spool = IntakeSpool::open(&layout.data().join(SPOOL)).expect("the spool opens");
        let last = spool
            .last(&support::source())
            .expect("the spool's last position");
        let acked = spool
            .acked(&support::source())
            .expect("the spool's acknowledgement");
        assert_eq!(last.get() - first.get(), 300, "one append for each arrival");
        assert_eq!(acked, last, "the acknowledgement covers every append");
        drop(spool);
        case.finish();
    }

    #[test]
    fn a_paused_store_prints_empty_figures_and_leaves_no_task() {
        let ticking: fn(u64) -> u64 = |reads| START + 1_000 + reads;
        let still: fn(u64) -> u64 = |_| START + 1_000;
        for read in [ticking, still] {
            let case = Fixture::new("load-paused");
            let clock = set_up(&case);
            support::pause(&case.layout(), &clock);
            let figures = load::concurrent(case.root(), &store_clock(read));
            assert_eq!(
                figures,
                Err(Word::Stalled),
                "stalled stands ahead of reading"
            );
            assert_eq!(
                load::line(Load::Concurrent, &figures),
                r#"{"v":1,"load":"concurrent","figures":{},"error":"stalled"}"#
            );
            let records = support::open_records(&case.layout(), &clock);
            assert_eq!(support::tasks(&records), [], "the pause makes no task");
            let events = support::events(&records);
            assert_eq!(events.len(), 300, "the paused take-in stores the arrivals");
            assert!(
                events
                    .iter()
                    .all(|event| event.status == EventStatus::Pending)
            );
            drop(records);
            case.finish();
        }
    }

    #[test]
    fn the_age_follows_the_store_clock_by_its_schedule() {
        let mut ages = Vec::new();
        for (jump_at, by) in [(100, 9_000), (200, 21_250)] {
            let case = Fixture::new("load-schedule");
            let clock = set_up(&case);
            let at = START + 1_000;
            let schedule = store_clock(move |reads| if reads < jump_at { at } else { at + by });
            let figures = load::concurrent(case.root(), &schedule);
            let age = by as f64 / 1_000.0;
            assert_eq!(figures, Ok(vec![Figure::Value(age), Figure::Count(300)]));
            let line = load::line(Load::Concurrent, &figures);
            assert_eq!(
                line,
                format!(
                    r#"{{"v":1,"load":"concurrent","figures":{{"oldest_pending_age":{age},"runs":300}}}}"#
                )
            );
            support::ended(&support::open_records(&case.layout(), &clock), 300);
            ages.push(line);
            case.finish();
        }
        assert!(
            ages[0].contains(":9,") && ages[1].contains(":21.25,"),
            "{ages:?}"
        );
        let case = Fixture::new("load-still");
        let clock = set_up(&case);
        let still = store_clock(|_| START + 1_000);
        let figures = load::concurrent(case.root(), &still);
        assert_eq!(figures, Err(Word::Reading));
        assert_eq!(
            load::line(Load::Concurrent, &figures),
            r#"{"v":1,"load":"concurrent","figures":{},"error":"reading"}"#,
            "an age of zero is no value above zero"
        );
        support::ended(&support::open_records(&case.layout(), &clock), 300);
        case.finish();
    }

    #[test]
    fn the_age_is_the_greatest_sample_of_two_jumps() {
        let case = Fixture::new("load-two-jumps");
        let clock = set_up(&case);
        let at = START + 1_000;
        let schedule = store_clock(move |reads| match reads {
            0..100 => at,
            100..200 => at + 9_000,
            _ => at + 21_250,
        });
        let figures = load::concurrent(case.root(), &schedule);
        assert_eq!(figures, Ok(vec![Figure::Value(21.25), Figure::Count(300)]));
        support::ended(&support::open_records(&case.layout(), &clock), 300);
        case.finish();
    }

    /// The first jump ages the initial pending events; the second tests which timestamp supplies the age baseline.
    struct Aging {
        runner: Arc<dyn Runner>,
        records: Arc<dyn RecordStore>,
        clock: support::StoreClock,
        jumps: [u64; 2],
        seen: Mutex<Vec<u64>>,
    }

    impl Runner for Aging {
        fn submit(&self, run: CorrelationId, task: TaskId) -> Result<Submitted, PortError> {
            let pending = self.records.pending_event_summary(&support::source());
            let oldest = pending.expect("the pending summary reads").oldest();
            let oldest = oldest.expect("the run's event is pending").as_millis();
            let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
            if seen.len() < 2 && seen.last().is_none_or(|first| oldest > *first) {
                self.clock.advance(self.jumps[seen.len()]);
                seen.push(oldest);
            }
            drop(seen);
            self.runner.submit(run, task)
        }

        fn poll(&self, run: CorrelationId, task: TaskId) -> Result<RunPoll, PortError> {
            self.runner.poll(run, task)
        }

        fn answer(
            &self,
            run: CorrelationId,
            task: TaskId,
            seq: u64,
            reply: RunReply,
        ) -> Result<(), PortError> {
            self.runner.answer(run, task, seq, reply)
        }

        fn stop(&self, run: CorrelationId, task: TaskId) -> Result<(), PortError> {
            self.runner.stop(run, task)
        }
    }

    #[test]
    fn the_age_at_a_later_jump_counts_from_the_oldest_event_still_pending() {
        let case = Fixture::new("load-later-jump");
        let clock = support::StoreClock::at(START);
        let opened = load::set_up(case.root(), &clock.host()).expect("the service's set-up");
        case.stores(case.root(), &*opened.records);
        let fixed = Fixed::default();
        let runner = Arc::new(Aging {
            runner: fixed.runner.clone(),
            records: opened.records.clone(),
            clock: clock.clone(),
            jumps: [9_000, 21_250],
            seen: Mutex::default(),
        });
        let figures = load::drive(&opened, host_ports(&opened, &fixed), runner.clone());
        drop(opened);
        let seen = runner.seen.lock().unwrap_or_else(PoisonError::into_inner);
        assert_eq!(
            *seen,
            [START, START + 9_000],
            "the second jump finds each event of the first time handled and a later one pending"
        );
        drop(seen);
        drop(runner);
        assert_eq!(
            figures,
            Ok(vec![Figure::Value(21.25), Figure::Count(300)]),
            "the first events are 9 seconds old at the first jump and handled ahead of the second, which \
             finds the oldest pending event 21.25 seconds old"
        );
        support::ended(&support::open_records(&case.layout(), &clock), 300);
        case.finish();
    }

    #[test]
    fn the_load_holds_300_arrivals_a_bound_of_64_steps_and_the_kind_load_concurrent() {
        assert_eq!(
            (load::ARRIVALS, load::STALL, load::KIND),
            (300, 64, "load.concurrent")
        );
    }

    #[test]
    fn the_traced_load_counts_its_source_once() {
        use rusqlite::trace::{TraceEvent, TraceEventCodes};
        use tod_store_sqlite::{FILE_NAME, SqliteStore};

        let case = Fixture::new("load-traced");
        let ticking = store_clock(|reads| START + 1_000 + reads);
        let opened = load::set_up(case.root(), &ticking).expect("the service's set-up");
        case.stores(case.root(), &*opened.records);
        let texts = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&texts);
        let record = move |traced: TraceEvent<'_>| {
            if let TraceEvent::Stmt(statement, _) = traced {
                let mut texts = sink.lock().unwrap_or_else(PoisonError::into_inner);
                texts.push(statement.sql().into_owned());
            }
        };
        let file = case.layout().data().join(RECORDS).join(FILE_NAME);
        let mut connection = rusqlite::Connection::open(file).expect("open the store file");
        connection
            .trace_v2(TraceEventCodes::SQLITE_TRACE_STMT, Some(record))
            .expect("install the trace");
        let traced = SqliteStore::from_connection(connection, ticking.clone());
        let fixed = Fixed::default();
        let mut ports = host_ports(&opened, &fixed);
        ports.record_store = Arc::new(traced.expect("adopt the connection"));
        let figures = load::drive(&opened, ports, fixed.runner.clone());
        drop(opened);
        assert!(
            matches!(
                figures.as_deref(),
                Ok([Figure::Value(_), Figure::Count(300)])
            ),
            "{figures:?}"
        );
        let texts = std::mem::take(&mut *texts.lock().unwrap_or_else(PoisonError::into_inner));
        let counts = texts.iter().filter(|sql| {
            sql.contains("INDEXED BY record_pending_source") && sql.contains("pending_since")
        });
        assert_eq!(counts.count(), 1, "the reads of the pending index's times");
        let full = texts.iter().filter(|sql| {
            sql.starts_with("UPDATE main.record SET") && sql.contains("delivery = :delivery")
        });
        assert_eq!(full.count(), 0, "the runs of the full update");
        let kept = texts
            .iter()
            .filter(|sql| sql.contains("delivery IS :delivery"));
        assert_ne!(kept.count(), 0, "the runs of the kept update");
        support::ended(
            &support::open_records(&case.layout(), &support::StoreClock::at(START)),
            300,
        );
        case.finish();
    }

    fn positions(case: &Fixture) -> (u64, u64) {
        let spool = IntakeSpool::open(&case.layout().data().join(SPOOL)).expect("the spool opens");
        let last = spool
            .last(&support::source())
            .expect("the spool's last position");
        let acked = spool
            .acked(&support::source())
            .expect("the spool's acknowledgement");
        (last.get(), acked.get())
    }

    #[test]
    fn a_root_that_holds_work_takes_no_append() {
        let case = Fixture::new("load-used");
        let clock = set_up(&case);
        let ticking = store_clock(|reads| START + 1_000 + reads);
        let ran = load::concurrent(case.root(), &ticking);
        assert!(ran.is_ok(), "{ran:?}");
        let before = positions(&case);
        assert_eq!(
            before.0, before.1,
            "the spool is drained ahead of the second load"
        );
        let again = load::concurrent(case.root(), &load::host_clock());
        assert_eq!(
            again,
            Err(Word::Workload),
            "the root holds the first load's work"
        );
        assert_eq!(positions(&case), before, "no append");
        support::ended(&support::open_records(&case.layout(), &clock), 300);
        case.finish();
        let case = Fixture::new("load-events");
        let clock = set_up(&case);
        support::pause(&case.layout(), &clock);
        let paused = load::concurrent(case.root(), &store_clock(|reads| START + 1_000 + reads));
        assert_eq!(paused, Err(Word::Stalled));
        let before = positions(&case);
        assert_eq!(
            before.0, before.1,
            "the spool is drained ahead of the second load"
        );
        let records = support::open_records(&case.layout(), &clock);
        assert_eq!(
            support::tasks(&records).len(),
            0,
            "the root holds events alone"
        );
        drop(records);
        let again = load::concurrent(case.root(), &load::host_clock());
        assert_eq!(again, Err(Word::Workload), "the root holds events");
        assert_eq!(positions(&case), before, "no append");
        let records = support::open_records(&case.layout(), &clock);
        assert_eq!(support::events(&records).len(), 300);
        assert_eq!(support::tasks(&records).len(), 0);
        drop(records);
        case.finish();
        let case = Fixture::new("load-queued");
        let clock = set_up(&case);
        support::append(&case.layout(), &["queued"]);
        let spool = IntakeSpool::open(&case.layout().data().join(SPOOL)).expect("the spool opens");
        let last = spool
            .last(&support::source())
            .expect("the spool's last position");
        drop(spool);
        let queued = load::concurrent(case.root(), &load::host_clock());
        assert_eq!(queued, Err(Word::Workload), "the spool holds a delivery");
        let records = support::open_records(&case.layout(), &clock);
        assert_eq!(support::events(&records).len(), 0);
        assert_eq!(support::tasks(&records).len(), 0);
        drop(records);
        let spool = IntakeSpool::open(&case.layout().data().join(SPOOL)).expect("the spool opens");
        assert_eq!(spool.last(&support::source()), Ok(last), "no append");
        drop(spool);
        case.finish();
    }

    /// If the start-line writer holds the stdout lock, the wait returns `Woke::Done` only after the writer releases
    /// the lock.
    fn done_behind_the_start_line() -> Wait {
        Box::new(|_| {
            drop(std::io::stdout().lock());
            Woke::Done
        })
    }

    fn host_ports(opened: &Opened, fixed: &Fixed) -> Ports {
        let entropy = OsEntropy::system().expect("the random device opens");
        wire::service_ports(
            opened,
            fixed,
            Arc::new(OsClock::system()),
            Arc::new(entropy),
        )
    }

    /// `Closing` passes each read to the spool. It answers `Unavailable` to the first `closed` acknowledgements
    /// through the spool's last position, counts them in `refused`, and passes every other one to the spool.
    struct Closing {
        spool: Arc<IntakeSpool>,
        closed: usize,
        refused: AtomicUsize,
    }

    impl Intake for Closing {
        fn read(&self, source: &SourceId, after: Position, max: usize) -> Result<Batch, PortError> {
            self.spool.read(source, after, max)
        }

        fn ack(&self, source: &SourceId, through: Position) -> Result<(), PortError> {
            let last = self.spool.last(source) == Ok(through);
            if !last || self.refused.load(Ordering::SeqCst) == self.closed {
                return self.spool.ack(source, through);
            }
            self.refused.fetch_add(1, Ordering::SeqCst);
            Err(PortError::new(
                PortErrorKind::Unavailable,
                "the planted acknowledgement failed",
            ))
        }

        fn last(&self, source: &SourceId) -> Result<Position, PortError> {
            self.spool.last(source)
        }
    }

    /// Runs `load::drive` over the service's ports of `opened` with `Closing` as the intake. Answers the
    /// figures and the count of refused acknowledgements.
    fn closing(opened: &Opened, closed: usize) -> (Result<Vec<Figure>, Word>, usize) {
        let fixed = Fixed::default();
        let mut ports = host_ports(opened, &fixed);
        let intake = Arc::new(Closing {
            spool: opened.spool.clone(),
            closed,
            refused: AtomicUsize::new(0),
        });
        ports.intake = intake.clone();
        let figures = load::drive(opened, ports, fixed.runner.clone());
        (figures, intake.refused.load(Ordering::SeqCst))
    }

    #[test]
    fn a_last_acknowledgement_that_fails_ends_the_load_as_stalled_and_leaves_its_directory() {
        let case = Fixture::new("load-unacked");
        let parent = case.dir("tmp", 0o1777);
        let (mut root, mut driven) = (PathBuf::new(), None);
        let figures = load::within(&parent, |dir| {
            let (run, opened) = load::open_on_host(case.keep(dir, true).as_path())?;
            root = case.keep(run.path(), true);
            case.stores(&root, &*opened.records);
            let (figures, refused) = closing(&opened, usize::MAX);
            driven = Some((figures.clone(), refused));
            figures
        });
        let (driven, refused) = driven.expect("the load ran");
        assert_eq!(driven, Err(Word::Stalled), "the figures of the load");
        assert_eq!(figures, Err(Word::Stalled), "the load's directory stays");
        assert_eq!(
            load::line(Load::Concurrent, &figures),
            r#"{"v":1,"load":"concurrent","figures":{},"error":"stalled"}"#,
            "the line holds no figure of runs"
        );
        assert!(refused > 1, "the take-in went on over {refused} refusals");
        let left = support::listing(&parent);
        assert_eq!(left.len(), 1, "the load's directory stands: {left:?}");
        let dir = parent.join(&left[0].0);
        assert_eq!(mode(&dir), 0o700, "{}", left[0].0);
        assert!(root.starts_with(&dir), "{root:?} under {dir:?}");
        let layout = Layout::new(&root).expect("the case root resolves");
        let clock = support::StoreClock::at(START);
        support::ended(&support::open_records(&layout, &clock), load::ARRIVALS);
        let spool = IntakeSpool::open(&layout.data().join(SPOOL)).expect("the spool opens");
        let last = spool.last(&support::source()).expect("the last position");
        let acked = spool
            .acked(&support::source())
            .expect("the acknowledgement");
        assert!(
            acked < last,
            "the spool that stands holds a delivery past {acked:?}, up to {last:?}"
        );
        drop(spool);
        case.finish();
    }

    #[test]
    fn a_last_acknowledgement_that_fails_once_and_then_passes_leaves_the_figures() {
        let case = Fixture::new("load-acked-later");
        let clock = support::StoreClock::at(START);
        let ticking = store_clock(|reads| START + 1_000 + reads);
        let opened = load::set_up(case.root(), &ticking).expect("the service's set-up");
        case.stores(case.root(), &*opened.records);
        let (figures, refused) = closing(&opened, 1);
        drop(opened);
        assert_eq!(refused, 1, "one acknowledgement failed");
        assert!(
            matches!(
                figures.as_deref(),
                Ok([Figure::Value(_), Figure::Count(300)])
            ),
            "{figures:?}"
        );
        assert_eq!(
            positions(&case).0,
            positions(&case).1,
            "a later acknowledgement drained the spool"
        );
        support::ended(&support::open_records(&case.layout(), &clock), 300);
        case.finish();
    }

    /// `Expiring` passes each call to `runner`. After each submit that `runner` accepts, it counts the submit in
    /// `started` and moves the store's clock forward by the deadline of a run.
    struct Expiring {
        runner: Arc<dyn Runner>,
        clock: support::StoreClock,
        started: AtomicUsize,
    }

    impl Runner for Expiring {
        fn submit(&self, run: CorrelationId, task: TaskId) -> Result<Submitted, PortError> {
            let answer = self.runner.submit(run, task);
            if answer.is_ok() {
                self.started.fetch_add(1, Ordering::SeqCst);
                self.clock.advance(tod::serve::run::LIMITS.deadline_ms);
            }
            answer
        }

        fn poll(&self, run: CorrelationId, task: TaskId) -> Result<RunPoll, PortError> {
            self.runner.poll(run, task)
        }

        fn answer(
            &self,
            run: CorrelationId,
            task: TaskId,
            seq: u64,
            reply: RunReply,
        ) -> Result<(), PortError> {
            self.runner.answer(run, task, seq, reply)
        }

        fn stop(&self, run: CorrelationId, task: TaskId) -> Result<(), PortError> {
            self.runner.stop(run, task)
        }
    }

    #[test]
    fn runs_that_end_at_their_deadline_over_a_drained_intake_read_stalled_at_the_bound() {
        let case = Fixture::new("load-deadline");
        let clock = support::StoreClock::at(START);
        let opened = load::set_up(case.root(), &clock.host()).expect("the service's set-up");
        case.stores(case.root(), &*opened.records);
        let fixed = Fixed::default();
        let runner = Arc::new(Expiring {
            runner: fixed.runner.clone(),
            clock: clock.clone(),
            started: AtomicUsize::new(0),
        });
        let mut ports = host_ports(&opened, &fixed);
        let store = watching(&mut ports, |_, rows| rows);
        let figures = load::drive(&opened, ports, runner.clone());
        drop(opened);
        assert_eq!(figures, Err(Word::Stalled));
        let moved = 3 * (load::ARRIVALS.div_ceil(tod_core::ports::intake::COMMIT_BOUND) - 1) + 1;
        let steps = moved + 64;
        let after_a_step = [
            Call::Get(Key::SourceCursor(support::source())),
            Call::Other("pending_event_summary"),
            Call::Other("now"),
        ];
        let calls = store.calls.lock().unwrap_or_else(PoisonError::into_inner);
        let stepped = calls.windows(3).filter(|calls| *calls == after_a_step);
        assert_eq!(
            stepped.count(),
            steps,
            "after each step the load reads the cursor, the pending summary and the store's clock; the take-in \
             of step {moved} is the last that moves the cursor, and 64 steps follow it"
        );
        drop(calls);
        drop(store);
        assert_eq!(
            runner.started.load(Ordering::SeqCst),
            (steps + 1) / 3,
            "a run takes three steps, a claim, a start and an end at its deadline"
        );
        let records = support::open_records(&case.layout(), &clock);
        assert_eq!(support::events(&records).len(), 300);
        let tasks = support::tasks(&records);
        let running = tasks.iter().filter(|task| task.state == TaskState::Running);
        assert_eq!(
            running.count(),
            tod_core::ports::intake::COMMIT_BOUND,
            "the first chunk's 30 tasks run; claim 31 grants the first again: {tasks:?}"
        );
        assert!(
            tasks.iter().all(|task| task.state != TaskState::Done),
            "no run finished: {tasks:?}"
        );
        drop(records);
        let (last, acked) = positions(&case);
        assert_eq!(acked, last, "the intake is drained");
        case.finish();
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Call {
        Get(Key),
        Scan(RecordKind),
        Other(&'static str),
    }

    /// The rows that a `Watched` store answers to a scan of a kind, from the rows its store holds.
    type Shown = fn(RecordKind, Vec<Versioned>) -> Vec<Versioned>;

    /// `Watched` passes each call to `store` and keeps the calls in their order. A scan answers the store's
    /// rows as `shown` gives them.
    struct Watched {
        store: Arc<dyn RecordStore>,
        calls: Mutex<Vec<Call>>,
        shown: Shown,
    }

    impl Watched {
        fn log(&self, call: Call) {
            let mut calls = self.calls.lock().unwrap_or_else(PoisonError::into_inner);
            calls.push(call);
        }
    }

    macro_rules! passed {
        ($(fn $name:ident($($arg:ident: $ty:ty),*) -> $ret:ty;)*) => {$(
            fn $name(&self, $($arg: $ty),*) -> $ret {
                self.log(Call::Other(stringify!($name)));
                self.store.$name($($arg),*)
            }
        )*};
    }

    impl RecordStore for Watched {
        fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
            self.log(Call::Get(key.clone()));
            self.store.get(key)
        }

        fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
            self.log(Call::Scan(kind));
            self.store.scan(kind).map(|rows| (self.shown)(kind, rows))
        }

        passed! {
            fn max_version() -> u64;
            fn now() -> Result<Timestamp, PortError>;
            fn event_by_delivery(delivery: &DeliveryId) -> Result<Option<Versioned>, PortError>;
            fn pending_event_summary(source: &SourceId) -> Result<PendingSummary, PortError>;
            fn pending_events_by_correlation(id: CorrelationId, after: Option<EventId>, limit: PageLimit) -> Result<Vec<Versioned>, PortError>;
            fn open_waits_of_task(task: TaskId, after: Option<CorrelationId>, limit: PageLimit) -> Result<Vec<Versioned>, PortError>;
            fn records_with(index: &IndexEntry, after: Option<&Key>, limit: PageLimit) -> Result<Vec<Versioned>, PortError>;
            fn records_due(index: DueIndex, through: Timestamp, after: Option<&(Timestamp, Key)>, limit: PageLimit) -> Result<Vec<Versioned>, PortError>;
            fn commit(transaction: Transaction) -> Result<(), CommitError>;
        }
    }

    /// Puts a `Watched` store in the place of the record store of `ports` and returns it.
    fn watching(ports: &mut Ports, shown: Shown) -> Arc<Watched> {
        let store = Arc::new(Watched {
            store: ports.record_store.clone(),
            calls: Mutex::default(),
            shown,
        });
        ports.record_store = store.clone();
        store
    }

    /// Runs `load::drive` over the service's ports of `opened` with a `Watched` record store and, where
    /// `unminted` is set, a worker clock past the range of an id. Answers the figures and the store's calls.
    fn watched(opened: &Opened, unminted: bool) -> (Result<Vec<Figure>, Word>, Vec<Call>) {
        let fixed = Fixed::default();
        let mut ports = host_ports(opened, &fixed);
        let store = watching(&mut ports, |_, rows| rows);
        if unminted {
            ports.clock = Arc::new(InMemoryClock::new(Timestamp::from_millis(1 << 48)));
        }
        let figures = load::drive(opened, ports, fixed.runner.clone());
        let calls = store.calls.lock().unwrap_or_else(PoisonError::into_inner);
        (figures, calls.clone())
    }

    #[test]
    fn a_root_that_a_service_ran_on_is_refused_by_the_read_of_its_cursor_ahead_of_each_scan() {
        let cursor = Call::Get(Key::SourceCursor(support::source()));
        let refused = |ids: &[&str]| {
            let case = Fixture::new("load-served");
            let clock = support::StoreClock::at(START);
            let serve = || {
                let wait = done_behind_the_start_line();
                let host = support::host(&clock, wait, support::no_stops());
                support::entry(support::line(), case.root(), host)
            };
            assert_eq!(serve(), 0, "the service sets the root up and steps");
            if !ids.is_empty() {
                support::append(&case.layout(), ids);
                assert_eq!(serve(), 0, "the service takes the arrivals in");
            }
            support::delivered(&case.layout(), &clock, ids);
            let before = positions(&case);
            assert_eq!(before.0, before.1, "{ids:?}: the spool is drained");
            let opened = load::set_up(case.root(), &clock.host()).expect("the root opens");
            case.stores(case.root(), &*opened.records);
            case.keep(case.layout().client(), true);
            let (figures, calls) = watched(&opened, false);
            drop(opened);
            assert_eq!(figures, Err(Word::Workload), "{ids:?}");
            assert_eq!(
                calls,
                std::slice::from_ref(&cursor),
                "{ids:?}: the read of the cursor refuses"
            );
            assert_eq!(positions(&case), before, "{ids:?}: no append");
            support::ended(&support::open_records(&case.layout(), &clock), ids.len());
            case.finish();
        };
        refused(&["a", "b", "c"]);
        refused(&[]);
        let case = Fixture::new("load-queued-unscanned");
        let clock = set_up(&case);
        support::append(&case.layout(), &["queued"]);
        let before = positions(&case);
        assert_eq!(before.0 - before.1, 1, "the spool holds one delivery");
        let opened = load::set_up(case.root(), &clock.host()).expect("the root opens");
        let (figures, calls) = watched(&opened, false);
        drop(opened);
        assert_eq!(figures, Err(Word::Workload), "a queued delivery");
        assert_eq!(
            calls,
            std::slice::from_ref(&cursor),
            "the spool's positions refuse ahead of each scan"
        );
        assert_eq!(positions(&case), before, "a queued delivery: no append");
        case.finish();
        let case = Fixture::new("load-unminted");
        let clock = set_up(&case);
        let before = positions(&case);
        let opened = load::set_up(case.root(), &clock.host()).expect("the root opens");
        let (figures, calls) = watched(&opened, true);
        drop(opened);
        assert_eq!(figures, Err(Word::Workload), "no worker id is minted");
        let scans = [RecordKind::Event, RecordKind::Task].map(Call::Scan);
        assert_eq!(
            calls,
            [cursor, scans[0].clone(), scans[1].clone()],
            "a root that passes the reads is scanned behind them"
        );
        let after = positions(&case);
        assert_eq!(
            after.0 - before.0,
            300,
            "the root passed and took the appends"
        );
        case.finish();
    }

    /// Answers `rows` with `change` applied to the last row, which leaves where `change` answers `None`.
    fn last_as(mut rows: Vec<Versioned>, change: fn(Record) -> Option<Record>) -> Vec<Versioned> {
        if let Some(row) = rows.pop() {
            let version = row.version();
            let changed = change(row.into_record());
            rows.extend(changed.map(|record| Versioned::new(record, version)));
        }
        rows
    }

    /// Runs `load::drive` on a new set-up root over a record store that answers each scan through `shown`.
    /// Holds that the load reads `stalled` while the store holds 300 events `Handled` and 300 tasks `Done`
    /// and the spool is drained.
    fn miscounted(shown: Shown) {
        let case = Fixture::new("load-miscounted");
        let clock = support::StoreClock::at(START);
        let ticking = store_clock(|reads| START + 1_000 + reads);
        let opened = load::set_up(case.root(), &ticking).expect("the service's set-up");
        case.stores(case.root(), &*opened.records);
        let fixed = Fixed::default();
        let mut ports = host_ports(&opened, &fixed);
        let store = watching(&mut ports, shown);
        let figures = load::drive(&opened, ports, fixed.runner.clone());
        drop((opened, store));
        assert_eq!(
            figures,
            Err(Word::Stalled),
            "the figures wait on the rows that the scans answer"
        );
        let (last, acked) = positions(&case);
        assert_eq!(acked, last, "the spool is drained");
        support::ended(&support::open_records(&case.layout(), &clock), 300);
        case.finish();
    }

    #[test]
    fn a_scan_that_answers_299_events_or_one_event_pending_prints_no_runs() {
        miscounted(|kind, rows| match kind {
            RecordKind::Event => last_as(rows, |_| None),
            _ => rows,
        });
        miscounted(|_, rows| {
            last_as(rows, |row| match row {
                Record::Event(mut event) => {
                    event.status = EventStatus::Pending;
                    Some(Record::Event(event))
                }
                other => Some(other),
            })
        });
    }

    #[test]
    fn a_scan_that_answers_299_tasks_or_one_task_running_prints_no_runs() {
        miscounted(|kind, rows| match kind {
            RecordKind::Task => last_as(rows, |_| None),
            _ => rows,
        });
        miscounted(|_, rows| {
            last_as(rows, |row| match row {
                Record::Task(mut task) => {
                    task.state = TaskState::Running;
                    Some(Record::Task(task))
                }
                other => Some(other),
            })
        });
    }

    #[test]
    fn a_root_whose_store_holds_an_event_or_a_task_behind_an_unmoved_cursor_takes_no_append() {
        use tod_core::ports::record_store::Expect;

        let donor = Fixture::new("load-donor");
        let clock = support::StoreClock::at(START);
        let serve = || {
            let wait = done_behind_the_start_line();
            let host = support::host(&clock, wait, support::no_stops());
            support::entry(support::line(), donor.root(), host)
        };
        assert_eq!(serve(), 0, "the service sets the donor's root up");
        support::append(&donor.layout(), &["a"]);
        assert_eq!(serve(), 0, "the service handles one arrival");
        let records = support::open_records(&donor.layout(), &clock);
        donor.stores(donor.root(), &records);
        donor.keep(donor.layout().client(), true);
        let (events, tasks) = (
            support::rows(&records, RecordKind::Event),
            support::rows(&records, RecordKind::Task),
        );
        drop(records);
        donor.finish();
        let ([event], [task]) = (&events[..], &tasks[..]) else {
            panic!("one event and one task: {events:?} {tasks:?}")
        };
        let cursor = Call::Get(Key::SourceCursor(support::source()));
        let scans = [RecordKind::Event, RecordKind::Task].map(Call::Scan);
        for (row, scanned) in [(event, 1), (task, 2)] {
            let case = Fixture::new("load-planted");
            let clock = set_up(&case);
            let opened = load::set_up(case.root(), &clock.host()).expect("the root opens");
            let planted = Transaction::new().put(row.clone(), Expect::Absent);
            opened.records.commit(planted).expect("the planted row");
            let before = positions(&case);
            assert_eq!(before.0, before.1, "the spool holds no delivery");
            let (figures, calls) = watched(&opened, false);
            drop(opened);
            assert_eq!(figures, Err(Word::Workload), "{row:?}");
            let mut expected = vec![cursor.clone()];
            expected.extend_from_slice(&scans[..scanned]);
            assert_eq!(
                calls, expected,
                "the cursor stands at the start, and the scan that answers the row is the last call"
            );
            assert_eq!(positions(&case), before, "no append");
            case.finish();
        }
    }

    #[test]
    fn a_store_row_that_stays_unread_ends_the_load_as_workload() {
        use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
        use tod_core::records::{Budget, Cost, Scope};

        let case = Fixture::new("load-unread");
        let clock = set_up(&case);
        let records = support::open_records(&case.layout(), &clock);
        let mut row = Scope::store(Timestamp::from_millis(START));
        row.budget = Budget::capped_at(Cost::from_billionths(1));
        records
            .commit(Transaction::new().put(Record::Scope(row), Expect::Absent))
            .expect("the planted row");
        drop(records);
        let before = positions(&case);
        let figures = load::concurrent(case.root(), &load::host_clock());
        assert_eq!(figures, Err(Word::Workload));
        let after = positions(&case);
        assert_eq!(after.0 - before.0, 300, "the load appended its arrivals");
        assert_eq!(after.1, before.1, "no step took an arrival in");
        let records = support::open_records(&case.layout(), &clock);
        assert_eq!(
            support::events(&records).len(),
            0,
            "no step takes an arrival in"
        );
        assert_eq!(support::tasks(&records).len(), 0);
        drop(records);
        case.finish();
    }

    #[test]
    fn a_directory_that_others_can_change_takes_no_run() {
        let case = Fixture::new("load-open-dir");
        let open = case.dir("open", 0o777);
        assert!(matches!(load::open_on_host(&open), Err(Word::Workload)));
        assert_eq!(load::growth(&open, 90), Err(Word::Workload));
        assert_eq!(
            support::listing(&open),
            [],
            "a refused directory takes no run"
        );
        let file = case.file("file");
        assert_eq!(load::growth(&file, 90), Err(Word::Workload));
        assert!(matches!(load::open_on_host(&file), Err(Word::Workload)));
        let closed = case.keep(&open.join("closed"), true);
        fs::create_dir(&closed).expect("a directory beneath the open one");
        fs::set_permissions(&closed, Permissions::from_mode(0o700)).expect("the mode is set");
        assert!(matches!(load::open_on_host(&closed), Err(Word::Workload)));
        assert_eq!(
            support::listing(&closed),
            [],
            "an open directory above takes no run"
        );
        assert_eq!(load::growth(&closed, 90), Err(Word::Workload));
        assert_eq!(
            support::listing(&closed),
            [],
            "an open directory above takes no run"
        );
        case.finish();
    }

    #[test]
    fn the_store_that_the_binary_opens_reads_the_hosts_clock() {
        let case = Fixture::new("load-host-clock");
        let now = || tod_store_sqlite::system_clock().as_millis();
        let (run, opened) = load::open_on_host(case.root()).expect("the set-up");
        case.stores(&case.keep(run.path(), true), &*opened.records);
        grants_no_publish(&*opened.records);
        let before = now();
        let read = opened.records.now().expect("the store's clock").as_millis();
        let after = now();
        assert!(
            (before..=after).contains(&read),
            "{before} <= {read} <= {after}"
        );
        drop(opened);
        case.finish();
    }
}

mod a3_usage {
    use super::*;

    #[test]
    fn a_wrong_line_of_load_reads_status_2_and_the_usage_line_of_load() {
        assert_eq!(
            tod::cli::LOAD_USAGE,
            "usage: tod load burst|concurrent|growth|recovery --json"
        );
        let case = Fixture::new("load-usage");
        let (parent, cwd) = (case.dir("tmp", 0o1777), case.dir("cwd", 0o700));
        let mut lines = vec![
            words(&["load"]),
            words(&["load", "burst"]),
            words(&["load", "--json"]),
            words(&["load", "--json", "burst"]),
            words(&["load", "burst", "--json", "x"]),
            words(&["load", "growth", "--json", "--json"]),
            words(&["load", "Burst", "--json"]),
            words(&["load", "burst ", "--json"]),
            words(&["load", "drill", "--json"]),
            words(&["load", "burst", "-json"]),
            words(&["load", "burst", "--JSON"]),
            words(&["load", "burst", "--json="]),
        ];
        lines.push(vec![
            OsString::from("load"),
            OsString::from_vec(vec![0xff]),
            OsString::from("--json"),
        ]);
        for line in lines {
            let output = binary(&line, &parent, &cwd, LineOn::Stderr);
            assert_eq!(output.status.code(), Some(2), "{line:?}");
            assert_eq!(output.stdout, b"", "{line:?}");
            let usage = format!("{}\n", tod::cli::LOAD_USAGE);
            assert_eq!(String::from_utf8_lossy(&output.stderr), usage, "{line:?}");
        }
        assert_eq!(
            support::listing(&parent),
            [],
            "a refused line makes no directory"
        );
        assert_eq!(support::listing(&cwd), []);
        case.finish();
    }
}

#[cfg(target_os = "linux")]
mod the_set_up_of_a_load_on_the_hosts_own_reads {
    use super::*;
    use tod::serve::host::{HostFns, XFS};

    const MASKED: &str = "load-mask-child";

    fn named_by_stat(dir: &Path) -> String {
        let programs = ["/usr/bin/stat", "/bin/stat"].map(Path::new);
        let program = programs.into_iter().find(|program| program.is_file());
        let program = program.expect("stat stands at a fixed system path");
        let read = Command::new(program)
            .args(["-f", "-c", "%T"])
            .arg(dir)
            .output()
            .expect("stat runs");
        assert!(read.status.success(), "{}: {read:?}", dir.display());
        let named = String::from_utf8(read.stdout).expect("UTF-8");
        named.trim_end().to_owned()
    }

    #[test]
    fn under_a_mask_that_takes_a_bit_from_the_owner_the_set_up_of_a_load_makes_nothing() {
        const CASE: &str = "the_set_up_of_a_load_on_the_hosts_own_reads::under_a_mask_that_takes_a_bit_from_the_owner_the_set_up_of_a_load_makes_nothing";
        if std::env::args().any(|arg| arg == MASKED) {
            let case = Fixture::new("load-mask");
            let opened = load::set_up(case.root(), &load::host_clock());
            if let Ok(opened) = &opened {
                case.stores(case.root(), &*opened.records);
            }
            let refused = opened.err();
            let left = support::listing(case.root()).into_iter();
            let left: Vec<String> = left.map(|(name, _)| name).collect();
            println!("{MASKED} {refused:?} {left:?}");
            case.finish();
            return;
        }
        let rows = [
            (0o277, "Some(Workload) []"),
            (0o477, "Some(Workload) []"),
            (0o100, "Some(Workload) []"),
            (0o022, r#"None ["var"]"#),
            (0o077, r#"None ["var"]"#),
        ];
        for (mask, answer) in rows {
            let child = Command::new("sh")
                .args(["-c", "umask \"$1\" && shift && exec \"$0\" \"$@\""])
                .arg(std::env::current_exe().expect("the test binary"))
                .arg(format!("{mask:04o}"))
                .args(["--exact", CASE, "--nocapture", "--test-threads=1", MASKED])
                .output()
                .expect("the child runs");
            let out = String::from_utf8_lossy(&child.stdout);
            let err = String::from_utf8_lossy(&child.stderr);
            assert!(child.status.success(), "{mask:o}: {out} {err}");
            let line = format!("{MASKED} {answer}\n");
            assert!(out.contains(&line), "{mask:o}: {out}");
        }
    }

    #[test]
    fn on_a_directory_off_xfs_the_set_up_of_a_load_makes_no_data_and_no_staging_directory() {
        let off = Path::new("/dev/shm");
        let kind = (HostFns::system().file_system)(off);
        assert!(
            kind.as_deref().is_some_and(|kind| kind != XFS),
            "the case needs {} on a file system other than XFS: {kind:?}",
            off.display()
        );
        let named = named_by_stat(off);
        assert_ne!(named, XFS, "{} by the system's stat", off.display());
        assert_eq!(
            kind.as_deref(),
            Some(named.as_str()),
            "the host's read names {} as the system's stat does",
            off.display()
        );
        let mut seen = None;
        let made = load::within(off, |dir| {
            let refused = load::set_up(dir, &load::host_clock()).err();
            let layout = Layout::new(dir)?;
            seen = Some((refused, support::listing(layout.tod())));
            fs::remove_dir(layout.tod())?;
            fs::remove_dir(dir.join("var"))
        });
        let (refused, left) = seen.expect("the load makes its directory");
        assert_eq!(refused, Some(Word::Workload));
        assert_eq!(left, [], "no data and no staging directory");
        made.expect("the load removes its directory");
        let case = Fixture::new("load-on-xfs");
        let named = named_by_stat(case.root());
        assert_eq!(named, XFS, "the control's directory by the system's stat");
        assert_eq!(
            (HostFns::system().file_system)(case.root()),
            Some(named),
            "the host's read names the control's directory as the system's stat does"
        );
        let opened = load::set_up(case.root(), &load::host_clock());
        let opened = opened.expect("the control builds on the case's own directory");
        case.stores(case.root(), &*opened.records);
        drop(opened);
        case.finish();
    }
}
