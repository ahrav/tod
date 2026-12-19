use std::sync::Arc;
#[cfg(feature = "listener-https")]
use std::{collections::BTreeSet, io::Write, net::IpAddr, path::Path};

use tod_core::ports::clock::Clock;
use tod_core::ports::compute::InMemoryCompute;
use tod_core::ports::entropy::Entropy;
use tod_core::ports::model_access::InMemoryModelAccess;
use tod_core::ports::runner::InMemoryRunner;
use tod_core::ports::sandbox::InMemorySandbox;
use tod_core::ports::wiring::Ports;
use tod_core::{
    ports::blob_store::BlobStore,
    ports::record_store::{IndexEntry, PageLimit, RecordStore},
    records::{CompartmentId, ContentHash},
};
#[cfg(feature = "listener-https")]
use tod_host_os::{OsClock, OsEntropy};
#[cfg(feature = "listener-https")]
use tod_intake_spool::IntakeSpool;
#[cfg(feature = "listener-https")]
use tod_listener_https::{Bound, Gate, Listener, ListenerError};
#[cfg(feature = "listener-https")]
use tod_reference_reader::{Kind, Reader};
#[cfg(feature = "listener-https")]
use tod_store_sqlite::HostClock;

use super::peer;
use super::setup::Opened;
#[cfg(feature = "listener-https")]
use super::{
    Reads, References, Stops,
    args::Args,
    health::{HealthFile, Reason, Status},
    host::HostFns,
    layout::{Layout, SPOOL},
    setup,
};
#[cfg(feature = "listener-https")]
use crate::stores::{self, Lock, Unlocked};

pub struct Fixed {
    pub runner: Arc<InMemoryRunner>,
    pub model_access: Arc<InMemoryModelAccess>,
    pub sandbox: Arc<InMemorySandbox>,
    pub compute: Arc<InMemoryCompute>,
}

impl Default for Fixed {
    fn default() -> Self {
        let compute = Arc::new(InMemoryCompute::default());
        Self {
            runner: Arc::new(peer::runner()),
            model_access: Arc::new(InMemoryModelAccess::default()),
            sandbox: Arc::new(InMemorySandbox::new(compute.clone())),
            compute,
        }
    }
}

#[cfg(feature = "listener-https")]
pub struct Wired {
    pub layout: Layout,
    pub health: HealthFile,
    /// The listener's workers share `producer` for intake appends. Field order releases the service's `producer`
    /// reference while `Opened::lease` holds the data directory.
    pub producer: Arc<IntakeSpool>,
    pub opened: Opened,
    pub fixed: Fixed,
    pub clock: Arc<OsClock>,
    pub entropy: Arc<OsEntropy>,
    pub reader: Reader,
    pub listener: Bound,
    /// The service locks `var/tod` before its first health-file write. Keeping `lock` last holds that lock
    /// while `Wired` drops the opened handles and their lease.
    pub lock: Lock,
}

#[must_use]
pub fn service_ports(
    opened: &Opened,
    fixed: &Fixed,
    clock: Arc<dyn Clock>,
    entropy: Arc<dyn Entropy>,
) -> Ports {
    Ports {
        record_store: opened.records.clone(),
        blob_store: opened.blobs.clone(),
        clock,
        entropy,
        intake: opened.spool.clone(),
        destination: opened.sink.clone(),
        sandbox: fixed.sandbox.clone(),
        compute: fixed.compute.clone(),
        model_access: fixed.model_access.clone(),
    }
}

#[cfg(feature = "listener-https")]
pub fn wire(
    args: &Args,
    root: &Path,
    store_clock: &HostClock,
    stops: &Stops,
    reads: Reads,
    fns: HostFns,
) -> Option<Wired> {
    let root = if root.as_os_str().is_empty() {
        Path::new(".")
    } else {
        root
    };
    let layout = Layout::new(root).ok()?;
    let clock = Arc::new(OsClock::system());
    layout.make().ok()?;
    let lock = match stores::lock(layout.tod()) {
        Ok(lock) => lock,
        Err(Unlocked::Held) => {
            let _ = writeln!(
                std::io::stderr(),
                "tod serve: another process holds the root"
            );
            return None;
        }
        Err(Unlocked::Failed(_)) => return None,
    };
    let mut health = HealthFile::new(&layout, args.region().clone(), clock.clone(), stops.clone());
    health.write(Status::Starting).ok()?;
    let region = args.region().as_str().to_owned();
    let home = layout.client().to_path_buf();
    let reader = Reader::new(reads.client, region, home, reads.deadline, reads.wait);
    let started =
        open(&layout, store_clock, &clock, stops, fns).and_then(|(opened, entropy, producer)| {
            layout.make_client().map_err(|_| Reason::Listener)?;
            let listener = bound(args, &reader, &reads.references)?;
            Ok((opened, entropy, listener, producer))
        });
    match started {
        Ok((opened, entropy, listener, producer)) => Some(Wired {
            layout,
            health,
            producer: Arc::new(producer),
            opened,
            fixed: Fixed::default(),
            clock,
            entropy,
            reader,
            listener,
            lock,
        }),
        Err(reason) => {
            let _ = health.write(Status::Unhealthy(reason));
            None
        }
    }
}

/// `bound` reads the key, the chain and the trust anchor in that order, and binds a listener over them.
#[cfg(feature = "listener-https")]
fn bound(args: &Args, reader: &Reader, references: &References) -> Result<Bound, Reason> {
    let (Some(key), Some(chain)) = (&references.key, &references.chain) else {
        return Err(Reason::Listener);
    };
    let key = reader
        .read(key, Kind::Sealed)
        .map_err(|_| Reason::Listener)?;
    let chain = reader
        .read(chain, Kind::Plain)
        .map_err(|_| Reason::Listener)?;
    let gate = match &references.anchor {
        None => Gate::unwired(),
        Some(anchor) => {
            let bundle = reader.read(anchor, Kind::Plain).map_err(|_| Reason::Gate)?;
            Gate::anchored(&bundle).map_err(|_| Reason::Gate)?
        }
    };
    let reason = |error| match error {
        ListenerError::Anchor => Reason::Gate,
        _ => Reason::Listener,
    };
    Listener::new(&key, &chain, gate)
        .and_then(|unbound| unbound.bind(IpAddr::V4(args.bind()), args.port()))
        .map_err(reason)
}

#[cfg(feature = "listener-https")]
fn open(
    layout: &Layout,
    store_clock: &HostClock,
    clock: &Arc<OsClock>,
    stops: &Stops,
    fns: HostFns,
) -> Result<(Opened, Arc<OsEntropy>, IntakeSpool), Reason> {
    let entropy = Arc::new(OsEntropy::system().map_err(|_| Reason::Stores)?);
    let ids: (&dyn Clock, &dyn Entropy) = (&**clock, &*entropy);
    let opened = setup::set_up(layout, store_clock, &BTreeSet::new(), ids, stops, fns)?;
    let producer_directory =
        std::fs::File::open(layout.data().join(SPOOL)).map_err(|_| Reason::Spool)?;
    producer_directory
        .try_lock_shared()
        .map_err(|_| Reason::Spool)?;
    drop(producer_directory);
    let producer = IntakeSpool::open(&layout.data().join(SPOOL)).map_err(|_| Reason::Spool)?;
    registered(&opened, &BTreeSet::new())?;
    Ok((opened, entropy, producer))
}

const SOURCES: PageLimit = PageLimit::new(2).expect("2 lies inside the page bound");

type Publish = std::collections::BTreeSet<tod_core::records::DestinationId>;
type Registered = Result<CompartmentId, super::health::Reason>;

pub(crate) fn registered(opened: &Opened, publish: &Publish) -> Registered {
    use super::{health::Reason, setup};
    let sources = opened
        .records
        .records_with(&IndexEntry::Source, None, SOURCES);
    if !sources.is_ok_and(|sources| sources.len() == 1) {
        return Err(Reason::Stores);
    }
    let (cursor, scope) = setup::intake_root(&*opened.records).ok_or(Reason::Stores)?;
    let compartment = CompartmentId::of(scope.id);
    let placed = cursor.compartment == compartment
        && scope.compartment == compartment
        && scope.authority.can_read(compartment)
        && scope.authority.publish_set().eq(publish.iter());
    let empty = opened.blobs.get(compartment, &ContentHash::of(&[]));
    let stored = matches!(empty, Ok(Some(ref bytes)) if bytes.is_empty());
    (placed && stored)
        .then_some(compartment)
        .ok_or(Reason::Stores)?;
    let last = opened.spool.last(&setup::source());
    let last = last.map_err(|_| Reason::Spool)?;
    (cursor.position <= last)
        .then_some(compartment)
        .ok_or(Reason::Spool)
}
