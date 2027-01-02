//! A first worker claims 256 of 512 tasks, parks 128 of them and stops; after the store's clock passes its
//! leases, a successor drains the 384 remaining items through `next_work`, `claim`, `wake_context` and one
//! parking step each. One item is one pending event handled in the commit that stores its wait. The bench
//! target of `recovery_throughput` runs the driver over the SQLite record store on disk, and the driver's test
//! over the in-memory ports; both run the same checks.

#[cfg(all(feature = "store-sqlite", feature = "blob-fs"))]
mod disk;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Debug;
use std::time::{Duration, Instant};

use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{
    Expect, IndexEntry, PageLimit, Record, Transaction, Versioned,
};
use tod_core::ports::wiring::Ports;
use tod_core::records::{
    Authority, Budget, CancelRule, CompartmentId, CorrelationId, Cost, DeliveryId, DeliveryKey,
    EventId, EventKind, EventStatus, FencingToken, Key, Position, Scope, ScopeId, SourceCursor,
    SourceId, TaskId, TaskState, Timestamp, Trigger, WaitState, WorkerId,
};
use tod_core::verbs::{Lease, Step, StepEnd, WaitRequest, WakeContext};
use tod_kernel::{Kernel, KernelError};

#[cfg(all(feature = "store-sqlite", feature = "blob-fs"))]
pub use disk::{bench, on_disk, reading};

pub const MEASURE: &str = "recovery_throughput";
pub const TASKS: usize = 512;
/// The first worker claims this many tasks and parks the first `PARKED` of them.
pub const CLAIMED: usize = 256;
pub const PARKED: usize = 128;
/// The successor drains the tasks still `Running` past their lease's expiry and the tasks still `Pending`.
pub const ITEMS: u64 = (TASKS - PARKED) as u64;
/// The successor's `next_work` pages list at most this many tasks.
pub const PAGE: usize = 64;
const _: () = assert!(
    TASKS == 512 && CLAIMED == 256 && PARKED == 128 && PAGE == 64 && ITEMS == 384,
    "decision 18 fixes 512 tasks, 256 claimed, 128 parked, pages of 64 and 384 items"
);
const LIMIT: PageLimit = PageLimit::new(PAGE).expect("PAGE stands within the store's page bound");
/// The successor calls `wake_context` at most `CONTEXT_TRIES` times per item, retrying on `Contended`.
const CONTEXT_TRIES: usize = 8;
/// A parked wait's deadline lies one day of store time past its lease's expiry, so every wait stays open
/// through the run.
const WAIT_MS: u64 = 86_400_000;
const STALE_AFTER_MS: u64 = 60_000;
/// The record store port sets a key's version to the count of its puts, and the kernel puts an event three
/// times: `intake` stores it, `bind` assigns it to its task, and one parking step handles it.
const STORED_VERSION: u64 = 1;
const BOUND_VERSION: u64 = 2;
const HANDLED_VERSION: u64 = 3;

/// During the timed drain, `polls` counts `next_work` pages and `contexts` counts answered `wake_context`
/// calls; `elapsed` is the drain's host time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Drained {
    pub polls: u64,
    pub claims: u64,
    pub contexts: u64,
    pub steps: u64,
    pub items: u64,
    pub elapsed: Duration,
}

/// `drain_after_stop` requires `worker` to access an empty store: `put_scope` commits the scope and the
/// `recovery` cursor with `Expect::Absent`, and `admit` refuses a listed task that this run did not bind. Each
/// `worker` call must return a fresh worker's ports with a record store handle of its own. A run that returns
/// `Ok` calls `worker` exactly twice, for the first worker and then at
/// the start of the timed span for the successor. During the run, only `advance` moves the store clock, in
/// milliseconds. The driver calls `advance` once before timing to expire the first worker's leases. `push`
/// puts an arrival into the intake the ports read. The intake's source `recovery` must hold no unread delivery
/// when the call starts and take arrivals from `push` alone during it; the driver reads the source once before
/// its first commit and returns an error if the read yields an unread delivery. The timed span runs from the
/// successor's `worker` call to its last parking step.
///
/// # Errors
///
/// The error names the first failed check or operation. Commits and the intake's acknowledgements made
/// before the error persist, so a retry takes a fresh store and a fresh intake.
pub fn drain_after_stop(
    worker: &dyn Fn() -> Ports,
    advance: &dyn Fn(u64),
    push: &dyn Fn(&SourceId, Arrival),
) -> Result<Drained, String> {
    let (mut stop, target) = stop_first(worker, advance, push)?;

    let started = Instant::now();
    let ports = worker();
    let now = store_now(&ports)?.as_millis();
    if now != target {
        return Err(format!(
            "the successor's store clock stands at {now}, expected {target} (one millisecond past the leases)"
        ));
    }
    let successor_id = worker_id(&ports)?;
    if successor_id == stop.first {
        return Err("the successor minted the first worker's id".into());
    }
    let successor = Kernel::new(ports.clone(), successor_id);
    let mut drained = Drained::default();
    while drained.steps < ITEMS {
        let work = successor.next_work(LIMIT).map_err(failed("next_work"))?;
        drained.polls += 1;
        if !work.due.is_empty() {
            return Err(format!("next_work offered {} due waits", work.due.len()));
        }
        if work.claimable.len() > PAGE {
            return Err(format!(
                "next_work listed {} tasks in a page of {PAGE}",
                work.claimable.len()
            ));
        }
        if work.claimable.is_empty() {
            return Err(format!(
                "the successor drained {} items of {ITEMS}",
                drained.steps
            ));
        }
        admit(&stop, &work.claimable)?;
        for task in work.claimable {
            let lease = successor
                .claim(task)
                .map_err(failed("the successor's claim"))?;
            if lease.task != task {
                return Err(format!(
                    "the successor's claim of {task:?} granted {:?}",
                    lease.task
                ));
            }
            raised(&mut stop.tokens, &lease)?;
            drained.claims += 1;
            let context = wake_context(&successor, task)?;
            drained.contexts += 1;
            let [event] = context.pending_events[..] else {
                return Err(format!("{task:?} woke with {:?}", context.pending_events));
            };
            if !context.operations.is_empty() || !context.waits.is_empty() {
                return Err(format!("{task:?} woke with operations or waits"));
            }
            if stop.event_of.get(&task) != Some(&event) {
                return Err(format!(
                    "{task:?} woke with {event:?}, an event of another task"
                ));
            }
            if !stop.handled.insert(event) {
                return Err(format!(
                    "{task:?} woke with {event:?}, which an earlier step handled"
                ));
            }
            let ordinal = PARKED as u64 + drained.steps;
            let wait = park(&successor, &ports, &lease, event, ordinal)
                .map_err(|error| format!("the successor's park of {task:?}: {error}"))?;
            stop.waits.insert(task, wait);
            drained.steps += 1;
        }
    }
    // The timed span ends with the successor's last step, directly before `rows` reads the stored state.
    drained.elapsed = started.elapsed();

    let versions = rows(&ports, &stop, "after the drain", |n| {
        let holder = if n < PARKED { stop.first } else { successor_id };
        (TaskState::Waiting, EventStatus::Handled, Some(holder), 1)
    })?;
    // The stop held each event the first worker handled at `HANDLED_VERSION` and each other event one put
    // below it, so `items` counts the events that the drain put, each once in its parking step.
    for (n, (at_stop, found)) in stop.event_versions.iter().zip(versions).enumerate() {
        put_count(n, found, HANDLED_VERSION, "after the drain")?;
        drained.items += found - at_stop;
    }
    Ok(drained)
}

fn put_count(n: usize, found: u64, puts: u64, when: &str) -> Result<(), String> {
    if found == puts {
        return Ok(());
    }
    Err(format!(
        "task {n} holds event version {found} {when}, where the kernel's puts give {puts}"
    ))
}

/// `Stopped` preserves task bind order and maps each task to its bound event for successor checks. `tokens`
/// maps each claimed task to the fencing token of its latest grant.
struct Stopped {
    tasks: Vec<TaskId>,
    event_versions: Vec<u64>,
    event_of: BTreeMap<TaskId, EventId>,
    handled: BTreeSet<EventId>,
    waits: BTreeMap<TaskId, (CorrelationId, Timestamp)>,
    tokens: BTreeMap<TaskId, FencingToken>,
    first: WorkerId,
}

/// A task's first grant must carry the successor of `FencingToken::INITIAL`; each later grant must carry the
/// successor of that task's last granted token.
fn raised(tokens: &mut BTreeMap<TaskId, FencingToken>, lease: &Lease) -> Result<(), String> {
    let earlier = tokens.insert(lease.task, lease.token);
    let earlier = earlier.unwrap_or(FencingToken::INITIAL);
    if earlier.successor() != Some(lease.token) {
        return Err(format!(
            "the claim of {:?} moved the fencing token from {earlier:?} to {:?}",
            lease.task, lease.token
        ));
    }
    Ok(())
}

fn admit(stop: &Stopped, page: &[TaskId]) -> Result<(), String> {
    let mut listed = BTreeSet::new();
    for task in page {
        let open = stop
            .event_of
            .get(task)
            .is_some_and(|event| !stop.handled.contains(event));
        if !open || !listed.insert(task) {
            return Err(format!(
                "next_work listed {task:?}, a task outside the backlog or listed twice"
            ));
        }
    }
    Ok(())
}

/// Releases the first worker before advancing time and returns the clock reading its successor must see.
fn stop_first(
    worker: &dyn Fn() -> Ports,
    advance: &dyn Fn(u64),
    push: &dyn Fn(&SourceId, Arrival),
) -> Result<(Stopped, u64), String> {
    let ports = worker();
    let first = worker_id(&ports)?;
    let kernel = Kernel::new(ports.clone(), first);
    let source = SourceId::new("recovery").map_err(failed("name the source"))?;
    let unread = ports
        .intake
        .read(&source, Position::START, 1)
        .map_err(failed("read the recovery source"))?;
    if !unread.arrivals().is_empty() {
        return Err("the recovery source holds an unread delivery before the run".into());
    }
    put_scope(&ports, &source)?;
    let kind = EventKind::new("recovery.item").map_err(failed("name the kind"))?;
    for n in 0..TASKS {
        let key = DeliveryKey::new(&format!("item-{n}")).map_err(failed("name a delivery"))?;
        let payload = n.to_le_bytes().to_vec();
        push(
            &source,
            Arrival::new(key, kind.clone(), Vec::new(), payload),
        );
    }
    let taken = kernel.intake(&source, TASKS).map_err(failed("intake"))?;
    if taken.stored.len() != TASKS {
        return Err(format!(
            "intake stored {} events of {TASKS}",
            taken.stored.len()
        ));
    }
    let mut pushed = BTreeSet::new();
    for n in 0..TASKS {
        let key = DeliveryKey::new(&format!("item-{n}")).map_err(failed("name a delivery"))?;
        pushed.insert(DeliveryId::new(source.clone(), key));
    }
    let mut stop = Stopped {
        tasks: Vec::with_capacity(TASKS),
        event_versions: Vec::new(),
        event_of: BTreeMap::new(),
        handled: BTreeSet::new(),
        waits: BTreeMap::new(),
        tokens: BTreeMap::new(),
        first,
    };
    for &event in &taken.stored {
        let row = load(&ports, Key::Event(event))?;
        let version = row.version();
        let Record::Event(stored) = row.into_record() else {
            return Err(format!("{event:?} holds another record after intake"));
        };
        if !pushed.remove(&stored.delivery_id) {
            return Err(format!(
                "intake stored {:?}, a delivery the driver did not push",
                stored.delivery_id
            ));
        }
        if (version, stored.status, stored.task) != (STORED_VERSION, EventStatus::Pending, None) {
            return Err(format!(
                "{event:?} stands {:?} under {:?} at version {version} after intake",
                stored.status, stored.task
            ));
        }
        let task = kernel.bind(event).map_err(failed("bind"))?;
        let task = task.ok_or_else(|| format!("bind made no task for {event:?}"))?;
        if stop.event_of.insert(task, event).is_some() {
            return Err(format!("bind gave {task:?} to two events"));
        }
        stop.tasks.push(task);
    }
    let mut grants = Vec::with_capacity(CLAIMED);
    for (n, &task) in (0..).zip(&stop.tasks[..CLAIMED]) {
        let lease = kernel
            .claim(task)
            .map_err(failed("the first worker's claim"))?;
        if lease.task != task {
            return Err(format!(
                "the first worker's claim of task {n} granted {:?}",
                lease.task
            ));
        }
        raised(&mut stop.tokens, &lease)?;
        grants.push(lease);
        if n >= PARKED as u64 {
            continue;
        }
        let event = stop.event_of[&task];
        let Record::Event(stored) = load(&ports, Key::Event(event))?.into_record() else {
            return Err(format!(
                "the event of task {n} holds another record before its park"
            ));
        };
        if (stored.status, stored.task) != (EventStatus::Pending, Some(task)) {
            return Err(format!(
                "the event of task {n} stands {:?} under {:?} before its park",
                stored.status, stored.task
            ));
        }
        let wait = park(&kernel, &ports, &grants[n as usize], event, n)
            .map_err(|error| format!("the first worker's park of task {n}: {error}"))?;
        stop.waits.insert(task, wait);
        if !stop.handled.insert(event) {
            return Err(format!("the first worker handled {event:?} twice"));
        }
    }
    stop.event_versions = rows(&ports, &stop, "after the stop", |n| match n {
        n if n < PARKED => (TaskState::Waiting, EventStatus::Handled, Some(first), 1),
        n if n < CLAIMED => (TaskState::Running, EventStatus::Pending, Some(first), 0),
        _ => (TaskState::Pending, EventStatus::Pending, None, 0),
    })?;
    for (n, &found) in stop.event_versions.iter().enumerate() {
        let puts = if n < PARKED {
            HANDLED_VERSION
        } else {
            BOUND_VERSION
        };
        put_count(n, found, puts, "after the stop")?;
    }
    let (step, target) = takeover_point(&ports, &stop, &grants)?;
    drop((kernel, ports));
    advance(step);
    Ok((stop, target))
}

fn takeover_point(ports: &Ports, stop: &Stopped, grants: &[Lease]) -> Result<(u64, u64), String> {
    let now = store_now(ports)?.as_millis();
    let mut expiry = 0;
    for (n, task) in stop.tasks.iter().enumerate() {
        let Record::Task(stored) = load(ports, Key::Task(*task))?.into_record() else {
            return Err(format!("task {n} holds another record at the takeover"));
        };
        let granted = grants
            .get(n)
            .map(|grant| (Some(grant.expires_at), grant.token));
        let found = (stored.lease_expires_at, stored.fencing_token);
        if found != granted.unwrap_or((None, FencingToken::INITIAL)) {
            return Err(format!(
                "task {n} stores the lease {found:?}, apart from its grant"
            ));
        }
        if (PARKED..CLAIMED).contains(&n) {
            let at = grants[n].expires_at.as_millis();
            if at < now {
                return Err(format!(
                    "the lease of task {n} expired at {at}, before the stop at {now}"
                ));
            }
            expiry = expiry.max(at);
        }
    }
    let target = expiry
        .checked_add(1)
        .ok_or("the takeover point lies past the clock's range")?;
    let step = target.checked_sub(now).ok_or_else(|| {
        format!("the store's clock stands at {now}, past the takeover point {target}")
    })?;
    Ok((step, target))
}

/// For bind-order index `n`, `expect(n)` specifies the task state, event status, lease holder and wait count.
/// `rows` requires the event to remain bound to the task and each indexed wait to be `Open` and owned by the
/// task. `lease_expires_at` must be present if and only if `lease_holder` is present. The returned event
/// versions follow task bind order so both checks compare the same event at each index.
fn rows(
    ports: &Ports,
    stop: &Stopped,
    when: &str,
    expect: impl Fn(usize) -> (TaskState, EventStatus, Option<WorkerId>, usize),
) -> Result<Vec<u64>, String> {
    let mut versions = Vec::with_capacity(stop.tasks.len());
    for (n, task) in stop.tasks.iter().enumerate() {
        let Record::Task(stored) = load(ports, Key::Task(*task))?.into_record() else {
            return Err(format!("task {n} holds another record {when}"));
        };
        let row = load(ports, Key::Event(stop.event_of[task]))?;
        versions.push(row.version());
        let Record::Event(event) = row.into_record() else {
            return Err(format!("the event of task {n} holds another record {when}"));
        };
        if event.task != Some(*task) {
            return Err(format!(
                "the event of task {n} is bound to {:?} {when}",
                event.task
            ));
        }
        if !stored.is_well_formed() {
            return Err(format!(
                "task {n} holds a lease holder or an expiry alone {when}"
            ));
        }
        let waits = ports
            .record_store
            .records_with(&IndexEntry::WaitTask(*task), None, LIMIT)
            .map_err(failed("read a task's waits"))?;
        let requested = stop.waits.get(task);
        for wait in &waits {
            match wait.record() {
                Record::Wait(wait)
                    if wait.task == *task
                        && wait.state == WaitState::Open
                        && requested == Some(&(wait.correlation_id, wait.deadline)) => {}
                other => return Err(format!("task {n} holds the wait {other:?} {when}")),
            }
        }
        let found = (stored.state, event.status, stored.lease_holder, waits.len());
        if found != expect(n) {
            return Err(format!("task {n} stands at {found:?} {when}"));
        }
    }
    Ok(versions)
}

fn park(
    kernel: &Kernel,
    ports: &Ports,
    lease: &Lease,
    event: EventId,
    ordinal: u64,
) -> Result<(CorrelationId, Timestamp), String> {
    let at = ports.clock.now();
    let correlation =
        CorrelationId::mint(at, u128::from(ordinal)).ok_or("mint a correlation id")?;
    let deadline = (lease.expires_at.as_millis().checked_add(WAIT_MS))
        .map(Timestamp::from_millis)
        .ok_or("a wait's deadline lies past the clock's range")?;
    let rule = CancelRule::WithTask;
    let wait = WaitRequest::new(correlation, Trigger::CompletionEvent, deadline, rule);
    let step = Step::new(vec![event], vec![wait], Vec::new(), StepEnd::Park);
    kernel
        .commit_step(lease, step)
        .map_err(failed("the parking step"))?;
    Ok((correlation, deadline))
}

fn wake_context(kernel: &Kernel, task: TaskId) -> Result<WakeContext, String> {
    for _ in 0..CONTEXT_TRIES {
        match kernel.wake_context(task) {
            Err(KernelError::Contended) => {}
            answer => return answer.map_err(failed("wake_context")),
        }
    }
    Err(format!(
        "wake_context answered Contended {CONTEXT_TRIES} times for {task:?}"
    ))
}

fn put_scope(ports: &Ports, source: &SourceId) -> Result<(), String> {
    let at = store_now(ports)?;
    let draw = ports.entropy.next_u128();
    let id = ScopeId::mint(ports.clock.now(), draw).ok_or("mint the scope's id")?;
    let compartment = CompartmentId::of(id);
    let authority = Authority::empty().with_read(compartment);
    let budget = Budget::capped_at(Cost::from_billionths(1));
    let scope = Scope::new(id, authority, budget, compartment, at);
    let cursor = SourceCursor::new(source.clone(), STALE_AFTER_MS, id, compartment, at);
    let put = Transaction::new()
        .put(Record::Scope(scope), Expect::Absent)
        .put(Record::SourceCursor(cursor), Expect::Absent);
    ports
        .record_store
        .commit(put)
        .map_err(failed("commit the scope and the cursor"))
}

fn worker_id(ports: &Ports) -> Result<WorkerId, String> {
    let draw = ports.entropy.next_u128();
    WorkerId::mint(ports.clock.now(), draw).ok_or_else(|| "mint a worker id".into())
}

fn store_now(ports: &Ports) -> Result<Timestamp, String> {
    ports
        .record_store
        .now()
        .map_err(failed("read the store's clock"))
}

fn load(ports: &Ports, key: Key) -> Result<Versioned, String> {
    let row = ports
        .record_store
        .get(&key)
        .map_err(failed("read a record"))?;
    row.ok_or_else(|| format!("no record at {key:?}"))
}

fn failed<E: Debug>(step: &str) -> impl FnOnce(E) -> String + '_ {
    move |error| format!("{step}: {error:?}")
}
