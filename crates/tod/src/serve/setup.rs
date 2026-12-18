use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions, Permissions};
use std::io;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::sync::Arc;

use tod_blob_fs::FsBlobStore;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::clock::Clock;
use tod_core::ports::entropy::Entropy;
use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
use tod_core::records::{
    Authority, Budget, CompartmentId, Cost, DestinationId, Scope, ScopeId, SourceCursor, SourceId,
};
use tod_destination_file::FileDestination;
use tod_intake_spool::IntakeSpool;
use tod_store_sqlite::{HostClock, SqliteStore};

use super::Stops;
use super::health::Reason;
use super::layout::{LEFTOVERS, Layout, SINK, SPOOL};
use super::stop::Stop;
use crate::stores::{self, BLOBS, ENGINE_SUFFIXES, RECORDS, Stores};

pub const SOURCE: &str = "intake";
pub const STALE_AFTER_MS: u64 = 60_000;
pub const BUDGET: Cost = Cost::from_billionths(0);

#[must_use]
pub fn source() -> SourceId {
    SourceId::new(SOURCE).expect("the source's name is valid")
}

pub struct Opened {
    pub records: Arc<SqliteStore>,
    pub blobs: Arc<FsBlobStore>,
    pub spool: Arc<IntakeSpool>,
    pub sink: Arc<FileDestination>,
}

pub fn set_up(
    layout: &Layout,
    store_clock: &HostClock,
    publish: &BTreeSet<DestinationId>,
    ids: (&dyn Clock, &dyn Entropy),
    stops: &Stops,
) -> Result<Opened, Reason> {
    layout.make().map_err(|_| Reason::Stores)?;
    if !stores::stands(layout.data()).map_err(|_| Reason::Stores)? {
        let leftovers = layout.leftovers().map_err(|_| Reason::Stores)?;
        if leftovers >= LEFTOVERS {
            return Err(Reason::Stores);
        }
        build(layout, store_clock, publish, ids, stops)?;
    }
    open(layout, store_clock)
}

fn build(
    layout: &Layout,
    store_clock: &HostClock,
    publish: &BTreeSet<DestinationId>,
    ids: (&dyn Clock, &dyn Entropy),
    stops: &Stops,
) -> Result<(), Reason> {
    let (_, entropy) = ids;
    let staging = layout
        .tod()
        .join(format!("setup-{:032x}", entropy.next_u128()));
    stores::make_new_private_dir(&staging).map_err(|_| Reason::Stores)?;
    stops(Stop::Staging(&staging));
    make_sink(&staging).map_err(|_| Reason::Sink)?;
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
    Ok(())
}

fn make_sink(staging: &Path) -> io::Result<()> {
    let sink = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(staging.join(SINK))?;
    sink.set_permissions(Permissions::from_mode(0o600))?;
    sink.sync_all()?;
    File::open(staging)?.sync_all()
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

fn private(path: &Path, dir: bool, uid: u32) -> bool {
    let kind = |found: &fs::Metadata| match dir {
        true => found.is_dir() && found.mode() & 0o700 == 0o700,
        false => found.is_file() && found.nlink() == 1,
    };
    let owned = |found: fs::Metadata| found.uid() == uid && found.mode() & 0o077 == 0;
    fs::symlink_metadata(path).is_ok_and(|found| kind(&found) && owned(found))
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

fn open(layout: &Layout, store_clock: &HostClock) -> Result<Opened, Reason> {
    File::open(layout.tod())
        .and_then(|dir| dir.sync_all())
        .map_err(|_| Reason::Stores)?;
    let data = layout.data();
    let uid = stores::run_user().map_err(|_| Reason::Stores)?;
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
    let opened = stores::open_on(data, store_clock.clone()).map_err(|_| Reason::Stores)?;
    if opened.blobs.root_fault().is_some() {
        return Err(Reason::Stores);
    }
    let spool = IntakeSpool::open(&spool).map_err(|_| Reason::Spool)?;
    let sink = FileDestination::open(&sink).map_err(|_| Reason::Sink)?;
    Ok(Opened {
        records: Arc::new(opened.records),
        blobs: Arc::new(opened.blobs),
        spool: Arc::new(spool),
        sink: Arc::new(sink),
    })
}

#[cfg(test)]
mod tests {
    use std::fs::{self, DirBuilder, Permissions};
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

    use super::private;
    use crate::stores::{self, Scratch};

    #[test]
    fn setup_refuses_a_group_writable_ancestor_before_making_var() {
        let binary = std::env::current_exe().expect("the test binary");
        let case = Scratch::new(binary.parent().unwrap(), "setup-chain").expect("fixture");
        let root = case.path().join("root");
        DirBuilder::new().mode(0o700).create(&root).expect("root");
        let layout = super::Layout::new(&root).expect("layout");
        fs::set_permissions(case.path(), Permissions::from_mode(0o770)).expect("set fixture mode");
        let made = layout.make().map_err(|error| error.kind());
        let var = root.join("var");
        let created = var.exists();
        fs::set_permissions(case.path(), Permissions::from_mode(0o700))
            .expect("restore fixture mode");
        case.remove(
            &[],
            &[layout.tod().to_owned(), var, root, case.path().to_owned()],
        )
        .expect("remove fixture");
        assert_eq!(made, Err(std::io::ErrorKind::PermissionDenied));
        assert!(!created);
    }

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
}
