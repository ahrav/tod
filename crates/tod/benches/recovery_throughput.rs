use std::fs;
use std::io::{self, ErrorKind};
use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use tod::recovery::{self, Drained};
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::Timestamp;
use tod_store_sqlite::{FILE_NAME, HostClock, SqliteStore};

/// The store's clock starts here, in milliseconds since the Unix epoch, and moves only by the driver's
/// `advance`.
const START: u64 = 1_800_000_000_000;
const SEED: u64 = 0;

fn main() -> ExitCode {
    let scratch = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let dir = scratch.join(format!("{}-{}", recovery::MEASURE, std::process::id()));
    let now = Arc::new(AtomicU64::new(START));
    let reading = Arc::clone(&now);
    let clock: HostClock =
        Arc::new(move || Timestamp::from_millis(reading.load(Ordering::Relaxed)));
    let first = match SqliteStore::create(&dir, Arc::clone(&clock)) {
        Ok(store) => store,
        Err(error) => return failed("create the store", &error),
    };
    let drained = drain(&dir, first, clock, &now);
    let removed = remove(&dir);
    let drained = match drained {
        Ok(drained) => drained,
        Err(error) => return failed("drain", &error),
    };
    if let Err(error) = removed {
        return failed("remove the store after the run", &error);
    }
    match tod::drained_line(&drained) {
        Some(line) => {
            println!("{line}");
            ExitCode::SUCCESS
        }
        None => failed("read a line from the drain", &drained),
    }
}

/// The first `worker` call takes the handle from `create`; the second takes the handle `open` returned before
/// the driver started.
fn drain(
    dir: &Path,
    first: SqliteStore,
    clock: HostClock,
    now: &AtomicU64,
) -> Result<Drained, String> {
    let successor =
        SqliteStore::open(dir, clock).map_err(|error| format!("open the store: {error:?}"))?;
    let handles = Mutex::new(vec![successor, first]);
    let family = InMemoryPorts::new(SEED);
    let worker = || {
        let mut ports = family.worker().ports();
        let store = handles.lock().unwrap_or_else(PoisonError::into_inner).pop();
        ports.record_store = Arc::new(store.expect("the driver takes two workers' ports"));
        ports
    };
    recovery::drain_after_stop(
        &worker,
        &|millis| {
            now.fetch_add(millis, Ordering::Relaxed);
        },
        &|source, arrival| {
            family.intake().push(source, arrival);
        },
    )
}

/// An entry of another name keeps the directory in place, and `remove_dir` returns its error.
fn remove(dir: &Path) -> io::Result<()> {
    for suffix in ["", "-wal", "-shm", "-journal"] {
        match fs::remove_file(dir.join(format!("{FILE_NAME}{suffix}"))) {
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
            _ => {}
        }
    }
    fs::remove_dir(dir)
}

fn failed(step: &str, error: &dyn std::fmt::Debug) -> ExitCode {
    eprintln!("the bench failed to {step}: {error:?}");
    ExitCode::FAILURE
}
