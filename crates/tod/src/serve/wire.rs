use std::collections::BTreeSet;
use std::io::Write;
use std::path::Path;
use std::sync::Arc;

use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::clock::Clock;
use tod_core::ports::compute::InMemoryCompute;
use tod_core::ports::entropy::Entropy;
use tod_core::ports::model_access::InMemoryModelAccess;
use tod_core::ports::record_store::{IndexEntry, PageLimit, Record, RecordStore};
use tod_core::ports::runner::InMemoryRunner;
use tod_core::ports::sandbox::InMemorySandbox;
use tod_core::ports::wiring::Ports;
use tod_core::records::{CompartmentId, ContentHash, Key, ScopeId};
use tod_host_os::{OsClock, OsEntropy};
use tod_store_sqlite::HostClock;

use super::Stops;
use super::args::Args;
use super::health::{HealthFile, Reason, Status};
use super::layout::{Layout, SPOOL};
use super::peer;
use super::setup::{self, Opened};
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

pub struct Wired {
    pub layout: Layout,
    pub health: HealthFile,
    pub opened: Opened,
    pub fixed: Fixed,
    pub clock: Arc<OsClock>,
    pub entropy: Arc<OsEntropy>,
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

pub fn wire(args: &Args, root: &Path, store_clock: &HostClock, stops: &Stops) -> Option<Wired> {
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
    match open(&layout, store_clock, &clock, stops) {
        Ok((opened, entropy)) => Some(Wired {
            layout,
            health,
            opened,
            fixed: Fixed::default(),
            clock,
            entropy,
            lock,
        }),
        Err(reason) => {
            let _ = health.write(Status::Unhealthy(reason));
            None
        }
    }
}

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

const SOURCES: PageLimit = PageLimit::new(2).expect("2 lies inside the page bound");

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
