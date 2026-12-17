use std::sync::Arc;
#[cfg(all(feature = "listener-https", feature = "reference-reader"))]
use std::{collections::BTreeSet, net::IpAddr, path::Path};

use tod_core::ports::clock::Clock;
use tod_core::ports::compute::InMemoryCompute;
use tod_core::ports::entropy::Entropy;
use tod_core::ports::model_access::InMemoryModelAccess;
use tod_core::ports::runner::InMemoryRunner;
use tod_core::ports::sandbox::InMemorySandbox;
use tod_core::ports::wiring::Ports;
#[cfg(all(feature = "listener-https", feature = "reference-reader"))]
use tod_core::{
    ports::blob_store::BlobStore,
    ports::record_store::{IndexEntry, PageLimit, Record, RecordStore},
    records::{CompartmentId, ContentHash, Key, ScopeId},
};
#[cfg(all(feature = "listener-https", feature = "reference-reader"))]
use tod_host_os::{OsClock, OsEntropy};
#[cfg(all(feature = "listener-https", feature = "reference-reader"))]
use tod_listener_https::{Bound, Gate, Listener};
#[cfg(all(feature = "listener-https", feature = "reference-reader"))]
use tod_reference_reader::{Kind, Reader};
#[cfg(all(feature = "listener-https", feature = "reference-reader"))]
use tod_store_sqlite::HostClock;

use super::peer;
use super::setup::Opened;
#[cfg(all(feature = "listener-https", feature = "reference-reader"))]
use super::{
    Reads, References, Stops,
    args::Args,
    health::{HealthFile, Reason, Status},
    layout::{Layout, SPOOL},
    setup,
};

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

#[cfg(all(feature = "listener-https", feature = "reference-reader"))]
pub struct Wired {
    pub layout: Layout,
    pub health: HealthFile,
    pub opened: Opened,
    pub fixed: Fixed,
    pub clock: Arc<OsClock>,
    pub entropy: Arc<OsEntropy>,
    pub reader: Reader,
    pub listener: Bound,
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

#[cfg(all(feature = "listener-https", feature = "reference-reader"))]
pub fn wire(
    args: &Args,
    root: &Path,
    store_clock: &HostClock,
    stops: &Stops,
    reads: Reads,
) -> Option<Wired> {
    let root = if root.as_os_str().is_empty() {
        Path::new(".")
    } else {
        root
    };
    let layout = Layout::new(root).ok()?;
    let clock = Arc::new(OsClock::system());
    layout.make().ok()?;
    let mut health = HealthFile::new(&layout, args.region().clone(), clock.clone(), stops.clone());
    health.write(Status::Starting).ok()?;
    let region = args.region().as_str().to_owned();
    let home = layout.client().to_path_buf();
    let reader = Reader::new(reads.client, region, home, reads.deadline, reads.wait);
    let started = open(&layout, store_clock, &clock, stops).and_then(|(opened, entropy)| {
        let listener = listen(args, &reader, &reads.references)?;
        Ok((opened, entropy, listener))
    });
    match started {
        Ok((opened, entropy, listener)) => Some(Wired {
            layout,
            health,
            opened,
            fixed: Fixed::default(),
            clock,
            entropy,
            reader,
            listener,
        }),
        Err(reason) => {
            let _ = health.write(Status::Unhealthy(reason));
            None
        }
    }
}

/// `listen` reads the key, the chain and the trust anchor in that order, and binds a listener over them.
#[cfg(all(feature = "listener-https", feature = "reference-reader"))]
fn listen(args: &Args, reader: &Reader, references: &References) -> Result<Bound, Reason> {
    let read = |reference: Option<&String>, kind| {
        let read = reference.map(|reference| reader.read(reference, kind));
        read.and_then(Result::ok).ok_or(Reason::Listener)
    };
    let key = read(references.key.as_ref(), Kind::Sealed)?;
    let chain = read(references.chain.as_ref(), Kind::Plain)?;
    let gate = match &references.anchor {
        None => Gate::unwired(),
        Some(anchor) => {
            let bundle = reader.read(anchor, Kind::Plain).map_err(|_| Reason::Gate)?;
            Gate::anchored(&bundle).map_err(|_| Reason::Gate)?
        }
    };
    Listener::new(&key, &chain, gate)
        .and_then(|unbound| unbound.bind(IpAddr::V4(args.bind()), args.port()))
        .map_err(|_| Reason::Listener)
}

#[cfg(all(feature = "listener-https", feature = "reference-reader"))]
fn open(
    layout: &Layout,
    store_clock: &HostClock,
    clock: &Arc<OsClock>,
    stops: &Stops,
) -> Result<(Opened, Arc<OsEntropy>), Reason> {
    let entropy = Arc::new(OsEntropy::system().map_err(|_| Reason::Stores)?);
    let ids: (&dyn Clock, &dyn Entropy) = (&**clock, &*entropy);
    let opened = setup::set_up(layout, store_clock, &BTreeSet::new(), ids, stops)?;
    let producer_directory =
        std::fs::File::open(layout.data().join(SPOOL)).map_err(|_| Reason::Spool)?;
    producer_directory
        .try_lock_shared()
        .map_err(|_| Reason::Spool)?;
    drop(producer_directory);
    registered(&opened)?;
    Ok((opened, entropy))
}

#[cfg(all(feature = "listener-https", feature = "reference-reader"))]
const SOURCES: PageLimit = PageLimit::new(2).expect("2 lies inside the page bound");

#[cfg(all(feature = "listener-https", feature = "reference-reader"))]
fn registered(opened: &Opened) -> Result<(), Reason> {
    let sources = opened
        .records
        .records_with(&IndexEntry::Source, None, SOURCES);
    if !sources.is_ok_and(|sources| sources.len() == 1) {
        return Err(Reason::Stores);
    }
    let found = |key: &Key| match opened.records.get(key) {
        Ok(Some(row)) => Ok(row.into_record()),
        _ => Err(Reason::Stores),
    };
    let Record::SourceCursor(cursor) = found(&Key::SourceCursor(setup::source()))? else {
        return Err(Reason::Stores);
    };
    let Record::Scope(scope) = found(&Key::Scope(cursor.scope))? else {
        return Err(Reason::Stores);
    };
    let compartment = CompartmentId::of(scope.id);
    let placed = scope.id != ScopeId::STORE
        && scope.is_well_formed()
        && scope.parent.is_none()
        && cursor.compartment == compartment
        && scope.compartment == compartment
        && scope.authority.can_read(compartment)
        && scope.authority.publish_set().next().is_none();
    let empty = opened.blobs.get(compartment, &ContentHash::of(&[]));
    let stored = matches!(empty, Ok(Some(ref bytes)) if bytes.is_empty());
    (placed && stored).then_some(()).ok_or(Reason::Stores)
}
