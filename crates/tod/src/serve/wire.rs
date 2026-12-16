use std::collections::BTreeSet;
use std::net::IpAddr;
use std::path::Path;
use std::sync::Arc;

use tod_core::ports::clock::Clock;
use tod_core::ports::compute::InMemoryCompute;
use tod_core::ports::entropy::Entropy;
use tod_core::ports::model_access::InMemoryModelAccess;
use tod_core::ports::record_store::{Record, RecordStore};
use tod_core::ports::runner::InMemoryRunner;
use tod_core::ports::sandbox::InMemorySandbox;
use tod_core::ports::wiring::Ports;
use tod_core::records::{CompartmentId, Key, ScopeId};
use tod_host_os::{OsClock, OsEntropy};
use tod_kernel::{KernelError, Worker};
use tod_listener_https::{Bound, Gate, Listener};
use tod_store_sqlite::{HostClock, SqliteStore};

use super::args::{self, Args};
use super::health::{HealthFile, Reason, Status};
use super::layout::Layout;
use super::peer;
use super::run::LIMITS;
use super::setup::{self, Opened};
use super::{Stops, Tls};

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

pub fn wire(
    args: &Args,
    root: &Path,
    store_clock: &HostClock,
    stops: &Stops,
    tls: &Tls,
) -> Option<Wired> {
    if !args::admitted(args.mode, args.destination) {
        return None;
    }
    let layout = Layout::new(&std::path::absolute(root).ok()?);
    let clock = Arc::new(OsClock::system());
    layout.make().ok()?;
    let mut health = HealthFile::new(&layout, args.region.clone(), clock.clone(), stops.clone());
    health.write(Status::Starting).ok()?;
    let opened = open(&layout, store_clock, &clock, stops).and_then(|(opened, entropy)| {
        let listener = Listener::new(&tls.key_pem, &tls.chain_pem, Gate::unwired())
            .and_then(|listener| listener.bind(IpAddr::V4(args.bind), args.port))
            .map_err(|_| Reason::Listener)?;
        Ok((opened, entropy, listener))
    });
    match opened {
        Ok((opened, entropy, listener)) => Some(Wired {
            layout,
            health,
            opened,
            fixed: Fixed::default(),
            clock,
            entropy,
            listener,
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
    if opened.blobs.root_fault().is_some() {
        return Err(Reason::Stores);
    }
    registered(&opened.records)?;
    Ok((opened, entropy))
}

fn registered(records: &SqliteStore) -> Result<(), Reason> {
    let found = |key: &Key| match records.get(key) {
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
        && cursor.compartment == compartment
        && scope.compartment == compartment
        && scope.authority.can_read(compartment);
    placed.then_some(()).ok_or(Reason::Stores)
}

/// The service's worker over `ports`, with the fixed runner, the source `intake` and the run limits.
///
/// # Errors
///
/// The error of `Worker::new`.
pub fn worker(ports: &Ports, fixed: &Fixed) -> Result<Worker, KernelError> {
    Worker::new(
        ports.clone(),
        fixed.runner.clone(),
        vec![setup::source()],
        LIMITS,
    )
}
