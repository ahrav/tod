use std::path::Path;
use std::sync::Arc;
#[cfg(feature = "listener-https")]
use std::{
    collections::BTreeSet,
    fmt::Display,
    net::{IpAddr, Ipv4Addr, SocketAddrV4},
};

use tod_core::ports::clock::Clock;
use tod_core::ports::compute::InMemoryCompute;
use tod_core::ports::entropy::Entropy;
use tod_core::ports::intake::{COMMIT_BOUND, Intake};
use tod_core::ports::model_access::InMemoryModelAccess;
#[cfg(feature = "listener-https")]
use tod_core::ports::record_store::{Record, RecordKind};
use tod_core::ports::runner::InMemoryRunner;
use tod_core::ports::sandbox::InMemorySandbox;
use tod_core::ports::wiring::Ports;
use tod_core::records::{Authority, DeliveryId, Position, SourceCursor, SourceId};
#[cfg(feature = "listener-https")]
use tod_core::records::{Cost, Key, WaitState};
use tod_core::{
    ports::blob_store::BlobStore,
    ports::record_store::RecordStore,
    records::{CompartmentId, ContentHash},
};
#[cfg(feature = "listener-https")]
use tod_destination_file::FileDestination;
#[cfg(feature = "listener-https")]
use tod_host_os::{OsClock, OsEntropy};
#[cfg(feature = "listener-https")]
use tod_intake_spool::IntakeSpool;
#[cfg(feature = "listener-https")]
use tod_listener_https::{Bound, Gate, Listener, ListenerError};
#[cfg(feature = "listener-https")]
use tod_reference_reader::{Fault, Kind, Reader};
#[cfg(feature = "listener-https")]
use tod_store_sqlite::{HostClock, SqliteStore};

use super::peer;
use super::projects;
use super::run::POSITIONS;
use super::setup::{Handles, Opened};
#[cfg(feature = "listener-https")]
use super::{
    Reads, References, Stops,
    agent::Made,
    args::Args,
    health::{HealthFile, Reason, Refusal, Status, refused, refused_at},
    host::HostFns,
    layout::{Layout, SPOOL},
    setup,
};
#[cfg(all(feature = "listener-https", feature = "agent"))]
use super::{agent::Pick, agent::UnitDirectory, launch::Launcher, layout::SANDBOX};
#[cfg(feature = "listener-https")]
use crate::connections::{INTAKE, TRACKER, store_admitted};
#[cfg(feature = "listener-https")]
use crate::stores::{self, Lock, Unlocked};
use crate::triage::route::Source;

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
    /// The listener's workers and `hand_over` share `producer` for their appends. Field order releases the service's
    /// `producer` reference while `Opened::lease` holds the data directory.
    pub producer: Arc<IntakeSpool>,
    /// `Made::runner` holds clones of `Opened::records` and `Opened::blobs`, so `agent` precedes `opened` to release them
    /// while `Opened::lease` holds the data directory. `fixed` precedes `opened` too, since the runner of `peer::by_rule`
    /// holds the same clones.
    pub agent: Option<Made>,
    pub fixed: Fixed,
    pub opened: Opened,
    pub clock: Arc<OsClock>,
    pub entropy: Arc<OsEntropy>,
    pub reader: Reader,
    pub listener: Bound,
    pub projects: Gated,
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

/// `wire` attempts to write `tod serve: <refusal>` to stderr. It refuses an `args.agent` beside an `args.rule` of another cap,
/// and a cap of 0, ahead of any path.
#[cfg(feature = "listener-https")]
pub fn wire(
    args: &Args,
    root: &Path,
    store_clock: &HostClock,
    stops: &Stops,
    reads: Reads,
    fns: HostFns,
) -> Option<Wired> {
    let agent = args.agent.as_ref().map(|(agent, _)| agent.cap);
    let rule = args.rule.as_ref().map(|(cap, _)| *cap);
    let cap = agent.or(rule);
    let zero = cap == Some(Cost::from_billionths(0));
    let apart = agent.zip(rule).filter(|(agent, rule)| agent != rule);
    let apart = apart.map(|_| "TOD_SPEND_CAP: differs between agent and rule");
    if let Some(found) = apart.or(zero.then_some("TOD_SPEND_CAP: outside its form")) {
        super::said(format!("agent: {found}"));
        return None;
    }
    let root = if root.as_os_str().is_empty() {
        Path::new(".")
    } else {
        root
    };
    let mut layout = match Layout::new(root) {
        Ok(layout) => layout,
        Err(error) if super::layout::unread(&error) => return said("the run's user", error),
        Err(error) => return said(root.display(), error),
    };
    let clock = Arc::new(OsClock::system());
    layout.triage_cap = cap;
    if let Err((dir, error)) = layout.made() {
        let (entry, found) = setup::unmade(dir, &error);
        return said(entry, found);
    }
    let lock = match stores::lock(layout.tod()) {
        Ok(lock) => lock,
        Err(Unlocked::Held) => {
            super::said("another process holds the root");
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
    #[cfg(feature = "agent")]
    let program = reads.client.clone();
    let reader = Reader::new(reads.client, region, home, reads.deadline, reads.wait);
    let door = || {
        let client = layout.client().display();
        layout
            .make_client()
            .map_err(refused(Reason::Listener, client))?;
        let listener = bound(args, &reader, &reads.references)?;
        Ok(listener)
    };
    let mut listener = None;
    let ahead = || {
        if args.rule.is_some() && listener.is_none() {
            listener = Some(door()?);
            #[cfg(feature = "agent")]
            if let Some((agent, _)) = &args.agent {
                agent.preflight(&layout)?;
            }
        }
        Ok(())
    };
    let host = (stops, fns);
    let started = open(args, &layout, store_clock, &clock, host, &mut health, ahead).and_then(
        // When both bindings remain in scope, Rust drops `producer` before `opened`.
        |(opened, entropy, producer, differs)| {
            let listener = listener.map_or_else(door, Ok)?;
            #[cfg(not(feature = "agent"))]
            let made: Option<Result<Made, Refusal>> = None;
            #[cfg(feature = "agent")]
            let made = args.agent.as_ref().map(|(agent, on_launch)| {
                let tod = layout.tod().display();
                let (records, blobs) = (opened.records.clone(), opened.blobs.clone());
                let launcher = Launcher::new(agent, &layout, records, blobs);
                let launcher = launcher.map_err(refused(Reason::Stores, tod))?;
                let on_launch = on_launch.clone();
                let told = |task: tod_core::records::TaskId, found: &dyn std::fmt::Debug| {
                    super::said(format!("task {task}: no session is launched: {found:?}"));
                };
                let launch = move |task| {
                    let launched = launcher.launch(task).inspect_err(|found| told(task, found));
                    Ok(on_launch(launched?))
                };
                let rule = rule_runner(args, &opened).map(|rule| {
                    let records = opened.records.clone();
                    let pick = move |task| {
                        peer::investigates(&*records, task).inspect_err(|found| told(task, found))
                    };
                    (rule, Box::new(pick) as Pick)
                });
                agent
                    .made(launch, rule, program, layout.client(), Arc::new(steady()))
                    .map_err(refused(Reason::Stores, "the process's descriptors"))
            });
            let made = made.transpose()?;
            if made.is_some() {
                projects::compared(&*opened.records, &args.projects)
                    .map_err(|found| at_records(layout.data(), found))?;
            }
            if let Some(found) = differs {
                return Err(at_records(layout.data(), found));
            }
            #[cfg(feature = "agent")]
            let made = match made {
                Some(made) => Some(Made {
                    jobs: Some(Arc::new(agent_dirs(&layout)?)),
                    ..made
                }),
                None => None,
            };
            Ok((opened, entropy, listener, producer, made))
        },
    );
    match started {
        Ok((opened, entropy, (listener, projects), producer, agent)) => Some(Wired {
            layout,
            health,
            producer: Arc::new(producer),
            fixed: fixed(args, &opened),
            opened,
            agent,
            clock,
            entropy,
            reader,
            listener,
            projects,
            lock,
        }),
        Err(refusal) => {
            let _ = health.write(Status::Unhealthy(refusal.reason()));
            super::said(refusal);
            None
        }
    }
}

#[cfg(feature = "listener-https")]
fn rule_runner(args: &Args, opened: &Opened) -> Option<InMemoryRunner> {
    let (_, rule) = args.rule.as_ref()?;
    let stores = (opened.records.clone() as _, opened.blobs.clone() as _);
    let tell = Arc::new(|line| _ = super::said(line));
    Some(peer::by_rule(stores, rule.clone(), tell))
}

#[cfg(feature = "listener-https")]
fn fixed(args: &Args, opened: &Opened) -> Fixed {
    let mut fixed = Fixed::default();
    let alone = args.agent.is_none().then(|| rule_runner(args, opened));
    if let Some(rule) = alone.flatten() {
        fixed.runner = Arc::new(rule);
    }
    fixed
}

#[cfg(all(feature = "listener-https", feature = "agent"))]
fn agent_dirs(layout: &Layout) -> Result<UnitDirectory, Refusal> {
    let unmade = |(dir, error): (std::path::PathBuf, std::io::Error)| {
        let (entry, found) = setup::unmade(&dir, &error);
        Refusal::new(Reason::Stores, entry, found)
    };
    layout.make_agent().map_err(unmade)?;
    let dir = layout.data().join(SANDBOX);
    let made = stores::make_owned_dir(&dir, layout.user());
    made.map_err(|error| unmade((dir.clone(), error)))?;
    UnitDirectory::open(&dir).map_err(refused(Reason::Stores, dir.display()))
}

#[cfg(all(feature = "listener-https", feature = "agent"))]
fn steady() -> OsClock {
    let (at, begun) = (tod_host_os::system_millis(), std::time::Instant::now());
    counted(at.as_millis(), move || begun.elapsed())
}

#[cfg(all(feature = "listener-https", feature = "agent"))]
fn counted(at: u64, elapsed: impl Fn() -> std::time::Duration + Send + Sync + 'static) -> OsClock {
    let read = move || at + elapsed().as_millis() as u64;
    OsClock::new(move || tod_core::records::Timestamp::from_millis(read()))
}

#[cfg(feature = "listener-https")]
fn said(entry: impl Display, found: impl Display) -> Option<Wired> {
    super::said(super::rooted(entry, found));
    None
}

/// `Gated` holds the configured projects in the order of the `words` that `bound` hands to `Gate::for_projects`.
#[derive(Default)]
pub struct Gated(Vec<projects::Project>);

impl Gated {
    pub fn get(&self, place: usize) -> Option<&projects::Project> {
        self.0.get(place)
    }
}

/// `bound` reads the key, the chain and the trust anchor in that order, and binds a listener over them.
#[cfg(feature = "listener-https")]
fn bound(args: &Args, reader: &Reader, references: &References) -> Result<(Bound, Gated), Refusal> {
    let absent = |name| Refusal::new(Reason::Listener, name, "absent");
    let key = references.key.as_ref().ok_or_else(|| absent(KEY))?;
    let chain = references.chain.as_ref().ok_or_else(|| absent(CHAIN))?;
    let read = |reference, kind, reason, name| {
        let fault = |fault: Fault| Refusal::new(reason, name, fault.word());
        reader.read(reference, kind).map_err(fault)
    };
    let key = read(key, Kind::Sealed, Reason::Listener, KEY)?;
    let chain = read(chain, Kind::Plain, Reason::Listener, CHAIN)?;
    let (words, list): (Vec<_>, _) = args.projects.iter().map(|p| (p.word(), p.clone())).unzip();
    let gate = match &references.anchor {
        None => Gate::unwired(),
        Some(anchor) => {
            let bundle = read(anchor, Kind::Plain, Reason::Gate, "the anchor reference")?;
            Gate::for_projects(&bundle, &words).map_err(|error| {
                Refusal::new(Reason::Gate, "the trust anchor", format!("{error:?}"))
            })?
        }
    };
    let asked = SocketAddrV4::new(args.bind(), args.port());
    let host = if gate.wired() {
        args.bind()
    } else {
        Ipv4Addr::LOCALHOST
    };
    let tried = SocketAddrV4::new(host, args.port());
    let failed = |error| {
        let (reason, at) = match error {
            ListenerError::Key => (Reason::Listener, "the key and the chain's leaf".to_owned()),
            ListenerError::Chain => (Reason::Listener, "the certificate chain".to_owned()),
            ListenerError::Anchor => (Reason::Gate, "the trust anchor".to_owned()),
            ListenerError::Bind(_) => (Reason::Listener, tried.to_string()),
            ListenerError::Address | ListenerError::Spawn(_) => {
                (Reason::Listener, asked.to_string())
            }
        };
        Refusal::new(reason, at, format!("{error:?}"))
    };
    Listener::new(&key, &chain, gate)
        .and_then(|unbound| unbound.bind(IpAddr::V4(args.bind()), args.port()))
        .map(|bound| (bound, Gated(list)))
        .map_err(failed)
}

#[cfg(feature = "listener-https")]
const KEY: &str = "the key reference";
#[cfg(feature = "listener-https")]
const CHAIN: &str = "the chain reference";

/// Under `args.rule`, `open` calls `ahead` in front of a fresh root's build. On a standing root it compares the rows with
/// `args` and then calls `ahead`, both in front of the layout step, the sink's repair and the connection rows.
#[cfg(feature = "listener-https")]
fn open(
    args: &Args,
    layout: &Layout,
    store_clock: &HostClock,
    clock: &Arc<OsClock>,
    (stops, fns): (&Stops, HostFns),
    health: &mut HealthFile,
    mut ahead: impl FnMut() -> Result<(), Refusal>,
) -> Result<(Opened, Arc<OsEntropy>, IntakeSpool, Option<String>), Refusal> {
    let device = tod_host_os::RANDOM_DEVICE;
    let entropy = Arc::new(OsEntropy::system().map_err(refused(Reason::Stores, device))?);
    let ids: (&dyn Clock, &dyn Entropy) = (&**clock, &*entropy);
    let none = BTreeSet::new();
    let steps = setup::set_up_held(layout, store_clock, &none, ids, stops, fns, &mut ahead)?;
    let (data, records) = (layout.data(), &steps.stores.records);
    if args.rule.is_some() {
        capped(layout, records)?;
        if args.agent.is_none() {
            waited(records).map_err(|found| at_records(data, found))?;
        }
    }
    let spool = data.join(SPOOL);
    let producer =
        IntakeSpool::open_sole(&spool).map_err(refused(Reason::Spool, spool.display()))?;
    if args.rule.is_none() && records.layout_pending() {
        steps.fold(data)?;
    }
    let scope = registered_in(data, steps.handles(), &BTreeSet::new(), Some(health))?.scope();
    capped(layout, records)?;
    if args.rule.is_some() {
        projects::compared(records, &args.projects).map_err(|found| at_records(data, found))?;
        ahead()?;
        if records.layout_pending() {
            steps.fold(data)?;
        }
    }
    let compared = |_| projects::compared(records, &args.projects).err();
    let differs = args.agent.as_ref().and_then(compared);
    if differs.is_some() {
        let destination = steps.sink(data, |_| Ok(()))?;
        return Ok((steps.opened(destination), entropy, producer, differs));
    }
    let destination = steps.sink(data, FileDestination::repair)?;
    steps.write(data)?;
    store_admitted(records, &steps.stores.blobs, scope, &[INTAKE, TRACKER])
        .map_err(refused(Reason::Connections, data.display()))?;
    Ok((steps.opened(destination), entropy, producer, None))
}

#[cfg(feature = "listener-https")]
fn capped(layout: &Layout, records: &SqliteStore) -> Result<(), Refusal> {
    let (data, triage) = (layout.data(), Source::Triage.id());
    let row = records.get(&Key::SourceCursor(triage.clone()));
    let row = row.map_err(refused_at(Reason::Stores, data, stores::RECORDS))?;
    let stored = setup::root_of(records, &triage).map(|(_, scope)| scope.budget.cap());
    if stored == layout.triage_cap && (row.is_none() || stored.is_some()) {
        return Ok(());
    }
    let found = if row.is_some() {
        let cap = stored.map_or("unread".to_owned(), |cap| cap.billionths().to_string());
        format!("TOD_SPEND_CAP is unset or differs from the stored triage cap, {cap}")
    } else if projects::listed(records).unwrap_or_default().others == [Source::Held.id()] {
        "the root holds intake alone, and a configured service needs a fresh root".to_owned()
    } else {
        COUNT.to_owned()
    };
    Err(at_records(data, found))
}

/// `waited` reads the body of each stored wait, whatever the index cells of its row hold.
#[cfg(feature = "listener-https")]
fn waited(records: &SqliteStore) -> Result<(), String> {
    let rows = records.scan(RecordKind::Wait);
    let rows = rows.map_err(|_| "the open waits did not read".to_owned())?;
    let open = rows.iter().find_map(|row| match row.record() {
        Record::Wait(wait) => (wait.state == WaitState::Open).then_some(wait.task),
        _ => None,
    });
    open.map_or(Ok(()), |task| {
        Err(format!(
            "task {task} holds an open wait, which TOD_TRIAGE=rule does not carry: the root goes on with the agent until that wait has ended"
        ))
    })
}

const COUNT: &str = "the store holds another count of source cursors than one";

pub(super) fn at_records(data: &Path, found: impl std::fmt::Display) -> super::health::Refusal {
    let records = data.join(crate::stores::RECORDS);
    super::health::Refusal::new(super::health::Reason::Stores, records.display(), found)
}

pub fn judged(data: &Path, lease: crate::stores::Lock) -> Result<Opened, super::health::Refusal> {
    judged_where(data, lease, |_| true)
}

pub fn judged_where(
    data: &Path,
    lease: crate::stores::Lock,
    writes: impl FnOnce(Handles<'_>) -> bool,
) -> Result<Opened, super::health::Refusal> {
    use super::health::{Reason, refused};
    let data = crate::stores::resolve(data).map_err(refused(Reason::Stores, data.display()))?;
    let uid = crate::stores::run_user().map_err(refused(Reason::Stores, data.display()))?;
    let clock: tod_store_sqlite::HostClock = Arc::new(tod_store_sqlite::system_clock);
    let fns = super::host::HostFns::system();
    let open_stores = crate::stores::open_held_as_found_on;
    let steps = super::setup::first_steps(&data, uid, &clock, lease, fns, open_stores)?;
    registered_in(&data, steps.handles(), &Publish::new(), None)?;
    let destination = steps.sink(&data, |_| Ok(()))?;
    if writes(steps.handles()) {
        steps.write(&data)?;
    }
    Ok(steps.opened(destination))
}

type Publish = std::collections::BTreeSet<tod_core::records::DestinationId>;
type Registered = Result<CompartmentId, super::health::Reason>;

pub(crate) fn registered(opened: &Opened, publish: &Publish) -> Registered {
    let data = Path::new(super::layout::DATA);
    let handles = Handles {
        records: &opened.records,
        blobs: &opened.blobs,
        spool: &opened.spool,
    };
    registered_in(data, handles, publish, None).map_err(|refusal| refusal.reason())
}

fn registered_in(
    data: &Path,
    opened: Handles<'_>,
    publish: &Publish,
    mut health: Option<&mut super::health::HealthFile>,
) -> Result<CompartmentId, super::health::Refusal> {
    let refused = |found| Err(at_records(data, found));
    let listed = projects::listed(opened.records).unwrap_or_default();
    let paired = listed.others == projects::landed();
    if listed.stored.len() > projects::MOST {
        return refused(projects::CROWDED);
    }
    if paired {
        let (triage, sink) = (Source::Triage.id(), super::setup::sink_alone());
        placed(data, opened, &triage, &sink, paired, health.as_deref_mut())?;
        if !listed.sound {
            return refused(projects::UNSOUND);
        }
        for (cursor, _) in &listed.stored {
            spooled(data, opened, cursor, health.as_deref_mut())?;
        }
    } else if listed.others.len() != 1 || !listed.stored.is_empty() {
        return refused(COUNT);
    }
    placed(data, opened, &Source::Held.id(), publish, paired, health)
}

fn placed(
    data: &Path,
    opened: Handles<'_>,
    source: &SourceId,
    publish: &Publish,
    paired: bool,
    health: Option<&mut super::health::HealthFile>,
) -> Result<CompartmentId, super::health::Refusal> {
    use super::setup;
    let (cursor, scope) = setup::root_of(opened.records, source).ok_or_else(|| {
        let name = source.as_str();
        let found = format!("the cursor of {name} or its scope does not read as a root scope");
        at_records(data, found)
    })?;
    let compartment = CompartmentId::of(scope.id);
    let own = Authority::empty().with_read(compartment);
    let own = publish.iter().cloned().fold(own, Authority::with_publish);
    let placed = cursor.compartment == compartment
        && scope.compartment == compartment
        && scope.authority.can_read(compartment)
        && scope.authority.publish_set().eq(publish.iter())
        && (!paired || scope.authority == own);
    if !placed {
        let found = "the registration names another compartment, grant or publish set";
        return Err(at_records(data, found));
    }
    let found = match opened.blobs.get(compartment, &ContentHash::of(&[])) {
        Ok(Some(bytes)) if bytes.is_empty() => None,
        Ok(Some(bytes)) => Some(format!("{} bytes", bytes.len())),
        Ok(None) => Some("absent".to_owned()),
        Err(error) => Some(error.to_string()),
    };
    if let Some(found) = found {
        return Err(setup::unread_blob(data, found));
    }
    spooled(data, opened, &cursor, health)?;
    Ok(compartment)
}

fn spooled(
    data: &Path,
    opened: Handles<'_>,
    cursor: &SourceCursor,
    health: Option<&mut super::health::HealthFile>,
) -> Result<(), super::health::Refusal> {
    use super::health::{Reason, Refusal};
    let (spool, source) = (data.join(super::layout::SPOOL), &cursor.source);
    let unread = || super::health::refused_at(Reason::Spool, data, super::layout::SPOOL);
    let (last, left) = spool_extent(|| opened.spool.last(source), || opened.spool.left(source))
        .map_err(unread())?;
    super::setup::check_cursor(&spool, cursor.position, last)?;
    let acked = opened.spool.acked(source).map_err(unread())?.get();
    let stored = cursor.position.get();
    if !covered(stored, acked, last.get(), left) {
        let found =
            format!("the acknowledged position {acked} stands above the stored cursor {stored}");
        return Err(Refusal::new(Reason::Spool, spool.display(), found));
    }
    held(opened, source, (acked, stored), data, health)
}

fn spool_extent<E>(
    last: impl FnOnce() -> Result<Position, E>,
    left: impl FnOnce() -> Result<u64, E>,
) -> Result<(Position, u64), E> {
    let left = left()?;
    Ok((last()?, left))
}

pub(super) const fn covered(cursor: u64, acked: u64, last: u64, left: u64) -> bool {
    let full_and_drained = acked == last && left == 0;
    let acknowledged_nothing = acked.is_multiple_of(POSITIONS) && !full_and_drained;
    cursor >= acked || acknowledged_nothing
}

fn held(
    opened: Handles<'_>,
    source: &SourceId,
    (acked, cursor): (u64, u64),
    data: &Path,
    mut health: Option<&mut super::health::HealthFile>,
) -> Result<(), super::health::Refusal> {
    use super::health::{Reason, Refusal, refused_at};
    let spool = data.join(super::layout::SPOOL);
    let (mut after, mut at) = (Position::START, acked);
    let range = cursor.saturating_sub(acked);
    let mut walked = |done| {
        if let Some(health) = &mut health {
            health.walked(done, range);
        }
    };
    if range > 0 {
        walked(0);
    }
    while at < cursor {
        let count = usize::try_from(cursor - at).map_or(COMMIT_BOUND, |n| n.min(COMMIT_BOUND));
        let batch = opened.spool.read(source, after, count);
        let batch = batch.map_err(refused_at(Reason::Spool, data, super::layout::SPOOL))?;
        let (read, end) = (batch.arrivals().len(), batch.position().get());
        if read != count || end.checked_sub(at) != u64::try_from(count).ok() {
            let found = format!(
                "the read behind position {at} answers {read} of {count} deliveries and ends at position {end}"
            );
            return Err(Refusal::new(Reason::Spool, spool.display(), found));
        }
        for arrival in batch.arrivals() {
            at += 1;
            let delivery = DeliveryId::new(source.clone(), arrival.key().clone());
            let event = opened.records.event_by_delivery(&delivery);
            if event
                .map_err(refused_at(Reason::Stores, data, crate::stores::RECORDS))?
                .is_none()
            {
                let found = format!(
                    "the delivery at position {at}, under the stored cursor {cursor}, has no event"
                );
                return Err(Refusal::new(Reason::Spool, spool.display(), found));
            }
        }
        after = batch.position();
        walked(at - acked);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::covered;

    #[cfg(all(feature = "listener-https", feature = "agent"))]
    #[test]
    fn the_adapter_s_clock_reads_its_start_and_the_elapsed_milliseconds() {
        use std::sync::{Arc, atomic::AtomicU64, atomic::Ordering::SeqCst};
        use tod_core::ports::clock::Clock;
        let elapsed = Arc::new(AtomicU64::new(0));
        let read = Arc::clone(&elapsed);
        let read = move || std::time::Duration::from_millis(read.load(SeqCst));
        let clock = super::counted(1_000, read);
        let reads = [0, 44_999, 45_000].map(|at| {
            elapsed.store(at, SeqCst);
            clock.now().as_millis()
        });
        assert_eq!(reads, [1_000, 45_999, 46_000]);
    }

    #[test]
    fn appends_between_extent_reads_do_not_turn_an_unacknowledged_spool_into_a_drained_one() {
        use super::{POSITIONS, Position, spool_extent};
        use std::cell::Cell;
        let base = 5 * POSITIONS;
        let appended = Cell::new(0);
        let (last, left) = spool_extent(
            || Ok::<_, ()>(Position::new(base + appended.replace(POSITIONS)).unwrap()),
            || Ok(POSITIONS - appended.replace(POSITIONS)),
        )
        .unwrap();
        assert!(covered(0, base, last.get(), left));
    }

    #[test]
    fn the_cursor_covers_the_acknowledged_position_or_the_spool_acknowledged_nothing() {
        const B: u64 = 5 << 20;
        let range = 1 << 20;
        let rows = [
            ((0, B, B, range), true),
            ((0, B, B + 2, range - 2), true),
            ((B, B, B, range), true),
            ((B + 2, B, B + 2, range - 2), true),
            ((B + 2, B + 2, B + 4, range - 4), true),
            ((B - (2 << 20) + 7, B, B, range), true),
            ((0, B, B + range, 0), true),
            ((B + 1, B + 2, B + 2, range - 2), false),
            ((0, B + 2, B + 2, range - 2), false),
            ((B, B + 3, B + 3, range - 3), false),
            ((0, B + range / 2, B + range / 2, range / 2), false),
            ((0, B + range, B + range, 0), false),
        ];
        for ((cursor, acked, last, left), answer) in rows {
            let row = (cursor, acked, last, left);
            assert_eq!(covered(cursor, acked, last, left), answer, "{row:?}");
        }
    }
}
