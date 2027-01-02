use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions, Permissions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use tod_blob_fs::FsBlobStore;
use tod_core::port_error::PortError;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::clock::Clock;
use tod_core::ports::entropy::Entropy;
use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
use tod_core::records::{
    Authority, Budget, CompartmentId, Cost, DestinationId, Key, Position, Scope, ScopeId,
    SourceCursor, SourceId,
};
use tod_destination_file::{FileDestination, OpenError};
use tod_intake_spool::IntakeSpool;
use tod_store_sqlite::{HostClock, SqliteStore};

use super::Stops;
use super::health::{Reason, Refusal, refused, refused_at};
use super::host::{HostFns, UNLIMITED, XFS};
use super::layout::{Layout, RESTORING, SINK, SPOOL, STAGING};
use super::stop::Stop;
use crate::stores::{self, BLOBS, ENGINE_SUFFIXES, Lock, RECORDS, Stores, Unlocked};
use crate::triage::route::Source;

pub const SOURCE: &str = "intake";
pub const STALE_AFTER_MS: u64 = 60_000;
pub const BUDGET: Cost = Cost::from_billionths(0);
/// When `try_lock` on the data directory returns `WouldBlock`, `set_up` calls `HostFns::pause` with `LEASE_PAUSE`
/// and retries `try_lock`, at most `LEASE_TRIES` times.
pub const LEASE_TRIES: u32 = 2_000;
/// `set_up` passes `LEASE_PAUSE` to `HostFns::pause` before each retry of `try_lock`.
pub const LEASE_PAUSE: Duration = Duration::from_millis(1);

pub(crate) const SINK_FLAGS: Option<i32> = if !cfg!(target_os = "linux") {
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

pub(crate) fn sink() -> DestinationId {
    DestinationId::new("private").expect("the sink's name is valid")
}

pub(super) fn sink_alone() -> BTreeSet<DestinationId> {
    BTreeSet::from([sink()])
}

/// `intake_root` returns the pair only when `scope.id` matches `cursor.scope`, differs from `ScopeId::STORE`, and
/// `scope` is a well-formed root. Failed lookups also yield `None`.
pub fn intake_root(store: &dyn RecordStore) -> Option<(SourceCursor, Scope)> {
    root_of(store, &source())
}

pub(super) fn root_of(store: &dyn RecordStore, of: &SourceId) -> Option<(SourceCursor, Scope)> {
    read_root_of(store, of).ok().flatten()
}

pub(super) fn read_root_of(
    store: &dyn RecordStore,
    of: &SourceId,
) -> Result<Option<(SourceCursor, Scope)>, PortError> {
    root_by(|key| Ok(store.get(key)?.map(|r| r.into_record())), of)
}

fn root_by<E>(
    mut get: impl FnMut(&Key) -> Result<Option<Record>, E>,
    of: &SourceId,
) -> Result<Option<(SourceCursor, Scope)>, E> {
    let Some(Record::SourceCursor(cursor)) = get(&Key::SourceCursor(of.clone()))? else {
        return Ok(None);
    };
    let Some(Record::Scope(scope)) = get(&Key::Scope(cursor.scope))? else {
        return Ok(None);
    };
    let root = scope.id == cursor.scope
        && scope.id != ScopeId::STORE
        && scope.is_well_formed()
        && scope.parent.is_none();
    Ok(root.then_some((cursor, scope)))
}

pub(super) fn scope_of(store: &dyn RecordStore, of: &SourceId) -> Option<(SourceCursor, Scope)> {
    let cursor = store.get(&Key::SourceCursor(of.clone())).ok()??;
    let Record::SourceCursor(cursor) = cursor.into_record() else {
        return None;
    };
    let scope = store.get(&Key::Scope(cursor.scope)).ok()??;
    let Record::Scope(scope) = scope.into_record() else {
        return None;
    };
    let own = scope.id == cursor.scope && scope.id != ScopeId::STORE && scope.is_well_formed();
    own.then_some((cursor, scope))
}

pub(super) fn check_cursor(spool: &Path, cursor: Position, last: Position) -> Result<(), Refusal> {
    if cursor > last {
        let (stored, last) = (cursor.get(), last.get());
        let found = format!("the stored cursor {stored} stands past the last position {last}");
        return Err(Refusal::new(Reason::Spool, spool.display(), found));
    }
    Ok(())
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

/// Keeping `lease` last holds the data directory's lock while `Held` drops its handles.
pub(super) struct Held {
    pub stores: Stores,
    pub spool: IntakeSpool,
    pin: File,
    sink_identity: (u64, u64, u32),
    lease: Lock,
}

type Repair = fn(&Path) -> Result<(), OpenError>;

#[derive(Clone, Copy)]
pub struct Handles<'a> {
    pub records: &'a SqliteStore,
    pub blobs: &'a FsBlobStore,
    pub spool: &'a IntakeSpool,
}

impl Held {
    pub(super) fn handles(&self) -> Handles<'_> {
        Handles {
            records: &self.stores.records,
            blobs: &self.stores.blobs,
            spool: &self.spool,
        }
    }

    pub(super) fn fold(&self, data: &Path) -> Result<(), Refusal> {
        let folded = self.stores.records.fold().map_err(stores::Error::Records);
        folded.map_err(refused(Reason::Stores, data.display()))
    }

    pub(super) fn written(self, data: &Path, repair: Repair) -> Result<Opened, Refusal> {
        let destination = self.sink(data, repair)?;
        self.write(data)?;
        Ok(self.opened(destination))
    }

    pub(super) fn sink(&self, data: &Path, repair: Repair) -> Result<FileDestination, Refusal> {
        let pinned = PathBuf::from(format!("/proc/self/fd/{}", self.pin.as_raw_fd()));
        let destination = repair(&pinned).and_then(|()| FileDestination::open(&pinned));
        destination.map_err(refused_at(Reason::Sink, data, SINK))
    }

    pub(super) fn write(&self, data: &Path) -> Result<(), Refusal> {
        self.fold(data)?;
        let released = self.stores.blobs.release();
        released.map_err(|error| unread_blob(data, error))?;
        let folded = self.spool.fold();
        folded.map_err(refused_at(Reason::Spool, data, SPOOL))
    }

    pub(super) fn opened(self, destination: FileDestination) -> Opened {
        Opened {
            records: Arc::new(self.stores.records),
            blobs: Arc::new(self.stores.blobs),
            spool: Arc::new(self.spool),
            sink: Arc::new(destination),
            sink_identity: self.sink_identity,
            lease: self.lease,
        }
    }
}

pub(super) fn unread_blob(data: &Path, found: impl std::fmt::Display) -> Refusal {
    let found = format!("the blob of no bytes does not read back: {found}");
    Refusal::new(Reason::Stores, data.join(BLOBS).display(), found)
}

/// `set_up` requires a readable mask with `mask & 0o700 == 0` and a readable file size limit equal to
/// `UNLIMITED`. If either check fails, `set_up` returns `Err(Reason::Stores)`.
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
    set_up_named(layout, store_clock, publish, ids, stops, fns).map_err(|refusal| refusal.reason())
}

pub fn set_up_named(
    layout: &Layout,
    store_clock: &HostClock,
    publish: &BTreeSet<DestinationId>,
    ids: (&dyn Clock, &dyn Entropy),
    stops: &Stops,
    fns: HostFns,
) -> Result<Opened, Refusal> {
    set_up_held(layout, store_clock, publish, ids, stops, fns, None)?
        .written(layout.data(), FileDestination::repair)
}

/// `look` returns the locks of `var/tod` and `data` where the scope of `intake` that `data` stores has the id `name`. It
/// changes no name, no mode and no byte, and opens no handle of the engine.
#[cfg(all(feature = "host-os", feature = "listener-https"))]
pub(super) fn look(layout: &Layout, name: ScopeId, fns: HostFns) -> Result<(Lock, Lock), String> {
    let (tod, data) = (layout.tod(), layout.data());
    let told = |refusal: Refusal| refusal.to_string();
    for dir in [tod.parent().unwrap_or(tod), tod, data] {
        let found = fs::symlink_metadata(dir);
        if !matches!(&found, Ok(found) if found.is_dir() && found.uid() == layout.user()) {
            let gone = matches!(&found, Err(error) if error.kind() == io::ErrorKind::NotFound);
            let absent = || "absent, and TOD_ROOT names a root that stands".to_owned();
            let found = if gone { absent() } else { stated(found) };
            return Err(told(Refusal::new(Reason::Stores, dir.display(), found)));
        }
    }
    let lock = stores::lock(tod).map_err(|unlocked| match unlocked {
        Unlocked::Held => "another process holds the root".to_owned(),
        Unlocked::Failed(kind) => told(Refusal::new(Reason::Stores, tod.display(), kind)),
    })?;
    let lease = stores::lock_within(data, LEASE_TRIES, || (fns.pause)(LEASE_PAUSE));
    let held = "another process holds the lease";
    let lease = lease.map_err(|unlocked| told(locked(unlocked, data, held)))?;
    let found = match stored_root(&lease.path()) {
        Ok(stored) if stored == name => return Ok((lock, lease)),
        Ok(stored) => format!("TOD_ROOT differs from the stored root, {stored}"),
        Err(found) => found,
    };
    Err(told(super::wire::at_records(data, found)))
}

#[cfg(all(feature = "host-os", feature = "listener-https"))]
fn stored_root(data: &Path) -> Result<ScopeId, String> {
    use tod_store_sqlite::{FILE_NAME, NotJudged, READ_FLAGS, Rows};
    let main = data.join(RECORDS).join(FILE_NAME);
    let unread = |found: NotJudged| format!("not read: {}", super::across::reason(found));
    let open = |suffix| {
        let mut options = OpenOptions::new();
        let options = options.read(true).custom_flags(READ_FLAGS);
        match options.open(stores::beside(&main, suffix)) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            file => file.map(Some).map_err(|error| unread(error.into())),
        }
    };
    if open("-journal")?.is_some() {
        return Err("a rollback journal stands beside the store".to_owned());
    }
    let (main, log) = (open("")?.ok_or("no record store")?, open("-wal")?);
    let mut rows = Rows::of(&main, log.as_ref()).map_err(unread)?;
    let root = root_by(|key| rows.get(key), &source()).map_err(unread)?;
    let none = "the cursor of intake or its scope does not read as a root scope";
    Ok(root.ok_or(none)?.1.id)
}

/// Given `held`, the lease that `look` took, `set_up_held` opens that directory alone. With none it builds an absent `data`.
pub(super) fn set_up_held(
    layout: &Layout,
    store_clock: &HostClock,
    publish: &BTreeSet<DestinationId>,
    ids: (&dyn Clock, &dyn Entropy),
    stops: &Stops,
    fns: HostFns,
    held: Option<Lock>,
) -> Result<Held, Refusal> {
    let mask = (fns.umask)();
    if mask.is_none_or(|mask| mask & 0o700 != 0) {
        let found = mask.map_or_else(|| "unreadable".to_owned(), |mask| format!("{mask:04o}"));
        return Err(Refusal::new(Reason::Stores, "the process's mask", found));
    }
    let limit = (fns.file_limit)();
    if limit != Some(UNLIMITED) {
        let found = limit.map_or_else(|| "unreadable".to_owned(), |limit| format!("{limit} bytes"));
        return Err(Refusal::new(
            Reason::Stores,
            "the process's file size limit",
            found,
        ));
    }
    layout.made().map_err(|(dir, error)| {
        let (entry, found) = unmade(dir, &error);
        Refusal::new(Reason::Stores, entry, found)
    })?;
    restoring(layout.data()).map_or(Ok(()), Err)?;
    let (tod, data) = (layout.tod(), layout.data());
    let lease = match fs::symlink_metadata(data) {
        Ok(found) if found.is_dir() => {
            let pause = || (fns.pause)(LEASE_PAUSE);
            let lease = held
                .map_or_else(|| stores::lock_within(data, LEASE_TRIES, pause), Ok)
                .map_err(|unlocked| locked(unlocked, data, "another process holds the lease"))?;
            match lease.holds(data) {
                Ok(true) => lease,
                Ok(false) => {
                    let found = "a directory other than the one the lease holds";
                    return Err(Refusal::new(Reason::Stores, data.display(), found));
                }
                Err(error) => return Err(Refusal::new(Reason::Stores, data.display(), error)),
            }
        }
        Err(error) if held.is_none() && error.kind() == io::ErrorKind::NotFound => {
            on_xfs(fns, tod, Reason::Stores)?;
            let foreign = layout.foreign();
            if let Some(name) = foreign.map_err(refused(Reason::Stores, tod.display()))? {
                let found = "an entry that no start makes, beside an absent data";
                return Err(Refusal::new(
                    Reason::Stores,
                    tod.join(name).display(),
                    found,
                ));
            }
            let crowded = layout.crowded();
            if let Some(text) = crowded.map_err(refused(Reason::Stores, tod.display()))? {
                return Err(Refusal::new(Reason::Stores, tod.display(), text));
            }
            build(layout, store_clock, publish, ids, stops, fns)?
        }
        found => return Err(Refusal::new(Reason::Stores, data.display(), stated(found))),
    };
    open(layout, store_clock, lease, fns)
}

#[must_use]
pub fn restoring(data: &Path) -> Option<Refusal> {
    let data = stores::resolve(data).ok()?;
    let above = if data.ends_with("..") {
        data.join("..")
    } else {
        data.parent()?.to_path_buf()
    };
    let entry = above.join(RESTORING);
    match stores::stands(&entry) {
        Ok(false) => None,
        Ok(true) => {
            let found = "the mark of a root under restore";
            Some(Refusal::new(Reason::Stores, entry.display(), found))
        }
        Err(error) => Some(Refusal::new(Reason::Stores, entry.display(), error)),
    }
}

fn stated(found: io::Result<fs::Metadata>) -> String {
    found.map_or_else(|error| error.to_string(), |found| state(&found))
}

fn state(found: &fs::Metadata) -> String {
    let (mode, user) = (found.mode() & 0o7777, found.uid());
    let owned = |kind| format!("{kind}, mode {mode:04o}, user {user}");
    let kind = found.file_type();
    if kind.is_dir() {
        owned("a directory")
    } else if kind.is_file() {
        let names = found.nlink();
        let plural = if names == 1 { "" } else { "s" };
        format!("{}, {names} name{plural}", owned("a file"))
    } else if kind.is_symlink() {
        "a link".to_owned()
    } else {
        "another kind of entry".to_owned()
    }
}

pub(super) fn unmade(dir: &Path, error: &io::Error) -> (String, String) {
    let found = fs::symlink_metadata(dir);
    let text = error.to_string();
    let found = if found.as_ref().is_err_and(|read| read.to_string() == text) {
        text
    } else {
        format!("{}: {text}", stated(found))
    };
    (dir.display().to_string(), found)
}

fn locked(unlocked: Unlocked, dir: &Path, held: &str) -> Refusal {
    match unlocked {
        Unlocked::Held => Refusal::new(Reason::Stores, dir.display(), held),
        Unlocked::Failed(kind) => Refusal::new(Reason::Stores, dir.display(), kind),
    }
}

fn on_xfs(fns: HostFns, dir: &Path, reason: Reason) -> Result<(), Refusal> {
    let kind = (fns.file_system)(dir);
    let found = || {
        if kind.is_none() && fs::symlink_metadata(dir).is_ok_and(|entry| entry.is_symlink()) {
            return "a link".to_owned();
        }
        format!("file system {}", kind.as_deref().unwrap_or("unreadable"))
    };
    let refusal = || Refusal::new(reason, dir.display(), found());
    (kind.as_deref() == Some(XFS))
        .then_some(())
        .ok_or_else(refusal)
}

fn build(
    layout: &Layout,
    store_clock: &HostClock,
    publish: &BTreeSet<DestinationId>,
    ids: (&dyn Clock, &dyn Entropy),
    stops: &Stops,
    fns: HostFns,
) -> Result<Lock, Refusal> {
    let (_, entropy) = ids;
    let staging = layout
        .tod()
        .join(format!("{STAGING}{:032x}", entropy.next_u128()));
    let at = |reason| refused(reason, staging.display());
    stores::make_new_private_dir(&staging).map_err(at(Reason::Stores))?;
    let held = "another process holds its lock";
    let lease = stores::lock(&staging).map_err(|unlocked| locked(unlocked, &staging, held))?;
    stops(Stop::Staging(&staging));
    make_sink(&staging, fns.sync).map_err(at(Reason::Sink))?;
    stops(Stop::Sink);
    let made = stores::create_on(&staging, store_clock.clone());
    let made = made.map_err(refused(Reason::Stores, staging.display()))?;
    stops(Stop::Stores);
    let created = store_clock();
    let spool = staging.join(SPOOL);
    let spool =
        IntakeSpool::create(&spool, created).map_err(refused(Reason::Spool, spool.display()))?;
    stops(Stop::Spool);
    register(&staging, &made, (source(), publish, BUDGET), ids, stops)?;
    if let Some(cap) = layout.triage_cap {
        let added = (Source::Triage.id(), &sink_alone(), cap);
        register(&staging, &made, added, ids, stops)?;
    }
    stops(Stop::Registered);
    drop((spool, made));
    stops(Stop::Dropped(&staging));
    if let Some((reason, file)) = unclosed(&staging).map_err(at(Reason::Stores))? {
        let found = "an engine file beside a closed store";
        return Err(Refusal::new(reason, file.display(), found));
    }
    fs::rename(&staging, layout.data()).map_err(at(Reason::Stores))?;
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

fn unclosed(staging: &Path) -> io::Result<Option<(Reason, PathBuf)>> {
    for part in [RECORDS, SPOOL, BLOBS] {
        let reason = if part == SPOOL {
            Reason::Spool
        } else {
            Reason::Stores
        };
        for entry in fs::read_dir(staging.join(part))? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if ENGINE_SUFFIXES.iter().any(|end| name.ends_with(end)) {
                return Ok(Some((reason, entry.path())));
            }
        }
    }
    Ok(None)
}

pub(crate) fn private(path: &Path, dir: bool, uid: u32) -> bool {
    fs::symlink_metadata(path).is_ok_and(|found| kept(&found, dir, uid))
}

fn kept(found: &fs::Metadata, dir: bool, uid: u32) -> bool {
    let kind = match dir {
        true => found.is_dir() && found.mode() & 0o700 == 0o700,
        false => found.is_file() && found.nlink() == 1,
    };
    kind && found.uid() == uid && found.mode() & 0o077 == 0
}

#[cfg(test)]
fn compartments(blobs: &Path, uid: u32) -> bool {
    listed(blobs, uid).is_ok()
}

fn listed(blobs: &Path, uid: u32) -> Result<(), Refusal> {
    let at = || refused(Reason::Stores, blobs.display());
    for entry in fs::read_dir(blobs).map_err(at())? {
        let entry = entry.map_err(at())?;
        if !tod_blob_fs::is_compartment_file(&entry.file_name()) {
            continue;
        }
        let found = entry.metadata();
        if !found
            .as_ref()
            .is_ok_and(|found| found.is_file() && found.uid() == uid)
        {
            let path = entry.path();
            return Err(Refusal::new(Reason::Stores, path.display(), stated(found)));
        }
    }
    Ok(())
}

fn register(
    staging: &Path,
    made: &Stores,
    (source, publish, budget): (SourceId, &BTreeSet<DestinationId>, Cost),
    (clock, entropy): (&dyn Clock, &dyn Entropy),
    stops: &Stops,
) -> Result<(), Refusal> {
    let now = made
        .records
        .now()
        .map_err(refused_at(Reason::Stores, staging, RECORDS))?;
    let scope = ScopeId::mint(clock.now(), entropy.next_u128())
        .filter(|scope| *scope != ScopeId::STORE)
        .ok_or_else(|| {
            let found = "the minted scope id is absent or the store's own";
            Refusal::new(Reason::Stores, staging.join(RECORDS).display(), found)
        })?;
    let compartment = CompartmentId::of(scope);
    let authority = publish.iter().fold(
        Authority::empty().with_read(compartment),
        |authority, destination| authority.with_publish(destination.clone()),
    );
    made.blobs
        .put(compartment, &[])
        .map_err(refused_at(Reason::Stores, staging, BLOBS))?;
    stops(Stop::BlobPut);
    let record = Scope::new(
        scope,
        authority,
        Budget::capped_at(budget),
        compartment,
        now,
    );
    let cursor = SourceCursor::new(source, STALE_AFTER_MS, scope, compartment, now);
    let registration = Transaction::new()
        .put(Record::Scope(record), Expect::Absent)
        .put(Record::SourceCursor(cursor), Expect::Absent);
    let commit = made.records.commit(registration);
    commit.map_err(refused_at(Reason::Stores, staging, RECORDS))?;
    Ok(())
}

fn open(
    layout: &Layout,
    store_clock: &HostClock,
    lease: Lock,
    fns: HostFns,
) -> Result<Held, Refusal> {
    let tod = layout.tod();
    File::open(tod)
        .and_then(|dir| (fns.sync)(&dir))
        .map_err(refused(Reason::Stores, tod.display()))?;
    let (data, uid) = (layout.data(), layout.user());
    first_steps(data, uid, store_clock, lease, fns, stores::open_held_on)
}

/// `every_main_file` includes the spool's main file when its directory exists, after the compartment and record files.
pub fn every_main_file(data: &Path) -> io::Result<Vec<PathBuf>> {
    let data = stores::resolve(data)?;
    let mut mains = stores::main_files(&data)?;
    let spool = data.join(SPOOL);
    match fs::symlink_metadata(&spool) {
        Ok(found) if found.is_dir() => mains.push(spool.join(tod_intake_spool::FILE_NAME)),
        Ok(_) => return Err(io::ErrorKind::NotADirectory.into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    Ok(mains)
}

pub fn reason(main: &Path) -> Reason {
    match main.ends_with(tod_intake_spool::FILE_NAME) {
        true => Reason::Spool,
        false => Reason::Stores,
    }
}

/// `judge` raises the record store's form level if it is below this binary's level.
pub fn judge(
    data: &Path,
    uid: u32,
    store_clock: &HostClock,
    lease: Lock,
    fns: HostFns,
) -> Result<Opened, Refusal> {
    let open_stores = stores::open_held_on;
    judge_with(data, uid, store_clock, lease, fns, open_stores, |_| Ok(()))
}

/// `judge_as_found` preserves the record store's form level.
///
/// # Errors
///
/// `judge_as_found` returns a `Refusal` with `Reason::Stores` when `stores::open_held_as_found_on` returns an error.
pub fn judge_as_found(
    data: &Path,
    uid: u32,
    store_clock: &HostClock,
    lease: Lock,
    fns: HostFns,
) -> Result<Opened, Refusal> {
    judge_with(
        data,
        uid,
        store_clock,
        lease,
        fns,
        stores::open_held_as_found_on,
        |_| Ok(()),
    )
}

/// `judge_with` passes the pinned descriptor path to `repair` and opens the destination on that path only if
/// `repair` succeeds.
fn judge_with(
    data: &Path,
    uid: u32,
    store_clock: &HostClock,
    lease: Lock,
    fns: HostFns,
    open_stores: fn(&Path, HostClock) -> Result<Stores, stores::Error>,
    repair: Repair,
) -> Result<Opened, Refusal> {
    first_steps(data, uid, store_clock, lease, fns, open_stores)?.written(data, repair)
}

pub(super) fn first_steps(
    data: &Path,
    uid: u32,
    store_clock: &HostClock,
    lease: Lock,
    fns: HostFns,
    open_stores: fn(&Path, HostClock) -> Result<Stores, stores::Error>,
) -> Result<Held, Refusal> {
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
    for (path, dir, reason) in &parts {
        let found = fs::symlink_metadata(path);
        if !found.as_ref().is_ok_and(|found| kept(found, *dir, uid)) {
            return Err(Refusal::new(*reason, path.display(), stated(found)));
        }
    }
    let main = spool.join(tod_intake_spool::FILE_NAME);
    let found = fs::symlink_metadata(&main);
    if found
        .as_ref()
        .map_or(true, |found| found.mode() & 0o200 == 0)
    {
        return Err(Refusal::new(Reason::Spool, main.display(), stated(found)));
    }
    let index = spool.join(format!("{}-shm", tod_intake_spool::FILE_NAME));
    let found = fs::symlink_metadata(&index);
    if found.as_ref().is_ok_and(|found| !found.is_file()) {
        return Err(Refusal::new(Reason::Spool, index.display(), stated(found)));
    }
    listed(&data.join(BLOBS), uid)?;
    let mains = every_main_file(data).map_err(refused(Reason::Stores, data.display()))?;
    let advised = fns.drop_logs_advised(&mains);
    let advised = advised.map_err(|error| match &error {
        stores::Error::Held(main)
        | stores::Error::Log(main, _)
        | stores::Error::Told(main, _)
        | stores::Error::Moved(main)
        | stores::Error::Uncut(main, _) => Refusal::new(reason(main), main.display(), &error),
        stores::Error::Records(_)
        | stores::Error::Blobs(_)
        | stores::Error::OneOfTwo
        | stores::Error::NotFull(_)
        | stores::Error::Root(_)
        | stores::Error::Quarantined(_) => Refusal::new(Reason::Stores, data.display(), &error),
    })?;
    if let Some((main, found)) = fns.read_pairs(&mains) {
        return Err(Refusal::new(reason(main), main.display(), found));
    }
    // Closing a descriptor drops the process's record locks on that file, so `read_named_blocks` runs before
    // `open_stores`.
    let named = stores::read_named_blocks(&advised, fns.read_range);
    let opened =
        open_stores(data, store_clock.clone()).map_err(refused(Reason::Stores, data.display()))?;
    for (main, pieces) in named {
        opened.blobs.read_behind_puts(main, pieces, fns.read_range);
    }
    if let Some(fault) = opened.blobs.root_fault() {
        let blobs = data.join(BLOBS);
        return Err(Refusal::new(Reason::Stores, blobs.display(), fault));
    }
    for source in [Source::Held.id(), Source::Triage.id()] {
        let root = read_root_of(&opened.records, &source);
        if let Some((cursor, _)) = root.map_err(refused_at(Reason::Stores, data, RECORDS))? {
            let last = IntakeSpool::last_as_found(&spool, &source)
                .map_err(refused(Reason::Spool, spool.display()))?;
            check_cursor(&spool, cursor.position, last)?;
        }
    }
    opened.blobs.hold();
    let spool =
        IntakeSpool::open_sole_held(&spool).map_err(refused(Reason::Spool, spool.display()))?;
    let at = || refused(Reason::Sink, sink.display());
    let unknown = || {
        Refusal::new(
            Reason::Sink,
            sink.display(),
            "no open flags for this target",
        )
    };
    let flags = SINK_FLAGS.ok_or_else(unknown)?;
    let pin = OpenOptions::new()
        .read(true)
        .custom_flags(flags)
        .open(&sink)
        .map_err(at())?;
    let found = pin.metadata().map_err(at())?;
    if !found.is_file() || found.nlink() != 1 || found.uid() != uid || found.mode() & 0o077 != 0 {
        return Err(Refusal::new(Reason::Sink, sink.display(), state(&found)));
    }
    Ok(Held {
        stores: opened,
        spool,
        pin,
        sink_identity: (found.dev(), found.ino(), uid),
        lease,
    })
}

#[cfg(test)]
mod tests {
    use std::fs::{self, DirBuilder, Permissions};
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, symlink};

    use super::{compartments, private, restoring, stated, unmade};
    use crate::stores::{self, Scratch};

    #[cfg(feature = "host-os")]
    #[test]
    fn an_interrupted_registration_read_keeps_the_spool_log() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        use super::{HostFns, RECORDS, SPOOL, SqliteStore, judge_with};
        use crate::load;
        use rusqlite::{Connection, config::DbConfig};

        let binary = std::env::current_exe().expect("the test binary");
        let root = binary.parent().expect("the test binary's directory");
        let case = Scratch::new(root, "setup-interrupted").expect("a new scratch directory");
        let (run, opened) = load::open_on_host(case.path()).expect("a built root");
        let cursor = load::cursor(&*opened.records).expect("the cursor");
        drop(opened);
        let data = run.path().join("var/tod/data");
        let spool = data.join(SPOOL);
        let edit = Connection::open(spool.join(tod_intake_spool::FILE_NAME)).expect("the spool");
        edit.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
            .expect("keep the log at close");
        let version: i64 = edit
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        edit.pragma_update(None, "user_version", version).unwrap();
        drop(edit);
        let log = spool.join(format!("{}-wal", tod_intake_spool::FILE_NAME));
        let before = fs::read(&log).expect("the spool log");
        assert!(before.len() > 32, "a log with frames");
        let judged = judge_with(
            &data,
            fs::metadata(&data).unwrap().uid(),
            &load::host_clock(),
            stores::lock(&data).expect("the lease"),
            HostFns::system(),
            |data, clock| {
                let stores::Stores { records, blobs } = stores::open_on(data, clock.clone())?;
                drop(records);
                let mut db =
                    Connection::open(data.join(RECORDS).join(tod_store_sqlite::FILE_NAME)).unwrap();
                let armed = Arc::new(AtomicBool::new(false));
                let interrupt = armed.clone();
                db.progress_handler(1, Some(move || interrupt.swap(false, Ordering::Relaxed)))
                    .unwrap();
                let records = SqliteStore::from_connection(db, clock).unwrap();
                armed.store(true, Ordering::Relaxed);
                assert!(load::cursor(&records).is_err());
                assert!(records.fault().is_none());
                assert!(load::cursor(&records).is_ok());
                armed.store(true, Ordering::Relaxed);
                Ok(stores::Stores { records, blobs })
            },
            |_| Ok(()),
        );
        let result = judged.map(drop);
        assert!(
            fs::read(&log).expect("the spool log") == before,
            "the interrupted lookup must preserve the spool log"
        );
        let refused = result.expect_err("an interrupted pre-open lookup");
        assert!(
            refused.to_string().starts_with(&format!(
                "stores: {}: unavailable:",
                data.join(RECORDS).display()
            )),
            "{refused}"
        );
        load::removed(&run, cursor.compartment).expect("the root's names are removed");
        case.remove(&[], &[case.path().to_path_buf()]).unwrap();
    }

    #[cfg(feature = "host-os")]
    #[test]
    fn an_interrupted_scope_lookup_refuses_and_keeps_the_spool_s_files() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicI64, Ordering};

        use super::{HostFns, Key, RECORDS, RecordStore, SPOOL, SqliteStore, judge_with};
        use crate::load;
        use rusqlite::{Connection, config::DbConfig};

        const COUNTING: i64 = i64::MAX / 2;
        const OFF: i64 = -1;

        let binary = std::env::current_exe().expect("the test binary");
        let root = binary.parent().expect("the test binary's directory");
        let case = Scratch::new(root, "setup-interrupted-scope").expect("a new scratch directory");
        let (run, opened) = load::open_on_host(case.path()).expect("a built root");
        let cursor = load::cursor(&*opened.records).expect("the cursor");
        drop(opened);
        let data = run.path().join("var/tod/data");
        let spool = data.join(SPOOL);
        let main = spool.join(tod_intake_spool::FILE_NAME);
        let edit = Connection::open(&main).expect("the spool");
        edit.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
            .expect("keep the log at close");
        let version: i64 = edit
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        edit.pragma_update(None, "user_version", version).unwrap();
        drop(edit);
        let log = spool.join(format!("{}-wal", tod_intake_spool::FILE_NAME));
        let files = || [&main, &log].map(|file| fs::read(file).expect("a file of the spool"));
        let before = files();
        assert!(before[1].len() > 32, "a log with frames");
        let judged = judge_with(
            &data,
            fs::metadata(&data).unwrap().uid(),
            &load::host_clock(),
            stores::lock(&data).expect("the lease"),
            HostFns::system(),
            |data, clock| {
                let stores::Stores { records, blobs } = stores::open_on(data, clock.clone())?;
                drop(records);
                let mut db =
                    Connection::open(data.join(RECORDS).join(tod_store_sqlite::FILE_NAME)).unwrap();
                let left = Arc::new(AtomicI64::new(OFF));
                let steps = left.clone();
                db.progress_handler(1, Some(move || steps.fetch_sub(1, Ordering::Relaxed) == 0))
                    .unwrap();
                let records = SqliteStore::from_connection(db, clock).unwrap();
                let cursor = load::cursor(&records).expect("the cursor");
                let scope = Key::Scope(cursor.scope);
                assert!(matches!(records.get(&scope), Ok(Some(_))), "the scope");
                left.store(COUNTING, Ordering::Relaxed);
                assert!(load::cursor(&records).is_ok());
                let first = COUNTING - left.swap(OFF, Ordering::Relaxed);
                assert!(first > 0, "the cursor's lookup calls the handler");
                left.store(first, Ordering::Relaxed);
                assert!(load::cursor(&records).is_ok(), "the first lookup passes");
                assert!(records.get(&scope).is_err(), "the second lookup fails");
                assert!(records.fault().is_none());
                assert!(matches!(records.get(&scope), Ok(Some(_))), "the scope");
                left.store(first, Ordering::Relaxed);
                Ok(stores::Stores { records, blobs })
            },
            |_| Ok(()),
        );
        let result = judged.map(drop);
        assert!(
            files() == before,
            "the interrupted lookup of the scope must keep the spool's main file and log"
        );
        let refused = result.expect_err("an interrupted lookup of the scope ahead of the open");
        assert!(
            refused.to_string().starts_with(&format!(
                "stores: {}: unavailable:",
                data.join(RECORDS).display()
            )),
            "{refused}"
        );
        load::removed(&run, cursor.compartment).expect("the root's names are removed");
        case.remove(&[], &[case.path().to_path_buf()]).unwrap();
    }

    #[cfg(feature = "host-os")]
    #[test]
    fn an_interrupted_lookup_of_triage_s_cursor_refuses_and_keeps_the_spool_s_files() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicI64, Ordering};

        use super::{HostFns, Key, RECORDS, RecordStore, SPOOL, Source, SqliteStore, judge_with};
        use crate::load;
        use rusqlite::{Connection, config::DbConfig};

        const COUNTING: i64 = i64::MAX / 2;
        const OFF: i64 = -1;

        let binary = std::env::current_exe().expect("the test binary");
        let root = binary.parent().expect("the test binary's directory");
        let case = Scratch::new(root, "setup-interrupted-triage").expect("a new scratch directory");
        let (run, opened) = load::open_on_host(case.path()).expect("a built root");
        let cursor = load::cursor(&*opened.records).expect("the cursor");
        drop(opened);
        let data = run.path().join("var/tod/data");
        let spool = data.join(SPOOL);
        let main = spool.join(tod_intake_spool::FILE_NAME);
        let edit = Connection::open(&main).expect("the spool");
        edit.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
            .expect("keep the log at close");
        let version: i64 = edit
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        edit.pragma_update(None, "user_version", version).unwrap();
        drop(edit);
        let log = spool.join(format!("{}-wal", tod_intake_spool::FILE_NAME));
        let files = || [&main, &log].map(|file| fs::read(file).expect("a file of the spool"));
        let before = files();
        assert!(before[1].len() > 32, "a log with frames");
        let judged = judge_with(
            &data,
            fs::metadata(&data).unwrap().uid(),
            &load::host_clock(),
            stores::lock(&data).expect("the lease"),
            HostFns::system(),
            |data, clock| {
                let stores::Stores { records, blobs } = stores::open_on(data, clock.clone())?;
                drop(records);
                let mut db =
                    Connection::open(data.join(RECORDS).join(tod_store_sqlite::FILE_NAME)).unwrap();
                let left = Arc::new(AtomicI64::new(OFF));
                let steps = left.clone();
                db.progress_handler(1, Some(move || steps.fetch_sub(1, Ordering::Relaxed) == 0))
                    .unwrap();
                let records = SqliteStore::from_connection(db, clock).unwrap();
                let held = load::cursor(&records).expect("the cursor");
                let scope = Key::Scope(held.scope);
                let triage = Key::SourceCursor(Source::Triage.id());
                let intake = |records: &SqliteStore| {
                    assert!(load::cursor(records).is_ok(), "the cursor of intake");
                    assert!(matches!(records.get(&scope), Ok(Some(_))), "its scope");
                };
                intake(&records);
                assert!(matches!(records.get(&triage), Ok(None)), "no triage");
                left.store(COUNTING, Ordering::Relaxed);
                intake(&records);
                let both = COUNTING - left.swap(OFF, Ordering::Relaxed);
                assert!(both > 0, "the lookups of intake call the handler");
                left.store(both, Ordering::Relaxed);
                intake(&records);
                assert!(records.get(&triage).is_err(), "the third lookup fails");
                assert!(records.fault().is_none());
                assert!(matches!(records.get(&triage), Ok(None)), "no triage");
                left.store(both, Ordering::Relaxed);
                Ok(stores::Stores { records, blobs })
            },
            |_| Ok(()),
        );
        let result = judged.map(drop);
        assert!(
            files() == before,
            "the interrupted lookup of triage's cursor must keep the spool's main file and log"
        );
        let refused = result.expect_err("an interrupted lookup of triage's cursor");
        assert!(
            refused.to_string().starts_with(&format!(
                "stores: {}: unavailable:",
                data.join(RECORDS).display()
            )),
            "{refused}"
        );
        load::removed(&run, cursor.compartment).expect("the root's names are removed");
        case.remove(&[], &[case.path().to_path_buf()]).unwrap();
    }

    #[cfg(feature = "host-os")]
    type OpenStores = fn(&super::Path, super::HostClock) -> Result<stores::Stores, stores::Error>;

    #[cfg(feature = "host-os")]
    fn without_the_row(
        data: &super::Path,
        clock: super::HostClock,
        key: fn(&super::SourceCursor) -> super::Key,
    ) -> Result<stores::Stores, stores::Error> {
        use super::{RECORDS, RecordStore, SqliteStore};
        use rusqlite::Connection;

        let stores::Stores { records, blobs } = stores::open_on(data, clock.clone())?;
        let key = key(&crate::load::cursor(&records).expect("the cursor"));
        drop(records);
        let main = data.join(RECORDS).join(tod_store_sqlite::FILE_NAME);
        let db = Connection::open(&main).unwrap();
        let sql = "DELETE FROM record WHERE kind = ?1 AND key = ?2";
        let gone = db.execute(sql, rusqlite::params![key.kind().code(), key.to_bytes()]);
        assert_eq!(gone.expect("the delete"), 1, "the row under the key");
        drop(db);
        let db = Connection::open(&main).unwrap();
        let records = SqliteStore::from_connection(db, clock).unwrap();
        assert!(matches!(records.get(&key), Ok(None)), "no record");
        Ok(stores::Stores { records, blobs })
    }

    #[cfg(feature = "host-os")]
    fn opens_as_unregistered(name: &str, open_stores: OpenStores) {
        use super::{HostFns, judge_with};
        use crate::load;

        let binary = std::env::current_exe().expect("the test binary");
        let root = binary.parent().expect("the test binary's directory");
        let case = Scratch::new(root, name).expect("a new scratch directory");
        let (run, opened) = load::open_on_host(case.path()).expect("a built root");
        let cursor = load::cursor(&*opened.records).expect("the cursor");
        drop(opened);
        let data = run.path().join("var/tod/data");
        let judged = judge_with(
            &data,
            fs::metadata(&data).unwrap().uid(),
            &load::host_clock(),
            stores::lock(&data).expect("the lease"),
            HostFns::system(),
            open_stores,
            |_| Ok(()),
        );
        judged
            .map(drop)
            .expect("a registration that reads as none is no failed read");
        load::removed(&run, cursor.compartment).expect("the root's names are removed");
        case.remove(&[], &[case.path().to_path_buf()]).unwrap();
    }

    #[cfg(feature = "host-os")]
    #[test]
    fn a_store_with_no_cursor_of_intake_reads_as_no_registration_and_the_set_up_opens() {
        opens_as_unregistered("setup-no-cursor", |data, clock| {
            without_the_row(data, clock, |cursor| {
                super::Key::SourceCursor(cursor.source.clone())
            })
        });
    }

    #[cfg(feature = "host-os")]
    #[test]
    fn a_cursor_whose_scope_has_no_record_reads_as_no_registration_and_the_set_up_opens() {
        opens_as_unregistered("setup-no-scope", |data, clock| {
            without_the_row(data, clock, |cursor| super::Key::Scope(cursor.scope))
        });
    }

    #[cfg(feature = "host-os")]
    #[test]
    fn the_repair_is_handed_the_admitted_descriptor_s_path() {
        use super::{HostFns, OpenError, SINK, judge_with};
        use crate::load;

        let binary = std::env::current_exe().expect("the test binary");
        let root = binary.parent().expect("the test binary's directory");
        let case = Scratch::new(root, "setup-repair").expect("a new scratch directory");
        let (run, opened) = load::open_on_host(case.path()).expect("a built root");
        let cursor = load::cursor(&*opened.records).expect("the cursor");
        drop(opened);
        let data = run.path().join("var/tod/data");
        let sink = data.join(SINK);
        let found = fs::metadata(&sink).expect("the sink");
        let lease = stores::lock(&data).expect("the root's lease");
        let (uid, clock, fns) = (found.uid(), load::host_clock(), HostFns::system());
        let judged = judge_with(&data, uid, &clock, lease, fns, stores::open_on, |given| {
            let found = fs::metadata(given).map_err(OpenError::Io)?;
            let mut matching = 0;
            for entry in fs::read_dir("/proc/self/fd").expect("the descriptor table") {
                let path = entry.expect("a descriptor entry").path();
                let target = fs::metadata(path).expect("the descriptor's target");
                if (target.dev(), target.ino()) == (found.dev(), found.ino()) {
                    matching += 1;
                }
            }
            assert_eq!(matching, 1, "only the pin may hold the sink during repair");
            let given = format!("{} {} {}", given.display(), found.dev(), found.ino());
            Err(OpenError::Unrepaired(std::io::Error::other(given)))
        });
        let refused = judged.map(drop).expect_err("the repair's own error");
        let refused = refused.to_string();
        let text = "the destination file could not be repaired";
        let opens = format!("sink: {}: {text}: /proc/self/fd/", sink.display());
        let given = refused.strip_prefix(&opens).unwrap_or(&refused);
        let (descriptor, file) = given.split_once(' ').unwrap_or_default();
        assert!(descriptor.parse::<u32>().is_ok(), "{refused}");
        assert_eq!(file, format!("{} {}", found.dev(), found.ino()));
        load::removed(&run, cursor.compartment).expect("the root's names are removed");
        case.remove(&[], &[case.path().to_path_buf()])
            .expect("the case's names are removed");
    }

    #[test]
    fn an_unmade_directory_s_read_error_equal_to_its_making_s_error_is_named_once() {
        let binary = std::env::current_exe().expect("the test binary");
        let root = binary.parent().expect("the test binary's directory");
        let case = Scratch::new(root, "setup-unmade").expect("a new scratch directory");
        let var = case.path().join("absent").join("var");
        let read = fs::symlink_metadata(&var).expect_err("no var");
        let making = fs::create_dir(&var).expect_err("no parent of var");
        assert_eq!(read.to_string(), making.to_string());
        let named = var.display().to_string();
        assert_eq!(unmade(&var, &making), (named.clone(), read.to_string()));
        let denied = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        assert_eq!(unmade(&var, &denied), (named, format!("{read}: {denied}")));
        let absent = std::io::Error::from(std::io::ErrorKind::NotFound);
        assert_eq!(absent.kind(), read.kind());
        assert_ne!(absent.to_string(), read.to_string());
        assert_eq!(
            unmade(&var, &absent),
            (var.display().to_string(), format!("{read}: {absent}"))
        );
        case.remove(&[], &[case.path().to_path_buf()])
            .expect("the case's names are removed");
    }
    #[test]
    fn an_entry_is_described_by_its_kind_its_mode_its_user_and_its_names() {
        let binary = std::env::current_exe().expect("the test binary");
        let root = binary.parent().expect("the test binary's directory");
        let case = Scratch::new(root, "setup-described").expect("a new scratch directory");
        let described = |path: &std::path::Path| stated(fs::symlink_metadata(path));
        let at = |name| case.path().join(name);
        let (dir, file, second, link, absent) = (
            at("dir"),
            at("file"),
            at("second"),
            at("link"),
            at("absent"),
        );
        DirBuilder::new()
            .mode(0o750)
            .create(&dir)
            .expect("a directory");
        fs::set_permissions(&dir, Permissions::from_mode(0o750)).expect("a mode");
        fs::write(&file, "x").expect("a file");
        let uid = stores::run_user().expect("the run's user");
        let held = fs::read_to_string("/proc/self/status").unwrap_or_default();
        let held = held.lines().find_map(|line| line.strip_prefix("Groups:"));
        let mut held = held.unwrap_or_default().split_whitespace();
        if let Some(group) = held.find_map(|id| id.parse().ok().filter(|id| *id != uid)) {
            std::os::unix::fs::chown(&file, None, Some(group)).expect("a group of the process");
            let found = fs::symlink_metadata(&file).expect("the file");
            assert_ne!(found.gid(), found.uid(), "the file's group is not its user");
        }
        fs::set_permissions(&file, Permissions::from_mode(0o640)).expect("a mode");
        fs::hard_link(&file, &second).expect("a second name");
        symlink(&file, &link).expect("a link");
        assert_eq!(
            described(&dir),
            format!("a directory, mode 0750, user {uid}")
        );
        fs::set_permissions(&dir, Permissions::from_mode(0o1750)).expect("a mode");
        assert_eq!(
            described(&dir),
            format!("a directory, mode 1750, user {uid}"),
            "the bits above the nine of the three classes"
        );
        assert_eq!(
            described(&file),
            format!("a file, mode 0640, user {uid}, 2 names")
        );
        assert_eq!(described(&link), "a link");
        let missing = fs::symlink_metadata(&absent).expect_err("an absent name");
        assert_eq!(described(&absent), missing.to_string());
        case.remove(&[file, second, link], &[dir, case.path().to_path_buf()])
            .expect("the case's names are removed");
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

    #[test]
    fn restoring_refuses_where_it_cannot_tell_and_reads_beside_the_opened_directory() {
        let binary = std::env::current_exe().expect("the test binary");
        let root = binary.parent().expect("the test binary's directory");
        let case = Scratch::new(root, "setup-restoring").expect("a new scratch directory");
        let file = case.path().join("file");
        fs::write(&file, "x").expect("a regular file");
        let mark = file.join("restoring");
        let read = fs::symlink_metadata(&mark).expect_err("a parent that is a regular file");
        let text = format!("stores: {}: {read}", mark.display());
        let refused = restoring(&file.join("data")).map(|refusal| refusal.to_string());
        assert_eq!(refused, Some(text), "a read that cannot tell");
        let tod = case.path().join("var").join("tod");
        let records = tod.join("data").join("records");
        fs::create_dir_all(&records).expect("a store directory");
        let mark = tod.join("restoring");
        fs::write(&mark, "").expect("the mark");
        let beside = records.join("..");
        let at = beside.join("..").join("restoring");
        let text = format!("stores: {}: the mark of a root under restore", at.display());
        let refused = restoring(&beside).map(|refusal| refusal.to_string());
        assert_eq!(
            refused,
            Some(text),
            "beside the directory that `data/records/..` opens"
        );
        assert_eq!(
            restoring(&records),
            None,
            "beside data/records, which holds no mark"
        );
        let (var, data) = (case.path().join("var"), tod.join("data"));
        case.remove(
            &[file, mark],
            &[records, data, tod, var, case.path().to_path_buf()],
        )
        .expect("the case's names are removed");
    }
}
