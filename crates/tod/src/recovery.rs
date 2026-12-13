//! A first worker claims 256 of 512 tasks, parks 128 of them and stops; after the store's clock passes its
//! leases, a successor drains the 384 remaining items through `next_work`, `claim`, `wake_context` and one
//! parking step each. One item is one pending event handled in the commit that stores its wait. The bench
//! target of `recovery_throughput` runs the driver over the SQLite record store on disk, and the driver's test
//! over the in-memory ports; both run the same checks.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Debug;
use std::time::{Duration, Instant};

use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{Expect, PageLimit, Record, Transaction, Versioned};
use tod_core::ports::wiring::Ports;
use tod_core::records::{
    Authority, Budget, CancelRule, CompartmentId, CorrelationId, Cost, DeliveryKey, EventId,
    EventKind, EventStatus, Key, Scope, ScopeId, SourceCursor, SourceId, TaskId, TaskState,
    Timestamp, Trigger, WorkerId,
};
use tod_core::verbs::{Lease, Step, StepEnd, WaitRequest, WakeContext};
use tod_kernel::{Kernel, KernelError};

pub const MEASURE: &str = "recovery_throughput";
pub const TASKS: usize = 512;
/// The first worker claims this many tasks and parks the first `PARKED` of them.
pub const CLAIMED: usize = 256;
pub const PARKED: usize = 128;
/// The successor drains the tasks still `Running` past their lease's expiry and the tasks still `Pending`.
pub const ITEMS: u64 = (TASKS - PARKED) as u64;
/// The successor's `next_work` pages list at most this many tasks.
pub const PAGE: usize = 64;
/// The successor calls `wake_context` at most `CONTEXT_TRIES` times per item, retrying on `Contended`.
const CONTEXT_TRIES: usize = 8;
/// A parked wait's deadline lies one day of store time past its lease's expiry, so every wait stays open
/// through the run.
const WAIT_MS: u64 = 86_400_000;
const STALE_AFTER_MS: u64 = 60_000;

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

/// Runs the workload over the one store behind `worker`, which returns a fresh worker's ports with a record
/// store handle of its own. `advance` moves that store's clock by milliseconds, and `push` puts an arrival into
/// the intake the ports read. `advance` expires the first worker's leases before timing starts; the timed span
/// runs from the successor's `worker` call to its last parking step.
///
/// # Errors
///
/// The error names the first check that failed or the first verb that refused.
pub fn drain_after_stop(
    worker: &dyn Fn() -> Ports,
    advance: &dyn Fn(u64),
    push: &dyn Fn(&SourceId, Arrival),
) -> Result<Drained, String> {
    let mut stop = stop_first(worker, advance, push)?;

    let started = Instant::now();
    let ports = worker();
    let successor_id = worker_id(&ports)?;
    let successor = Kernel::new(ports.clone(), successor_id);
    let mut drained = Drained::default();
    let limit = PageLimit::new(PAGE).ok_or("a page limit of PAGE")?;
    while drained.items < ITEMS {
        let work = successor.next_work(limit).map_err(failed("next_work"))?;
        drained.polls += 1;
        if !work.due.is_empty() {
            return Err(format!("next_work offered {} due waits", work.due.len()));
        }
        if work.claimable.is_empty() {
            break;
        }
        for task in work.claimable {
            let lease = successor
                .claim(task)
                .map_err(failed("the successor's claim"))?;
            drained.claims += 1;
            let context = wake_context(&successor, task)?;
            drained.contexts += 1;
            let [event] = context.pending_events[..] else {
                return Err(format!("{task:?} woke with {:?}", context.pending_events));
            };
            if stop.event_of.get(&task) != Some(&event) || !stop.handled.insert(event) {
                return Err(format!(
                    "{task:?} woke with {event:?}, an event of another task or a handled one"
                ));
            }
            let ordinal = PARKED as u64 + drained.items;
            park(&successor, &ports, &lease, event, ordinal)?;
            drained.steps += 1;
            drained.items += 1;
        }
    }
    drained.elapsed = started.elapsed();

    if drained.items != ITEMS {
        return Err(format!(
            "the successor drained {} items of {ITEMS}",
            drained.items
        ));
    }
    if successor_id == stop.first {
        return Err("the successor minted the first worker's id".into());
    }
    rows(&ports, &stop, "after the drain", |n| {
        let holder = if n < PARKED { stop.first } else { successor_id };
        (TaskState::Waiting, EventStatus::Handled, Some(holder))
    })?;
    Ok(drained)
}

/// `Stopped` preserves task bind order and maps each task to its bound event for successor checks.
struct Stopped {
    tasks: Vec<TaskId>,
    event_of: BTreeMap<TaskId, EventId>,
    handled: BTreeSet<EventId>,
    first: WorkerId,
}

/// `stop_first` leaves the first worker's leases expired so the successor can claim those tasks.
fn stop_first(
    worker: &dyn Fn() -> Ports,
    advance: &dyn Fn(u64),
    push: &dyn Fn(&SourceId, Arrival),
) -> Result<Stopped, String> {
    let ports = worker();
    let first = worker_id(&ports)?;
    let kernel = Kernel::new(ports.clone(), first);
    let source = SourceId::new("recovery").map_err(failed("name the source"))?;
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
    let mut stop = Stopped {
        tasks: Vec::with_capacity(TASKS),
        event_of: BTreeMap::new(),
        handled: BTreeSet::new(),
        first,
    };
    for &event in &taken.stored {
        let task = kernel.bind(event).map_err(failed("bind"))?;
        let task = task.ok_or_else(|| format!("bind made no task for {event:?}"))?;
        if stop.event_of.insert(task, event).is_some() {
            return Err(format!("bind gave {task:?} to two events"));
        }
        stop.tasks.push(task);
    }
    let mut expiry = Timestamp::from_millis(0);
    for (n, &task) in (0..).zip(&stop.tasks[..CLAIMED]) {
        let lease = kernel
            .claim(task)
            .map_err(failed("the first worker's claim"))?;
        expiry = expiry.max(lease.expires_at);
        if n < PARKED as u64 {
            let event = stop.event_of[&task];
            park(&kernel, &ports, &lease, event, n)?;
            stop.handled.insert(event);
        }
    }
    rows(&ports, &stop, "after the stop", |n| match n {
        n if n < PARKED => (TaskState::Waiting, EventStatus::Handled, Some(first)),
        n if n < CLAIMED => (TaskState::Running, EventStatus::Pending, Some(first)),
        _ => (TaskState::Pending, EventStatus::Pending, None),
    })?;
    let now = store_now(&ports)?;
    advance(expiry.as_millis() - now.as_millis() + 1);
    if store_now(&ports)?.as_millis() != expiry.as_millis() + 1 {
        return Err(
            "the store's clock stands elsewhere than one millisecond past the leases".into(),
        );
    }
    Ok(stop)
}

/// Requires task `n` of bind order, its event and its lease holder to stand as `expect(n)` gives them.
fn rows(
    ports: &Ports,
    stop: &Stopped,
    when: &str,
    expect: impl Fn(usize) -> (TaskState, EventStatus, Option<WorkerId>),
) -> Result<(), String> {
    for (n, task) in stop.tasks.iter().enumerate() {
        let Record::Task(stored) = load(ports, Key::Task(*task))? else {
            return Err(format!("task {n} holds another record"));
        };
        let Record::Event(event) = load(ports, Key::Event(stop.event_of[task]))? else {
            return Err(format!("the event of task {n} holds another record"));
        };
        let found = (stored.state, event.status, stored.lease_holder);
        if found != expect(n) {
            return Err(format!("task {n} stands at {found:?} {when}"));
        }
    }
    Ok(())
}

fn park(
    kernel: &Kernel,
    ports: &Ports,
    lease: &Lease,
    event: EventId,
    ordinal: u64,
) -> Result<(), String> {
    let at = ports.clock.now();
    let correlation =
        CorrelationId::mint(at, u128::from(ordinal)).ok_or("mint a correlation id")?;
    let deadline = Timestamp::from_millis(lease.expires_at.as_millis() + WAIT_MS);
    let rule = CancelRule::WithTask;
    let wait = WaitRequest::new(correlation, Trigger::CompletionEvent, deadline, rule);
    let step = Step::new(vec![event], vec![wait], Vec::new(), StepEnd::Park);
    kernel
        .commit_step(lease, step)
        .map_err(failed("the parking step"))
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

fn load(ports: &Ports, key: Key) -> Result<Record, String> {
    let row = ports
        .record_store
        .get(&key)
        .map_err(failed("read a record"))?;
    row.map(Versioned::into_record)
        .ok_or_else(|| format!("no record at {key:?}"))
}

fn failed<E: Debug>(step: &str) -> impl FnOnce(E) -> String + '_ {
    move |error| format!("{step}: {error:?}")
}
