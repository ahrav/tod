use std::path::Path;
use std::sync::Arc;
#[cfg(feature = "listener-https")]
use std::{collections::BTreeSet, fmt::Display, io::Write, net::IpAddr, net::SocketAddrV4};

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
use tod_reference_reader::{Fault, Kind, Reader};
#[cfg(feature = "listener-https")]
use tod_store_sqlite::HostClock;

use super::peer;
use super::setup::Opened;
#[cfg(feature = "listener-https")]
use super::{
    Reads, References, Stops,
    args::Args,
    health::{HealthFile, Reason, Refusal, Status, refused},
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

/// `wire` attempts to write `tod serve: <refusal>` to stderr.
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
    let layout = match Layout::new(root) {
        Ok(layout) => layout,
        Err(error) => return said(root.display(), error),
    };
    let clock = Arc::new(OsClock::system());
    if let Err((dir, error)) = layout.made() {
        return said(dir.display(), setup::unmade(dir, &error));
    }
    let lock = match stores::lock(layout.tod()) {
        Ok(lock) => lock,
        Err(Unlocked::Held) => {
            let _ = writeln!(
                std::io::stderr(),
                "tod serve: another process holds the root"
            );
            return None;
        }
        Err(Unlocked::Failed(kind)) => return said(layout.tod().display(), kind),
    };
    let mut health = HealthFile::new(&layout, args.region().clone(), clock.clone(), stops.clone());
    if let Err(error) = health.write(Status::Starting) {
        return said(layout.health().display(), error);
    }
    let region = args.region().as_str().to_owned();
    let home = layout.client().to_path_buf();
    let reader = Reader::new(reads.client, region, home, reads.deadline, reads.wait);
    let started =
        open(&layout, store_clock, &clock, stops, fns).and_then(|(opened, entropy, producer)| {
            let client = layout.client().display();
            layout
                .make_client()
                .map_err(refused(Reason::Listener, client))?;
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
        Err(refusal) => {
            let _ = health.write(Status::Unhealthy(refusal.reason()));
            let _ = writeln!(std::io::stderr(), "tod serve: {refusal}");
            None
        }
    }
}

#[cfg(feature = "listener-https")]
fn said(entry: impl Display, found: impl Display) -> Option<Wired> {
    let _ = writeln!(std::io::stderr(), "tod serve: root: {entry}: {found}");
    None
}

/// `bound` reads the key, the chain and the trust anchor in that order, and binds a listener over them.
#[cfg(feature = "listener-https")]
fn bound(args: &Args, reader: &Reader, references: &References) -> Result<Bound, Refusal> {
    let absent = |name| Refusal::new(Reason::Listener, name, "absent");
    let key = references.key.as_ref().ok_or_else(|| absent(KEY))?;
    let chain = references.chain.as_ref().ok_or_else(|| absent(CHAIN))?;
    let read = |reference, kind, reason, name| {
        let fault = |fault: Fault| Refusal::new(reason, name, fault.word());
        reader.read(reference, kind).map_err(fault)
    };
    let key = read(key, Kind::Sealed, Reason::Listener, KEY)?;
    let chain = read(chain, Kind::Plain, Reason::Listener, CHAIN)?;
    let gate = match &references.anchor {
        None => Gate::unwired(),
        Some(anchor) => {
            let bundle = read(anchor, Kind::Plain, Reason::Gate, "the anchor reference")?;
            let refused =
                |error| Refusal::new(Reason::Gate, "the trust anchor", format!("{error:?}"));
            Gate::anchored(&bundle).map_err(refused)?
        }
    };
    let address = SocketAddrV4::new(args.bind(), args.port());
    let refusal = |error| match error {
        ListenerError::Anchor => Refusal::new(Reason::Gate, address, format!("{error:?}")),
        _ => Refusal::new(Reason::Listener, address, format!("{error:?}")),
    };
    Listener::new(&key, &chain, gate)
        .and_then(|unbound| unbound.bind(IpAddr::V4(args.bind()), args.port()))
        .map_err(refusal)
}

#[cfg(feature = "listener-https")]
const KEY: &str = "the key reference";
#[cfg(feature = "listener-https")]
const CHAIN: &str = "the chain reference";

#[cfg(feature = "listener-https")]
fn open(
    layout: &Layout,
    store_clock: &HostClock,
    clock: &Arc<OsClock>,
    stops: &Stops,
    fns: HostFns,
) -> Result<(Opened, Arc<OsEntropy>, IntakeSpool), Refusal> {
    let device = tod_host_os::RANDOM_DEVICE;
    let entropy = Arc::new(OsEntropy::system().map_err(refused(Reason::Stores, device))?);
    let ids: (&dyn Clock, &dyn Entropy) = (&**clock, &*entropy);
    let opened = setup::set_up_named(layout, store_clock, &BTreeSet::new(), ids, stops, fns)?;
    let spool = layout.data().join(SPOOL);
    let producer_directory =
        std::fs::File::open(&spool).map_err(refused(Reason::Spool, spool.display()))?;
    producer_directory
        .try_lock_shared()
        .map_err(refused(Reason::Spool, spool.display()))?;
    drop(producer_directory);
    let producer = IntakeSpool::open(&spool).map_err(refused(Reason::Spool, spool.display()))?;
    registered_in(layout.data(), &opened, &BTreeSet::new())?;
    Ok((opened, entropy, producer))
}

const SOURCES: PageLimit = PageLimit::new(2).expect("2 lies inside the page bound");

pub fn judged(data: &Path, lease: crate::stores::Lock) -> Result<Opened, super::health::Refusal> {
    use super::health::{Reason, Refusal};
    let stores = |data: &Path| {
        let data = data.display().to_string();
        move |error: std::io::Error| Refusal::new(Reason::Stores, data, error)
    };
    let data = crate::stores::resolve(data).map_err(stores(data))?;
    let uid = crate::stores::run_user().map_err(stores(&data))?;
    let clock: tod_store_sqlite::HostClock = Arc::new(tod_store_sqlite::system_clock);
    let fns = super::host::HostFns::system();
    let opened = super::setup::judge(&data, uid, &clock, lease, fns)?;
    registered_in(&data, &opened, &Publish::new())?;
    Ok(opened)
}

type Publish = std::collections::BTreeSet<tod_core::records::DestinationId>;
type Registered = Result<CompartmentId, super::health::Reason>;

pub(crate) fn registered(opened: &Opened, publish: &Publish) -> Registered {
    let data = Path::new(super::layout::DATA);
    registered_in(data, opened, publish).map_err(|refusal| refusal.reason())
}

fn registered_in(
    data: &Path,
    opened: &Opened,
    publish: &Publish,
) -> Result<CompartmentId, super::health::Refusal> {
    use super::health::{Reason, Refusal};
    use super::setup;
    use crate::stores::{BLOBS, RECORDS};
    let at = |part| data.join(part);
    let sources = opened
        .records
        .records_with(&IndexEntry::Source, None, SOURCES);
    if !sources.is_ok_and(|sources| sources.len() == 1) {
        let found = "the store holds another count of source cursors than one";
        return Err(Refusal::new(Reason::Stores, at(RECORDS).display(), found));
    }
    let (cursor, scope) = setup::intake_root(&*opened.records).ok_or_else(|| {
        let found = "the cursor of intake or its scope does not read as a root scope";
        Refusal::new(Reason::Stores, at(RECORDS).display(), found)
    })?;
    let compartment = CompartmentId::of(scope.id);
    let placed = cursor.compartment == compartment
        && scope.compartment == compartment
        && scope.authority.can_read(compartment)
        && scope.authority.publish_set().eq(publish.iter());
    if !placed {
        let found = "the registration names another compartment, grant or publish set";
        return Err(Refusal::new(Reason::Stores, at(RECORDS).display(), found));
    }
    let found = match opened.blobs.get(compartment, &ContentHash::of(&[])) {
        Ok(Some(bytes)) if bytes.is_empty() => None,
        Ok(Some(bytes)) => Some(format!("{} bytes", bytes.len())),
        Ok(None) => Some("absent".to_owned()),
        Err(error) => Some(error.to_string()),
    };
    if let Some(found) = found {
        let found = format!("the blob of no bytes does not read back: {found}");
        return Err(Refusal::new(Reason::Stores, at(BLOBS).display(), found));
    }
    let spool = at(super::layout::SPOOL);
    let last = opened.spool.last(&setup::source());
    let last = last.map_err(super::health::refused(Reason::Spool, spool.display()))?;
    if cursor.position > last {
        let (stored, last) = (cursor.position.get(), last.get());
        let found = format!("the stored cursor {stored} stands past the last position {last}");
        return Err(Refusal::new(Reason::Spool, spool.display(), found));
    }
    Ok(compartment)
}
