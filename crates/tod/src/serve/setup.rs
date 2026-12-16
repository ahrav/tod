use std::collections::BTreeSet;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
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
use crate::stores::{self, Stores};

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
    if !stores::stands(&layout.data).map_err(|_| Reason::Stores)? {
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
    let staging = layout.tod.join(format!("setup-{:032x}", ids.1.next_u128()));
    DirBuilder::new()
        .mode(0o700)
        .create(&staging)
        .map_err(|_| Reason::Stores)?;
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
    fs::rename(&staging, &layout.data).map_err(|_| Reason::Stores)?;
    stops(Stop::Renamed);
    Ok(())
}

fn make_sink(staging: &Path) -> io::Result<()> {
    let sink = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(staging.join(SINK))?;
    sink.sync_all()?;
    File::open(staging)?.sync_all()
}

fn register(
    made: &Stores,
    publish: &BTreeSet<DestinationId>,
    (clock, entropy): (&dyn Clock, &dyn Entropy),
    stops: &Stops,
) -> Result<(), Reason> {
    let now = made.records.now().map_err(|_| Reason::Stores)?;
    let scope = ScopeId::mint(clock.now(), entropy.next_u128()).ok_or(Reason::Stores)?;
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
    File::open(&layout.tod)
        .and_then(|dir| dir.sync_all())
        .map_err(|_| Reason::Stores)?;
    let data = &layout.data;
    let opened = stores::open_on(data, store_clock.clone()).map_err(|_| Reason::Stores)?;
    let spool = IntakeSpool::open(&data.join(SPOOL)).map_err(|_| Reason::Spool)?;
    let sink = FileDestination::open(&data.join(SINK)).map_err(|_| Reason::Sink)?;
    Ok(Opened {
        records: Arc::new(opened.records),
        blobs: Arc::new(opened.blobs),
        spool: Arc::new(spool),
        sink: Arc::new(sink),
    })
}
