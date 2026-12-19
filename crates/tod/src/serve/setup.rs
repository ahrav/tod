use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions, Permissions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use tod_blob_fs::FsBlobStore;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::clock::Clock;
use tod_core::ports::entropy::Entropy;
use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
use tod_core::records::{
    Authority, Budget, CompartmentId, Cost, DestinationId, Key, Scope, ScopeId, SourceCursor,
    SourceId,
};
use tod_destination_file::FileDestination;
use tod_intake_spool::IntakeSpool;
use tod_store_sqlite::{HostClock, SqliteStore};

use super::Stops;
use super::health::Reason;
use super::host::{HostFns, XFS};
use super::layout::{LEFTOVERS, Layout, SINK, SPOOL};
use super::stop::Stop;
use crate::stores::{self, BLOBS, ENGINE_SUFFIXES, Lock, RECORDS, Stores};

pub const SOURCE: &str = "intake";
pub const STALE_AFTER_MS: u64 = 60_000;
pub const BUDGET: Cost = Cost::from_billionths(0);
/// When `try_lock` on the data directory returns `WouldBlock`, `set_up` calls `HostFns::pause` with `LEASE_PAUSE`
/// and retries `try_lock`, at most `LEASE_TRIES` times.
pub const LEASE_TRIES: u32 = 2_000;
/// `set_up` passes `LEASE_PAUSE` to `HostFns::pause` before each retry of `try_lock`.
pub const LEASE_PAUSE: Duration = Duration::from_millis(1);

pub(super) const SINK_FLAGS: Option<i32> = if !cfg!(target_os = "linux") {
    None
} else if cfg!(any(target_arch = "aarch64", target_arch = "arm")) {
    Some(0o4000 | 0o100000)
} else if cfg!(any(
    target_arch = "x86",
    target_arch = "x86_64",
    target_arch = "riscv64"
)) {
    Some(0o4000 | 0o400000)
} else {
    None
};

#[must_use]
pub fn source() -> SourceId {
    SourceId::new(SOURCE).expect("the source's name is valid")
}

/// `intake_root` returns the pair only when `scope.id` matches `cursor.scope`, differs from `ScopeId::STORE`, and
/// `scope` is a well-formed root. Failed lookups also yield `None`.
pub fn intake_root(store: &dyn RecordStore) -> Option<(SourceCursor, Scope)> {
    let cursor = store.get(&Key::SourceCursor(source())).ok()??;
    let Record::SourceCursor(cursor) = cursor.into_record() else {
        return None;
    };
    let scope = store.get(&Key::Scope(cursor.scope)).ok()??;
    let Record::Scope(scope) = scope.into_record() else {
        return None;
    };
    let root = scope.id == cursor.scope
        && scope.id != ScopeId::STORE
        && scope.is_well_formed()
        && scope.parent.is_none();
    root.then_some((cursor, scope))
}

pub struct Opened {
    pub records: Arc<SqliteStore>,
    pub blobs: Arc<FsBlobStore>,
    pub spool: Arc<IntakeSpool>,
    pub sink: Arc<FileDestination>,
    pub sink_identity: (u64, u64, u32),
    /// Keeping `lease` last holds the data directory's lock while `Opened` drops its four handles. Callers must
    /// keep `Opened` alive until all cloned handles drop.
    pub lease: Lock,
}

/// When `try_lock` returns `WouldBlock` on an existing data directory, `set_up` calls `HostFns::pause` with
/// `LEASE_PAUSE` before each of at most `LEASE_TRIES` retries. If `lock_within` returns an error, `set_up` returns
/// `Err(Reason::Stores)`.
pub fn set_up(
    layout: &Layout,
    store_clock: &HostClock,
    publish: &BTreeSet<DestinationId>,
    ids: (&dyn Clock, &dyn Entropy),
    stops: &Stops,
    fns: HostFns,
) -> Result<Opened, Reason> {
    if (fns.umask)().is_none_or(|mask| mask & 0o700 != 0) {
        return Err(Reason::Stores);
    }
    layout.make().map_err(|_| Reason::Stores)?;
    let lease = match fs::symlink_metadata(layout.data()) {
        Ok(found) if found.is_dir() => {
            let pause = || (fns.pause)(LEASE_PAUSE);
            stores::lock_within(layout.data(), LEASE_TRIES, pause).map_err(|_| Reason::Stores)?
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            on_xfs(fns, layout.tod(), Reason::Stores)?;
            let leftovers = layout.leftovers().map_err(|_| Reason::Stores)?;
            if leftovers >= LEFTOVERS {
                return Err(Reason::Stores);
            }
            build(layout, store_clock, publish, ids, stops, fns)?
        }
        _ => return Err(Reason::Stores),
    };
    open(layout, store_clock, lease, fns)
}

fn on_xfs(fns: HostFns, dir: &Path, reason: Reason) -> Result<(), Reason> {
    let kind = (fns.file_system)(dir);
    (kind.as_deref() == Some(XFS)).then_some(()).ok_or(reason)
}

fn build(
    layout: &Layout,
    store_clock: &HostClock,
    publish: &BTreeSet<DestinationId>,
    ids: (&dyn Clock, &dyn Entropy),
    stops: &Stops,
    fns: HostFns,
) -> Result<Lock, Reason> {
    let (_, entropy) = ids;
    let staging = layout
        .tod()
        .join(format!("setup-{:032x}", entropy.next_u128()));
    stores::make_new_private_dir(&staging).map_err(|_| Reason::Stores)?;
    let lease = stores::lock(&staging).map_err(|_| Reason::Stores)?;
    stops(Stop::Staging(&staging));
    make_sink(&staging, fns.sync).map_err(|_| Reason::Sink)?;
    stops(Stop::Sink);
    let made = stores::create_on(&staging, store_clock.clone()).map_err(|_| Reason::Stores)?;
    stops(Stop::Stores);
    let created = store_clock();
    let spool = IntakeSpool::create(&staging.join(SPOOL), created).map_err(|_| Reason::Spool)?;
    stops(Stop::Spool);
    register(&made, publish, ids, stops)?;
    drop((spool, made));
    stops(Stop::Dropped(&staging));
    if let Some(reason) = unclosed(&staging).unwrap_or(Some(Reason::Stores)) {
        return Err(reason);
    }
    fs::rename(&staging, layout.data()).map_err(|_| Reason::Stores)?;
    stops(Stop::Renamed);
    Ok(lease)
}

fn make_sink(staging: &Path, sync: fn(&File) -> io::Result<()>) -> io::Result<()> {
    let sink = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(staging.join(SINK))?;
    sink.set_permissions(Permissions::from_mode(0o600))?;
    sync(&sink)?;
    sync(&File::open(staging)?)
}

fn unclosed(staging: &Path) -> io::Result<Option<Reason>> {
    for part in [RECORDS, SPOOL, BLOBS] {
        let reason = if part == SPOOL {
            Reason::Spool
        } else {
            Reason::Stores
        };
        for entry in fs::read_dir(staging.join(part))? {
            let name = entry?.file_name().to_string_lossy().into_owned();
            if ENGINE_SUFFIXES.iter().any(|end| name.ends_with(end)) {
                return Ok(Some(reason));
            }
        }
    }
    Ok(None)
}

pub(crate) fn private(path: &Path, dir: bool, uid: u32) -> bool {
    let kind = |found: &fs::Metadata| match dir {
        true => found.is_dir() && found.mode() & 0o700 == 0o700,
        false => found.is_file() && found.nlink() == 1,
    };
    let owned = |found: fs::Metadata| found.uid() == uid && found.mode() & 0o077 == 0;
    fs::symlink_metadata(path).is_ok_and(|found| kind(&found) && owned(found))
}

fn compartments(blobs: &Path, uid: u32) -> bool {
    let judged = |entry: fs::DirEntry| {
        !tod_blob_fs::is_compartment_file(&entry.file_name())
            || entry
                .metadata()
                .is_ok_and(|found| found.is_file() && found.uid() == uid)
    };
    fs::read_dir(blobs).is_ok_and(|mut listing| listing.all(|entry| entry.is_ok_and(judged)))
}

fn register(
    made: &Stores,
    publish: &BTreeSet<DestinationId>,
    (clock, entropy): (&dyn Clock, &dyn Entropy),
    stops: &Stops,
) -> Result<(), Reason> {
    let now = made.records.now().map_err(|_| Reason::Stores)?;
    let scope = ScopeId::mint(clock.now(), entropy.next_u128())
        .filter(|scope| *scope != ScopeId::STORE)
        .ok_or(Reason::Stores)?;
    let compartment = CompartmentId::of(scope);
    let authority = publish.iter().fold(
        Authority::empty().with_read(compartment),
        |authority, destination| authority.with_publish(destination.clone()),
    );
    made.blobs
        .put(compartment, &[])
        .map_err(|_| Reason::Stores)?;
    stops(Stop::BlobPut);
    let record = Scope::new(
        scope,
        authority,
        Budget::capped_at(BUDGET),
        compartment,
        now,
    );
    let cursor = SourceCursor::new(source(), STALE_AFTER_MS, scope, compartment, now);
    let registration = Transaction::new()
        .put(Record::Scope(record), Expect::Absent)
        .put(Record::SourceCursor(cursor), Expect::Absent);
    made.records
        .commit(registration)
        .map_err(|_| Reason::Stores)?;
    stops(Stop::Registered);
    Ok(())
}

fn open(
    layout: &Layout,
    store_clock: &HostClock,
    lease: Lock,
    fns: HostFns,
) -> Result<Opened, Reason> {
    File::open(layout.tod())
        .and_then(|dir| (fns.sync)(&dir))
        .map_err(|_| Reason::Stores)?;
    let data = layout.data();
    let (spool, sink) = (data.join(SPOOL), data.join(SINK));
    let records_main = data.join(RECORDS).join(tod_store_sqlite::FILE_NAME);
    let spool_main = spool.join(tod_intake_spool::FILE_NAME);
    let parts = [
        (data.to_path_buf(), true, Reason::Stores),
        (data.join(RECORDS), true, Reason::Stores),
        (records_main, false, Reason::Stores),
        (data.join(BLOBS), true, Reason::Stores),
        (spool.clone(), true, Reason::Spool),
        (spool_main, false, Reason::Spool),
        (sink.clone(), false, Reason::Sink),
    ];
    for (path, _, reason) in parts.iter().filter(|(_, dir, _)| *dir) {
        on_xfs(fns, path, *reason)?;
    }
    let uid = stores::run_user().map_err(|_| Reason::Stores)?;
    if let Some((_, _, reason)) = parts
        .iter()
        .find(|(path, dir, _)| !private(path, *dir, uid))
    {
        return Err(*reason);
    }
    let main = fs::symlink_metadata(spool.join(tod_intake_spool::FILE_NAME));
    if main.map_or(true, |main| main.mode() & 0o200 == 0) {
        return Err(Reason::Spool);
    }
    let index = spool.join(format!("{}-shm", tod_intake_spool::FILE_NAME));
    if fs::symlink_metadata(index).is_ok_and(|index| !index.is_file()) {
        return Err(Reason::Spool);
    }
    if !compartments(&data.join(BLOBS), uid) {
        return Err(Reason::Stores);
    }
    let opened = stores::open_on(data, store_clock.clone()).map_err(|_| Reason::Stores)?;
    if opened.blobs.root_fault().is_some() {
        return Err(Reason::Stores);
    }
    let spool = IntakeSpool::open(&spool).map_err(|_| Reason::Spool)?;
    let pin = OpenOptions::new()
        .read(true)
        .custom_flags(SINK_FLAGS.ok_or(Reason::Sink)?)
        .open(&sink)
        .map_err(|_| Reason::Sink)?;
    let found = pin.metadata().map_err(|_| Reason::Sink)?;
    if !found.is_file() || found.nlink() != 1 || found.uid() != uid || found.mode() & 0o077 != 0 {
        return Err(Reason::Sink);
    }
    let sink = std::path::PathBuf::from(format!("/proc/self/fd/{}", pin.as_raw_fd()));
    let sink = FileDestination::open(&sink).map_err(|_| Reason::Sink)?;
    Ok(Opened {
        records: Arc::new(opened.records),
        blobs: Arc::new(opened.blobs),
        spool: Arc::new(spool),
        sink: Arc::new(sink),
        sink_identity: (found.dev(), found.ino(), uid),
        lease,
    })
}

#[cfg(test)]
mod tests {
    use std::fs::{self, DirBuilder, Permissions};
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

    use super::{compartments, private};
    use crate::stores::{self, Scratch};

    #[test]
    fn a_part_of_another_owner_or_mode_is_not_private() {
        let binary = std::env::current_exe().expect("the test binary");
        let root = binary.parent().expect("the test binary's directory");
        let case = Scratch::new(root, "setup-private").expect("a new scratch directory");
        let (dir, file) = (case.path().join("dir"), case.path().join("file"));
        DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .expect("a directory");
        fs::write(&file, "x").expect("a file");
        fs::set_permissions(&file, Permissions::from_mode(0o600)).expect("a mode");
        let uid = stores::run_user().expect("the run's user");
        assert!(private(&dir, true, uid) && private(&file, false, uid));
        assert!(!private(&dir, true, uid + 1) && !private(&file, false, uid + 1));
        assert!(!private(&dir, false, uid) && !private(&file, true, uid));
        fs::set_permissions(&dir, Permissions::from_mode(0o500)).expect("a mode");
        assert!(
            !private(&dir, true, uid),
            "a directory without the owner's write bit"
        );
        fs::set_permissions(&dir, Permissions::from_mode(0o700)).expect("a mode");
        case.remove(&[file], &[dir, case.path().to_path_buf()])
            .expect("the case's names are removed");
    }

    #[test]
    fn a_compartment_file_of_another_owner_is_refused_and_the_marker_is_not_judged() {
        let binary = std::env::current_exe().expect("the test binary");
        let root = binary.parent().expect("the test binary's directory");
        let case = Scratch::new(root, "setup-compartments").expect("a new scratch directory");
        let blobs = case.path().join("blobs");
        DirBuilder::new()
            .mode(0o700)
            .create(&blobs)
            .expect("a directory");
        let (file, marker) = (
            blobs.join(format!("{}.db", "0a".repeat(16))),
            blobs.join("LAYOUT"),
        );
        for name in [&file, &marker] {
            fs::write(name, "x").expect("a file");
        }
        let uid = stores::run_user().expect("the run's user");
        let other = blobs.join(".new-1-0.db");
        DirBuilder::new()
            .mode(0o700)
            .create(&other)
            .expect("a directory");
        assert!(compartments(&blobs, uid), "a directory at another name");
        fs::remove_dir(&other).expect("the directory is removed");
        assert!(compartments(&blobs, uid));
        fs::set_permissions(&file, Permissions::from_mode(0o644)).expect("a mode");
        assert!(compartments(&blobs, uid), "a bit for a group or for others");
        assert!(!compartments(&blobs, uid + 1), "another owner");
        fs::remove_file(&file).expect("the compartment's file is removed");
        assert!(compartments(&blobs, uid + 1), "the marker is not judged");
        assert!(
            !compartments(&blobs.join("absent"), uid),
            "a failed listing"
        );
        case.remove(&[marker], &[blobs, case.path().to_path_buf()])
            .expect("the case's names are removed");
    }
}
