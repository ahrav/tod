//! The benchmark runs the driver against an on-disk SQLite store in a run directory that `on_disk` makes and
//! removes through `stores::Scratch`.

use std::cell::RefCell;
use std::fs::{self, File, Permissions};
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use tod_core::ports::clock::InMemoryClock;
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::Timestamp;
use tod_store_sqlite::{FILE_NAME, HostClock, OpenError, SqliteStore};

use super::{Drained, drain_after_stop};
use crate::stores::{self, ENGINE_SUFFIXES, Scratch, Unremoved};

/// The store's clock starts here, in milliseconds since the Unix epoch, and moves only by the driver's
/// `advance`.
const START: u64 = 1_800_000_000_000;
const SEED: u64 = 0;
const STORE: &str = "store";

/// `on_disk` runs the driver over a new SQLite store in a run directory under `scratch` and returns the
/// drain's `tod-measure` line.
///
/// # Errors
///
/// If run-directory creation fails, `on_disk` names the resolved scratch root. If run-directory inspection
/// fails, `on_disk` names the run directory and skips cleanup.
pub fn on_disk(scratch: &Path) -> Result<String, String> {
    run_in(scratch, store_in)
}

pub fn reading(scratch: &Path) -> Result<Drained, String> {
    drained_in(scratch, store_in)
}

/// `bench` runs `on_disk` for the bench target. A run that passes writes its `tod-measure` line to standard
/// output and returns `ExitCode::SUCCESS`. A run that fails writes one line to standard error, leaves standard
/// output empty and returns `ExitCode::FAILURE`.
pub fn bench(scratch: &Path) -> ExitCode {
    report(on_disk(scratch), &mut io::stdout(), &mut io::stderr())
}

fn report(run: Result<String, String>, out: &mut dyn Write, err: &mut dyn Write) -> ExitCode {
    let written = match &run {
        Ok(line) => writeln!(out, "{line}"),
        Err(error) => writeln!(err, "the bench failed: {error}"),
    };
    if run.is_ok() && written.is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

type Held = (File, (u64, u64));

fn hold(dir: &Path) -> io::Result<Held> {
    let handle = File::open(dir)?;
    let found = handle.metadata()?;
    Ok((handle, (found.dev(), found.ino())))
}

fn run_in(
    scratch: &Path,
    drain: impl FnOnce(&Path) -> (Option<Held>, Result<Drained, String>),
) -> Result<String, String> {
    let drained = drained_in(scratch, drain)?;
    crate::drained_line(&drained).ok_or_else(|| format!("read a line from the drain {drained:?}"))
}

fn drained_in(
    scratch: &Path,
    drain: impl FnOnce(&Path) -> (Option<Held>, Result<Drained, String>),
) -> Result<Drained, String> {
    let root = stores::resolve(scratch)
        .and_then(|root| stores::check_private_root(&root).map(|_| root))
        .map_err(|error| format!("the scratch root {scratch:?}: {error}"))?;
    let run = Scratch::new(&root, super::MEASURE)
        .map_err(|error| format!("make a run directory under {root:?}: {error}"))?;
    let dir = run.path();
    let named = fs::symlink_metadata(dir).map_err(|error| {
        format!("inspect the new run directory {dir:?}: {error}; identity unknown, cleanup skipped")
    })?;
    if !named.is_dir() {
        return Err(format!("the new run directory {dir:?} holds another entry"));
    }
    let id = (named.dev(), named.ino());
    // The umask can clear the owner's read bit, which hold needs to open the directory.
    let opened = fs::set_permissions(dir, Permissions::from_mode(0o700))
        .map_err(|error| format!("set the run directory's mode: {error}"))
        .and_then(|()| {
            hold(dir).map_err(|error| format!("open the run directory {dir:?}: {error}"))
        });
    let held = match opened {
        Ok(held) if held.1 == id => held,
        Ok(_) => return Err(format!("the new run directory {dir:?} holds another entry")),
        Err(error) => {
            let removal = remove(&run, id, None)
                .err()
                .map(|removal| format!("; remove it: {removal}"));
            let removal = removal.unwrap_or_default();
            return Err(format!("{error}{removal}"));
        }
    };
    let (made, drained) = drain(dir);
    let made_id = made.as_ref().map(|made| made.1);
    let removed = remove(&run, held.1, made_id)
        .map_err(|error| format!("remove the run directory {dir:?}: {error}"));
    drop(made);
    drop(held);
    match (drained, removed) {
        (Ok(drained), Ok(())) => Ok(drained),
        (Err(error), Ok(())) | (Ok(_), Err(error)) => Err(error),
        (Err(error), Err(removal)) => Err(format!("{error}; {removal}")),
    }
}

fn store_in(run: &Path) -> (Option<Held>, Result<Drained, String>) {
    store_with(run, SqliteStore::create, hold)
}

fn store_with(
    run: &Path,
    create: impl FnOnce(&Path, HostClock) -> Result<SqliteStore, OpenError>,
    open: impl FnOnce(&Path) -> io::Result<Held>,
) -> (Option<Held>, Result<Drained, String>) {
    let dir = run.join(STORE);
    let now = Arc::new(AtomicU64::new(START));
    let reading = Arc::clone(&now);
    let clock: HostClock =
        Arc::new(move || Timestamp::from_millis(reading.load(Ordering::Relaxed)));
    let first = create(&dir, Arc::clone(&clock));
    if let Err(OpenError::PathExists) = first {
        return (None, Err("create the store: PathExists".into()));
    }
    let made = open(&dir);
    let (first, made) = match (first, made) {
        (Ok(first), Ok(made)) => (first, made),
        (Ok(_), Err(error)) => {
            let error = format!("open the new store directory {dir:?}: {error}");
            return (None, Err(error));
        }
        (Err(error), made) => return (made.ok(), Err(format!("create the store: {error:?}"))),
    };
    (Some(made), drive(&dir, first, clock, &now))
}

/// The first `worker` call takes the handle from `create`; the second takes the handle `open` returned before
/// the driver started. The second worker continues the first worker's clock sequence.
fn drive(
    dir: &Path,
    first: SqliteStore,
    clock: HostClock,
    now: &AtomicU64,
) -> Result<Drained, String> {
    let successor =
        SqliteStore::open(dir, clock).map_err(|error| format!("open the store: {error:?}"))?;
    let handles = RefCell::new([first, successor].into_iter());
    let family = InMemoryPorts::new(SEED);
    let ticks = Arc::new(InMemoryClock::ticking(Timestamp::from_millis(START)));
    let worker = || {
        let mut ports = family.worker().ports();
        let store = handles.borrow_mut().next();
        ports.record_store = Arc::new(store.expect("the driver takes two workers' ports"));
        ports.clock = Arc::clone(&ticks) as _;
        ports
    };
    drain_after_stop(
        &worker,
        &|millis| {
            now.fetch_add(millis, Ordering::Relaxed);
        },
        &|source, arrival| {
            family.intake().push(source, arrival);
        },
    )
}

/// `remove` checks directory identities before requesting removal by name.
fn remove(run: &Scratch, held: (u64, u64), made: Option<(u64, u64)>) -> Result<(), String> {
    let dir = run.path();
    unchanged(dir, held, "the run directory's name holds another entry")?;
    let (mut files, mut dirs) = (Vec::new(), Vec::new());
    if let Some(made) = made {
        let store = dir.join(STORE);
        unchanged(&store, made, "the store's name holds another entry")?;
        let suffixes = std::iter::once("").chain(ENGINE_SUFFIXES);
        files.extend(suffixes.map(|suffix| store.join(format!("{FILE_NAME}{suffix}"))));
        dirs.push(store);
    }
    dirs.push(dir.to_path_buf());
    run.remove(&files, &dirs)
        .map_err(|Unremoved(place, kind)| format!("{place:?}: {kind}"))
}

fn unchanged(path: &Path, id: (u64, u64), other: &str) -> Result<(), String> {
    let found = fs::symlink_metadata(path).map_err(|error| format!("read {path:?}: {error}"))?;
    if found.is_dir() && (found.dev(), found.ino()) == id {
        Ok(())
    } else {
        Err(other.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use std::fs::{self, DirBuilder, OpenOptions, Permissions};
    use std::io::{self, ErrorKind, Write};
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};
    use std::path::{Path, PathBuf};
    use std::process::ExitCode;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    use tod_core::ports::record_store::{RecordKind, RecordStore};
    use tod_core::records::Timestamp;
    use tod_store_sqlite::{FILE_NAME, HostClock, OpenError, SqliteStore};

    use super::{STORE, hold, remove, report, run_in};
    use crate::recovery::{Drained, MEASURE};
    use crate::stores::{ENGINE_SUFFIXES, Scratch};

    const BASE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp");

    fn scratch(case: &str) -> PathBuf {
        fs::create_dir_all(BASE).expect("make the scratch base");
        let base = fs::canonicalize(BASE).expect("resolve the scratch base");
        let since = SystemTime::now().duration_since(UNIX_EPOCH);
        let since = since.map_or(0, |since| since.as_nanos());
        let name = format!("tod-recovery-{case}-{}-{since}", std::process::id());
        let dir = base.join(name);
        made(&dir);
        dir
    }

    fn made(dir: &Path) {
        DirBuilder::new()
            .mode(0o700)
            .create(dir)
            .expect("make a new directory");
        fs::set_permissions(dir, Permissions::from_mode(0o700)).expect("allow fixture access");
    }

    fn written(path: &Path, bytes: &[u8]) {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .expect("create a new file");
        file.write_all(bytes).expect("write the file");
    }

    fn identity(dir: &Path) -> (u64, u64) {
        hold(dir).expect("open the directory").1
    }

    fn new_run(case: &Path) -> Scratch {
        Scratch::new(case, MEASURE).expect("make a run directory")
    }

    fn whole() -> Drained {
        Drained {
            polls: 6,
            claims: 384,
            contexts: 384,
            steps: 384,
            items: 384,
            elapsed: Duration::from_secs(4),
        }
    }

    #[test]
    fn the_bench_writes_its_line_alone_or_fails_with_no_line() {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let status = report(Ok("the line".into()), &mut out, &mut err);
        assert_eq!(status, ExitCode::SUCCESS);
        assert_eq!(
            (out.as_slice(), err.as_slice()),
            (&b"the line\n"[..], &b""[..])
        );

        let (mut out, mut err) = (Vec::new(), Vec::new());
        let status = report(Err("a check failed".into()), &mut out, &mut err);
        assert_eq!(status, ExitCode::FAILURE);
        assert_eq!(out, b"", "a failed run writes no line to standard output");
        assert_eq!(err, b"the bench failed: a check failed\n");
    }

    #[test]
    fn run_names_differ_by_time_and_process() {
        let case = scratch("names");
        let now = || {
            let since = SystemTime::now().duration_since(UNIX_EPOCH);
            since.expect("a clock past the epoch").as_nanos()
        };
        let mut names = Vec::new();
        for _ in 0..2 {
            let before = now();
            let mut name = None;
            let error = run_in(&case, |run| {
                name = Some(run.file_name().expect("a run's name").to_owned());
                (None, Err("the driver failed".into()))
            });
            assert_eq!(error, Err("the driver failed".into()));
            names.push((before, name.expect("the run took a name"), now()));
        }
        assert_ne!(names[0].1, names[1].1);
        let start = format!("{MEASURE}-{}-", std::process::id());
        for (before, name, after) in &names {
            let name = name.to_str().expect("a run's name in UTF-8");
            let rest = name.strip_prefix(&start).expect(name);
            let (nanos, count) = rest.split_once('-').expect(name);
            assert!(nanos.parse::<u128>().is_ok(), "{name}");
            assert!(count.parse::<u64>().is_ok(), "{name}");
            let nanos: u128 = nanos.parse().expect(name);
            assert!(
                (*before..=*after).contains(&nanos),
                "{name}: the time field stands outside the readings {before} and {after}"
            );
        }
        fs::remove_dir(&case).expect("the runs left their case's directory empty");
    }

    #[test]
    fn the_bench_prints_a_whole_drain_and_refuses_one_that_is_an_item_short() {
        let case = scratch("short");
        let items = crate::recovery::ITEMS;
        let whole = Drained {
            polls: 6,
            claims: items,
            contexts: items,
            steps: items,
            items,
            elapsed: Duration::from_millis(2_500),
        };
        let line = crate::drained_line(&whole).expect("a whole drain's line");
        assert_eq!(run_in(&case, |_| (None, Ok(whole))), Ok(line));
        let short = Drained {
            items: items - 1,
            ..whole
        };
        let error = run_in(&case, |_| (None, Ok(short))).expect_err("a drain one item short");
        assert!(error.starts_with("read a line from the drain"), "{error}");
        fs::remove_dir(&case).expect("the runs left their case's directory empty");
    }

    #[test]
    fn the_bench_prints_the_value_its_drain_measured() {
        let case = scratch("measure");
        let mut seen = None;
        let run = run_in(&case, |run| {
            let before = Instant::now();
            let (made, drained) = super::store_in(run);
            let call = before.elapsed();
            seen = drained.as_ref().ok().map(|drained| (*drained, call));
            (made, drained)
        });
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let status = report(run, &mut out, &mut err);
        let err = String::from_utf8_lossy(&err);
        assert_eq!(status, ExitCode::SUCCESS, "{err}");
        let out = String::from_utf8(out).expect("the line in UTF-8");
        let line = out.strip_suffix('\n').filter(|line| !line.contains('\n'));
        let line = line.expect(&out);
        let (drained, call) = seen.expect("the drain passed its checks");
        let value = drained.items as f64 / drained.elapsed.as_secs_f64();
        assert_eq!(
            line,
            format!(r#"tod-measure {{"measure": "{MEASURE}", "value": {value}}}"#),
            "the line of {} items in {:?}",
            drained.items,
            drained.elapsed
        );
        assert!(value.is_finite() && value > 0.0, "{line}");
        assert!(
            drained.elapsed <= call,
            "the drain reports a span of {:?} inside a call that took {call:?}",
            drained.elapsed
        );
        fs::remove_dir(&case).expect("the run left its case's directory empty");
    }

    /// Each `Instant` helps bound `drained.elapsed`; the store time distinguishes reads before and after the
    /// move.
    type Reads = Arc<Mutex<Vec<(Instant, u64)>>>;

    #[test]
    fn the_drain_on_disk_reports_a_span_that_its_stores_clock_reads_bound() {
        let case = scratch("span");
        let dir = case.join(STORE);
        let now = Arc::new(AtomicU64::new(super::START));
        let reads: [Reads; 2] = Default::default();
        let clock = |reads: &Reads| -> HostClock {
            let (reads, now) = (Arc::clone(reads), Arc::clone(&now));
            Arc::new(move || {
                let at = now.load(Ordering::Relaxed);
                let mut reads = reads.lock().expect("lock the reads");
                reads.push((Instant::now(), at));
                Timestamp::from_millis(at)
            })
        };
        let first = SqliteStore::create(&dir, clock(&reads[0])).expect("create the store");
        let drained = super::drive(&dir, first, clock(&reads[1]), &now);
        let returned = Instant::now();
        let drained = drained.expect("the drain passes its checks");

        let [first, successor] = reads.map(|reads| reads.lock().expect("lock the reads").clone());
        let moved = first.iter().filter(|read| read.1 != super::START).count();
        assert_eq!(moved, 0, "the first worker read its clock after the move");
        let stopped = first.last().expect("the first worker read its clock").0;
        let mut span = successor.iter().filter(|read| read.1 != super::START);
        let opened = span.next().expect("the successor read its clock").0;
        let closed = span.next_back().map_or(opened, |read| read.0);
        assert!(
            drained.elapsed >= closed.duration_since(opened),
            "the successor's first and last clock reads lie {:?} apart, inside a span of {:?}",
            closed.duration_since(opened),
            drained.elapsed
        );
        assert!(
            drained.elapsed <= returned.duration_since(stopped),
            "the span of {:?} lies inside the {:?} from the first worker's last clock read to the return",
            drained.elapsed,
            returned.duration_since(stopped)
        );

        for suffix in std::iter::once("").chain(ENGINE_SUFFIXES) {
            let file = dir.join(format!("{FILE_NAME}{suffix}"));
            match fs::remove_file(&file) {
                Err(error) if error.kind() != ErrorKind::NotFound => panic!("{file:?}: {error}"),
                _ => {}
            }
        }
        fs::remove_dir(&dir).expect("remove the store directory");
        fs::remove_dir(&case).expect("remove the case's directory");
    }

    #[test]
    fn the_drain_on_disk_mints_ids_that_rise_from_the_first_item_to_the_successor() {
        use std::collections::BTreeMap;

        use tod_core::ports::record_store::Record;
        use tod_core::records::Key;

        let case = scratch("rising");
        let dir = case.join(STORE);
        let now = Arc::new(AtomicU64::new(super::START));
        let reading = Arc::clone(&now);
        let clock: HostClock =
            Arc::new(move || Timestamp::from_millis(reading.load(Ordering::Relaxed)));
        let first = SqliteStore::create(&dir, Arc::clone(&clock)).expect("create the store");
        let drained = super::drive(&dir, first, Arc::clone(&clock), &now);
        drained.expect("the drain passes its checks");

        let store = SqliteStore::open(&dir, clock).expect("open the drained store");
        let mut events = BTreeMap::new();
        for row in store.scan(RecordKind::Event).expect("scan the events") {
            let Record::Event(event) = row.into_record() else {
                panic!("an event scan returns events");
            };
            let key = event.delivery_id.key().as_str();
            let item = key
                .strip_prefix("item-")
                .and_then(|n| n.parse::<usize>().ok());
            let item = item.unwrap_or_else(|| panic!("the delivery key {key:?} names no item"));
            assert!(
                events.insert(item, event).is_none(),
                "item {item} has two events"
            );
        }
        let items: Vec<usize> = events.keys().copied().collect();
        let tasks = crate::recovery::TASKS;
        assert_eq!(
            items,
            (0..tasks).collect::<Vec<_>>(),
            "one event for each item"
        );
        let ids: Vec<_> = events.values().map(|event| event.id).collect();
        for (item, pair) in ids.windows(2).enumerate() {
            assert!(
                pair[0] < pair[1],
                "the event of item {} sorts below the event of item {item}",
                item + 1
            );
        }
        let last = &events[&(tasks - 1)];
        let task = last.task.expect("the last item's event names its task");
        let row = store
            .get(&Key::Task(task))
            .expect("read the last item's task");
        let Some(Record::Task(task)) = row.map(|row| row.into_record()) else {
            panic!("the last item's task is stored");
        };
        let successor = task
            .lease_holder
            .expect("the successor holds the last item's lease");
        assert!(
            successor.to_bytes() > last.id.to_bytes(),
            "the successor's id {successor} sorts below the last item's event {}",
            last.id
        );
        drop(store);

        for suffix in std::iter::once("").chain(ENGINE_SUFFIXES) {
            let file = dir.join(format!("{FILE_NAME}{suffix}"));
            match fs::remove_file(&file) {
                Err(error) if error.kind() != ErrorKind::NotFound => panic!("{file:?}: {error}"),
                _ => {}
            }
        }
        fs::remove_dir(&dir).expect("remove the store directory");
        fs::remove_dir(&case).expect("remove the case's directory");
    }

    #[test]
    fn a_restrictive_umask_allows_the_sqlite_drain() {
        const CHILD: &str = "TOD_RECOVERY_UMASK_CHILD";
        // The `spawned by <pid>` marker identifies the test child only when `<pid>` matches its parent PID.
        let spawned = format!("spawned by {}", std::os::unix::process::parent_id());
        match std::env::var_os(CHILD) {
            Some(role) if role == spawned.as_str() => {
                let probe = Path::new("umask-probe");
                let made = DirBuilder::new().mode(0o777).create(probe);
                made.expect("make the probe directory");
                let bits = fs::symlink_metadata(probe).map(|found| found.permissions().mode());
                fs::remove_dir(probe).expect("remove the probe directory");
                assert_eq!(
                    bits.expect("read the probe directory") & 0o777,
                    0,
                    "a directory made at mode 0777 keeps bits that umask 0777 clears"
                );
                let line = run_in(Path::new("."), |run| {
                    let mode = fs::metadata(run).unwrap().permissions().mode();
                    assert_eq!(mode & 0o777, 0o700);
                    super::store_in(run)
                })
                .expect("run the SQLite drain under umask 0777");
                println!("{line}");
                return;
            }
            Some(role) => panic!(
                "{CHILD}={role:?} stands in the parent's environment; the case runs with it unset"
            ),
            None => {}
        }

        let case = scratch("umask");
        let output = std::process::Command::new("/bin/sh")
            .args(["-c", "umask 0777 && exec \"$0\" \"$@\""])
            .arg(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "recovery::disk::tests::a_restrictive_umask_allows_the_sqlite_drain",
                "--nocapture",
            ])
            .current_dir(&case)
            .env(CHILD, format!("spawned by {}", std::process::id()))
            .output()
            .expect("start the test under its own umask");
        let removed = fs::remove_dir(&case);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains("tod-measure"));
        removed.expect("the SQLite drain leaves the case empty");
    }

    #[test]
    fn an_entry_beside_the_run_is_left_as_it_stands() {
        let case = scratch("standing");
        let (standing, store) = (case.join(MEASURE), case.join(MEASURE).join(STORE));
        made(&standing);
        made(&store);
        written(&store.join(FILE_NAME), b"sentinel");

        let mut ran = PathBuf::new();
        let error = run_in(&case, |run| {
            ran = run.to_path_buf();
            (None, Err("the driver failed".into()))
        });
        assert_eq!(error, Err("the driver failed".into()));
        assert_ne!(ran, standing, "the run took the standing name");
        assert!(
            fs::symlink_metadata(&ran).is_err(),
            "the run directory stands"
        );
        assert_eq!(
            fs::read(store.join(FILE_NAME)).expect("read the sentinel"),
            b"sentinel"
        );

        fs::remove_file(store.join(FILE_NAME)).expect("remove the sentinel");
        fs::remove_dir(&store).expect("remove the store directory");
        fs::remove_dir(&standing).expect("remove the standing directory");
        fs::remove_dir(&case).expect("remove the case's directory");
    }

    #[test]
    fn a_name_with_a_line_break_gives_one_line() {
        let case = scratch("break");
        let root = case.join("missing\nparent");
        let error = run_in(&root, |_| panic!("the drain ran")).expect_err("a missing root");
        assert!(!error.contains('\n'), "{error}");
        let escaped = format!("{root:?}");
        assert!(escaped.contains(r"missing\nparent"), "{escaped}");
        assert!(error.contains(&escaped), "{error}");
        fs::remove_dir(&case).expect("remove the case's directory");
    }

    #[test]
    fn a_failed_drain_removes_its_run() {
        let case = scratch("failed");
        let mut ran = PathBuf::new();
        let error = run_in(&case, |run| {
            ran = run.to_path_buf();
            (None, Err("the driver failed".into()))
        });
        assert_eq!(error, Err("the driver failed".into()));
        assert!(
            fs::symlink_metadata(&ran).is_err(),
            "the run directory stands"
        );

        let error = run_in(&case, |run| {
            ran = run.to_path_buf();
            (None, Ok(Drained::default()))
        })
        .expect_err("a refused drain");
        assert!(error.contains("read a line from the drain"), "{error}");
        assert!(
            fs::symlink_metadata(&ran).is_err(),
            "the run directory stands"
        );
        fs::remove_dir(&case).expect("remove the case's directory");
    }

    #[test]
    fn a_standing_store_name_keeps_its_files() {
        let case = scratch("foreign");
        let names = [FILE_NAME.to_owned(), format!("{FILE_NAME}-wal")];
        let mut ran = PathBuf::new();
        let error = run_in(&case, |run| {
            ran = run.to_path_buf();
            made(&run.join(STORE));
            for name in &names {
                written(&run.join(STORE).join(name), b"sentinel");
            }
            super::store_in(run)
        });
        let error = error.expect_err("a standing store name");
        assert!(
            error.contains("PathExists") && error.contains("remove the run directory"),
            "{error}"
        );
        let store = ran.join(STORE);
        for name in &names {
            assert_eq!(
                fs::read(store.join(name)).expect("read a sentinel"),
                b"sentinel"
            );
        }

        for name in &names {
            fs::remove_file(store.join(name)).expect("remove a sentinel");
        }
        fs::remove_dir(&store).expect("remove the store directory");
        fs::remove_dir(&ran).expect("remove the run directory");
        fs::remove_dir(&case).expect("remove the case's directory");
    }

    #[test]
    fn a_failed_create_that_made_the_store_removes_it_and_the_run() {
        let case = scratch("partial-store");
        let mut ran = PathBuf::new();
        let error = run_in(&case, |run| {
            ran = run.to_path_buf();
            let create = |dir: &Path, _| {
                made(dir);
                written(&dir.join(FILE_NAME), b"partial");
                written(&dir.join(format!("{FILE_NAME}-wal")), b"partial");
                Err(OpenError::ModeBits)
            };
            super::store_with(run, create, hold)
        });
        assert_eq!(error, Err("create the store: ModeBits".to_owned()));
        assert!(
            fs::symlink_metadata(&ran).is_err(),
            "the run directory stands"
        );
        fs::remove_dir(&case).expect("the run left its case's directory empty");
    }

    #[test]
    fn a_failed_create_that_made_nothing_removes_the_run() {
        let case = scratch("unmade-store");
        let mut ran = PathBuf::new();
        let error = run_in(&case, |run| {
            ran = run.to_path_buf();
            super::store_with(run, |_, _| Err(OpenError::ModeBits), hold)
        });
        assert_eq!(error, Err("create the store: ModeBits".to_owned()));
        assert!(
            fs::symlink_metadata(&ran).is_err(),
            "the run directory stands"
        );
        fs::remove_dir(&case).expect("the run left its case's directory empty");
    }

    #[test]
    fn a_failed_open_of_the_new_store_skips_the_drain_and_keeps_the_store() {
        let case = scratch("unopened-store");
        let mut ran = PathBuf::new();
        let error = run_in(&case, |run| {
            ran = run.to_path_buf();
            super::store_with(run, SqliteStore::create, |_| {
                Err(io::Error::other("the open failed"))
            })
        });
        let error = error.expect_err("a store directory the run cannot open");
        let store = ran.join(STORE);
        let opened = format!("open the new store directory {store:?}: the open failed");
        assert!(
            error.contains(&opened) && error.contains("remove the run directory"),
            "{error}"
        );
        assert!(store.join(FILE_NAME).is_file(), "the store's file left");
        let clock: HostClock = Arc::new(|| Timestamp::from_millis(0));
        let made = SqliteStore::open(&store, clock).expect("open the store the run made");
        let scopes = made.scan(RecordKind::Scope).expect("scan the scopes");
        assert_eq!(scopes.len(), 0, "the drain committed its scope");
        drop(made);

        for suffix in std::iter::once("").chain(ENGINE_SUFFIXES) {
            let file = store.join(format!("{FILE_NAME}{suffix}"));
            match fs::remove_file(&file) {
                Err(error) if error.kind() != ErrorKind::NotFound => panic!("{file:?}: {error}"),
                _ => {}
            }
        }
        fs::remove_dir(&store).expect("remove the store directory");
        fs::remove_dir(&ran).expect("remove the run directory");
        fs::remove_dir(&case).expect("remove the case's directory");
    }

    #[test]
    fn an_entry_of_another_name_fails_the_run_and_stays() {
        let case = scratch("other");
        for result in [Ok(whole()), Err("the driver failed".to_owned())] {
            let mut ran = PathBuf::new();
            let error = run_in(&case, |run| {
                ran = run.to_path_buf();
                let store = run.join(STORE);
                made(&store);
                written(&store.join(FILE_NAME), b"store");
                written(&store.join("other"), b"other");
                (
                    Some(hold(&store).expect("open the store directory")),
                    result.clone(),
                )
            });
            let error = error.expect_err("an entry of another name");
            assert!(error.contains("remove the run directory"), "{error}");
            assert_eq!(
                result.is_err(),
                error.contains("the driver failed"),
                "{error}"
            );
            let store = ran.join(STORE);
            assert_eq!(
                fs::read(store.join("other")).expect("read the entry"),
                b"other"
            );
            assert!(
                !store.join(FILE_NAME).exists(),
                "the store file was removed by name"
            );
            fs::remove_file(store.join("other")).expect("remove the other entry");
            fs::remove_dir(&store).expect("remove the store directory");
            fs::remove_dir(&ran).expect("remove the run directory");
        }
        fs::remove_dir(&case).expect("remove the case's directory");
    }

    #[test]
    fn a_replaced_store_directory_keeps_its_files() {
        let case = scratch("replaced-store");
        let elsewhere = case.join("elsewhere");
        let run = new_run(&case);
        let (dir, store) = (run.path(), run.path().join(STORE));
        made(&store);
        let held = hold(&store).expect("open the store directory");
        fs::rename(&store, &elsewhere).expect("move the store directory away");
        made(&store);
        for name in [FILE_NAME, "store.db-wal"] {
            written(&store.join(name), b"sentinel");
        }
        assert!(
            remove(&run, identity(dir), Some(held.1)).is_err(),
            "another directory"
        );
        fs::remove_dir(&elsewhere).expect("remove the moved directory");
        symlink(&elsewhere, case.join("link")).expect("plant a link");
        fs::rename(&store, &elsewhere).expect("move the other directory away");
        fs::rename(case.join("link"), &store).expect("put the link at the store's name");
        let linked = identity(&elsewhere);
        assert!(remove(&run, identity(dir), Some(linked)).is_err(), "a link");
        for name in [FILE_NAME, "store.db-wal"] {
            assert_eq!(
                fs::read(elsewhere.join(name)).expect("read a sentinel"),
                b"sentinel"
            );
            fs::remove_file(elsewhere.join(name)).expect("remove a sentinel");
        }
        drop(held);

        fs::remove_file(&store).expect("remove the link");
        fs::remove_dir(&elsewhere).expect("remove the other directory");
        fs::remove_dir(dir).expect("remove the run directory");
        fs::remove_dir(&case).expect("remove the case's directory");
    }

    #[test]
    fn the_removal_takes_the_store_file_and_its_three_engine_files() {
        let case = scratch("engine-files");
        let run = new_run(&case);
        let (dir, store) = (run.path(), run.path().join(STORE));
        made(&store);
        for suffix in ["", "-wal", "-shm", "-journal"] {
            written(&store.join(format!("{FILE_NAME}{suffix}")), b"engine");
        }
        remove(&run, identity(dir), Some(identity(&store))).expect("remove the run");
        assert!(
            fs::symlink_metadata(dir).is_err(),
            "the run directory stands"
        );
        fs::remove_dir(&case).expect("remove the case's directory");
    }

    #[test]
    fn a_replaced_run_directory_keeps_its_store() {
        let case = scratch("replaced-run");
        let run = new_run(&case);
        let (dir, store) = (run.path(), run.path().join(STORE));
        made(&store);
        written(&store.join(FILE_NAME), b"sentinel");
        let (device, inode) = identity(dir);

        let error = remove(&run, (device, inode + 1), Some(identity(&store)));
        assert!(error.is_err(), "another inode");
        assert_eq!(
            fs::read(store.join(FILE_NAME)).expect("read the sentinel"),
            b"sentinel"
        );

        fs::remove_file(store.join(FILE_NAME)).expect("remove the sentinel");
        fs::remove_dir(&store).expect("remove the store directory");
        fs::remove_dir(dir).expect("remove the run directory");
        fs::remove_dir(&case).expect("remove the case's directory");
    }

    #[test]
    fn a_root_a_group_can_write_at_the_removal_keeps_the_run() {
        let case = scratch("late-group");
        let mut ran = PathBuf::new();
        let error = run_in(&case, |run| {
            ran = run.to_path_buf();
            let store = run.join(STORE);
            made(&store);
            written(&store.join(FILE_NAME), b"store");
            let open = Permissions::from_mode(0o770);
            fs::set_permissions(&case, open).expect("open the root to its group");
            (
                Some(hold(&store).expect("open the store directory")),
                Ok(whole()),
            )
        });
        let error = error.expect_err("a root that a group can write at the removal");
        let refused = "Root: permission denied";
        assert!(
            error.contains("remove the run directory") && error.contains(refused),
            "{error}"
        );
        assert_eq!(
            error,
            format!("remove the run directory {ran:?}: {refused}"),
            "the removal's error names the run directory"
        );
        let store = ran.join(STORE);
        assert_eq!(
            fs::read(store.join(FILE_NAME)).expect("read the store file"),
            b"store"
        );

        fs::set_permissions(&case, Permissions::from_mode(0o700)).expect("close the root");
        fs::remove_file(store.join(FILE_NAME)).expect("remove the store file");
        fs::remove_dir(&store).expect("remove the store directory");
        fs::remove_dir(&ran).expect("remove the run directory");
        fs::remove_dir(&case).expect("remove the case's directory");
    }
}
