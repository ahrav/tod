//! The benchmark runs the driver against an on-disk SQLite store in a run directory that `on_disk` creates and
//! removes.

use std::cell::RefCell;
use std::fs::{self, DirBuilder};
use std::io::{self, ErrorKind};
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::Timestamp;
use tod_store_sqlite::{FILE_NAME, HostClock, SqliteStore};

use super::{Drained, drain_after_stop};

/// The store's clock starts here, in milliseconds since the Unix epoch, and moves only by the driver's
/// `advance`.
const START: u64 = 1_800_000_000_000;
const SEED: u64 = 0;
const STORE: &str = "store";

/// `on_disk` requires a fresh `run` path and requests mode 0700 when creating the directory; it fails where
/// `run` exists. It runs the driver over a new SQLite store in `run/store`, removes the store's files,
/// `run/store` and `run` by name, and returns the drain's `tod-measure` line. Where creating `run` fails,
/// `on_disk` returns the creation error and leaves any existing `run` entry intact.
///
/// # Errors
///
/// `on_disk` propagates driver errors and identifies failures to create or inspect `run`, create or open the
/// store, clean up, or extract the drain line. Where the driver and the removal both fail, the error holds
/// both.
pub fn on_disk(run: &Path) -> Result<String, String> {
    let shown = run.display();
    DirBuilder::new()
        .mode(0o700)
        .create(run)
        .map_err(|error| format!("make the run directory {shown}: {error}"))?;
    let made = fs::symlink_metadata(run)
        .map(|made| (made.dev(), made.ino()))
        .map_err(|error| format!("read the run directory {shown} after making it: {error}"))?;
    let drained = drain_at(&run.join(STORE));
    let removed =
        remove(run, made).map_err(|error| format!("remove the run directory {shown}: {error}"));
    match (drained, removed) {
        (Ok(drained), Ok(())) => crate::drained_line(&drained)
            .ok_or_else(|| format!("read a line from the drain {drained:?}")),
        (Err(error), Ok(())) | (Ok(_), Err(error)) => Err(error),
        (Err(error), Err(removal)) => Err(format!("{error}; {removal}")),
    }
}

/// The first `worker` call takes the handle from `create`; the second takes the handle `open` returned before
/// the driver started.
fn drain_at(dir: &Path) -> Result<Drained, String> {
    let now = Arc::new(AtomicU64::new(START));
    let reading = Arc::clone(&now);
    let clock: HostClock =
        Arc::new(move || Timestamp::from_millis(reading.load(Ordering::Relaxed)));
    let first = SqliteStore::create(dir, Arc::clone(&clock))
        .map_err(|error| format!("create the store: {error:?}"))?;
    let successor =
        SqliteStore::open(dir, clock).map_err(|error| format!("open the store: {error:?}"))?;
    let handles = RefCell::new([first, successor].into_iter());
    let family = InMemoryPorts::new(SEED);
    let worker = || {
        let mut ports = family.worker().ports();
        let store = handles.borrow_mut().next();
        ports.record_store = Arc::new(store.expect("the driver takes two workers' ports"));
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

/// Removes the store's four files, `run/store` and `run`, each by name. `run` must hold the device and inode
/// `made`, and `run/store`, where present, must be a directory. The checks establish entry identity and type
/// only at inspection time; cleanup relies on the caller keeping the checked paths stable through removal.
/// An entry of another name keeps its directory in place, and `remove_dir` returns its error.
fn remove(run: &Path, made: (u64, u64)) -> io::Result<()> {
    let found = fs::symlink_metadata(run)?;
    if !found.is_dir() || (found.dev(), found.ino()) != made {
        return Err(io::Error::other(
            "the run directory's name holds another entry",
        ));
    }
    let store = run.join(STORE);
    match fs::symlink_metadata(&store) {
        Err(error) if error.kind() == ErrorKind::NotFound => return fs::remove_dir(run),
        Err(error) => return Err(error),
        Ok(found) if !found.is_dir() => {
            return Err(io::Error::other("the store's name holds no directory"));
        }
        Ok(_) => {}
    }
    for suffix in ["", "-wal", "-shm", "-journal"] {
        match fs::remove_file(store.join(format!("{FILE_NAME}{suffix}"))) {
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
            _ => {}
        }
    }
    fs::remove_dir(&store)?;
    fs::remove_dir(run)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::{MetadataExt, symlink};
    use std::path::{Path, PathBuf};
    use std::time::{SystemTime, UNIX_EPOCH};

    use tod_store_sqlite::FILE_NAME;

    use super::{STORE, remove};

    /// Each case removes the returned directory by name at its end.
    fn scratch(case: &str) -> PathBuf {
        let since = SystemTime::now().duration_since(UNIX_EPOCH);
        let since = since.map_or(0, |since| since.as_nanos());
        let name = format!("tod-recovery-{case}-{}-{since}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        fs::create_dir(&dir).expect("make the case's directory");
        dir
    }

    fn identity(dir: &Path) -> (u64, u64) {
        let found = fs::symlink_metadata(dir).expect("read the run directory");
        (found.dev(), found.ino())
    }

    #[test]
    fn a_link_at_the_store_name_keeps_its_target() {
        let case = scratch("link");
        let (run, outside) = (case.join("run"), case.join("outside"));
        fs::create_dir(&run).expect("make the run directory");
        fs::create_dir(&outside).expect("make the outside directory");
        fs::write(outside.join(FILE_NAME), b"sentinel").expect("write the sentinel");
        symlink(&outside, run.join(STORE)).expect("plant the link");

        assert!(
            remove(&run, identity(&run)).is_err(),
            "a link at the store's name"
        );
        let kept = fs::read(outside.join(FILE_NAME)).expect("read the sentinel");
        assert_eq!(kept, b"sentinel");

        fs::remove_file(run.join(STORE)).expect("remove the link");
        fs::remove_dir(&run).expect("remove the run directory");
        fs::remove_file(outside.join(FILE_NAME)).expect("remove the sentinel");
        fs::remove_dir(&outside).expect("remove the outside directory");
        fs::remove_dir(&case).expect("remove the case's directory");
    }

    #[test]
    fn a_replaced_run_directory_keeps_its_store() {
        let case = scratch("replaced");
        let run = case.join("run");
        fs::create_dir_all(run.join(STORE)).expect("make the store directory");
        fs::write(run.join(STORE).join(FILE_NAME), b"sentinel").expect("write the sentinel");
        let (device, inode) = identity(&run);

        assert!(remove(&run, (device, inode + 1)).is_err(), "another inode");
        let kept = fs::read(run.join(STORE).join(FILE_NAME)).expect("read the sentinel");
        assert_eq!(kept, b"sentinel");

        fs::remove_file(run.join(STORE).join(FILE_NAME)).expect("remove the sentinel");
        fs::remove_dir(run.join(STORE)).expect("remove the store directory");
        fs::remove_dir(&run).expect("remove the run directory");
        fs::remove_dir(&case).expect("remove the case's directory");
    }

    #[test]
    fn an_entry_of_another_name_keeps_the_store_directory() {
        let case = scratch("other");
        let run = case.join("run");
        let store = run.join(STORE);
        fs::create_dir_all(&store).expect("make the store directory");
        fs::write(store.join(FILE_NAME), b"store").expect("write the store file");
        fs::write(store.join("other"), b"other").expect("write the other entry");

        assert!(
            remove(&run, identity(&run)).is_err(),
            "an entry of another name"
        );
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
        fs::remove_dir(&run).expect("remove the run directory");
        fs::remove_dir(&case).expect("remove the case's directory");
    }
}
