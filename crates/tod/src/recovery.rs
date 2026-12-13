//! A first worker claims 256 of 512 tasks, parks 128 of them and stops; after the store's clock passes its
//! leases, a successor drains the 384 remaining items through `next_work`, `claim`, `wake_context` and one
//! parking step each. One item is one pending event handled in the commit that stores its wait. The bench
//! target of `recovery_throughput` runs the driver over the SQLite record store on disk, and the driver's test
//! over the in-memory ports; both run the same checks.

#[cfg(feature = "store-sqlite")]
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
    Authority, Budget, CancelRule, CompartmentId, CorrelationId, Cost, DeliveryKey, EventId,
    EventKind, EventStatus, Key, Scope, ScopeId, SourceCursor, SourceId, TaskId, TaskState,
    Timestamp, Trigger, WaitState, WorkerId,
};
use tod_core::verbs::{Lease, Step, StepEnd, WaitRequest, WakeContext};
use tod_kernel::{Kernel, KernelError};

#[cfg(feature = "store-sqlite")]
pub use disk::on_disk;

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

/// `drain_after_stop` requires `worker` to access an empty store, because the driver writes the `recovery`
/// cursor and binds every stored task. `worker` returns ports for a fresh worker with its own record store
/// handle and worker id. A run that returns `Ok` calls `worker` exactly twice: for the first worker, then at
/// the start of the timed span for the successor. During the run, only `advance` moves the store clock, in
/// milliseconds. The driver calls `advance` once before timing to expire the first worker's leases. `push`
/// puts an arrival into the intake the ports read. The timed span runs from the successor's `worker` call to
/// its last parking step.
///
/// # Errors
///
/// The error names the first check that failed or the first verb that refused. Commits made before the error
/// persist, so a retry takes a fresh store.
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
    while drained.items < ITEMS {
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
        (TaskState::Waiting, EventStatus::Handled, Some(holder), 1)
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
    let mut running = Vec::with_capacity(CLAIMED - PARKED);
    for (n, &task) in (0..).zip(&stop.tasks[..CLAIMED]) {
        let lease = kernel
            .claim(task)
            .map_err(failed("the first worker's claim"))?;
        if n >= PARKED as u64 {
            running.push(lease);
            continue;
        }
        let event = stop.event_of[&task];
        let Record::Event(stored) = load(&ports, Key::Event(event))? else {
            return Err(format!("the event of task {n} holds another record"));
        };
        if (stored.status, stored.task) != (EventStatus::Pending, Some(task)) {
            return Err(format!(
                "the event of task {n} stands {:?} under {:?} before its park",
                stored.status, stored.task
            ));
        }
        park(&kernel, &ports, &lease, event, n)?;
        if !stop.handled.insert(event) {
            return Err(format!("the first worker handled {event:?} twice"));
        }
    }
    rows(&ports, &stop, "after the stop", |n| match n {
        n if n < PARKED => (TaskState::Waiting, EventStatus::Handled, Some(first), 1),
        n if n < CLAIMED => (TaskState::Running, EventStatus::Pending, Some(first), 0),
        _ => (TaskState::Pending, EventStatus::Pending, None, 0),
    })?;
    let target = stored_expiry(&ports, &running)?
        .checked_add(1)
        .ok_or("the takeover point lies past the clock's range")?;
    let now = store_now(&ports)?.as_millis();
    let step = target.checked_sub(now).ok_or_else(|| {
        format!("the store's clock stands at {now}, past the takeover point {target}")
    })?;
    advance(step);
    if store_now(&ports)?.as_millis() != target {
        return Err(
            "the store's clock stands elsewhere than one millisecond past the leases".into(),
        );
    }
    Ok(stop)
}

/// Returns the greatest stored lease expiry of the `Running` tasks, in milliseconds, and requires each task's
/// stored expiry and fencing token to match `grant.expires_at` and `grant.token`.
fn stored_expiry(ports: &Ports, grants: &[Lease]) -> Result<u64, String> {
    let mut expiry = 0;
    for grant in grants {
        let Record::Task(task) = load(ports, Key::Task(grant.task))? else {
            return Err(format!("{:?} holds another record", grant.task));
        };
        if (task.lease_expires_at, task.fencing_token) != (Some(grant.expires_at), grant.token) {
            return Err(format!(
                "{:?} stores a lease other than its grant",
                grant.task
            ));
        }
        expiry = expiry.max(grant.expires_at.as_millis());
    }
    Ok(expiry)
}

/// For bind-order index `n`, `expect(n)` specifies the task state, event status, lease holder and wait count.
/// `rows` requires the event to remain bound to the task and each indexed wait to be `Open` and owned by the
/// task. `lease_expires_at` must be present if and only if `lease_holder` is present.
fn rows(
    ports: &Ports,
    stop: &Stopped,
    when: &str,
    expect: impl Fn(usize) -> (TaskState, EventStatus, Option<WorkerId>, usize),
) -> Result<(), String> {
    for (n, task) in stop.tasks.iter().enumerate() {
        let Record::Task(stored) = load(ports, Key::Task(*task))? else {
            return Err(format!("task {n} holds another record"));
        };
        let Record::Event(event) = load(ports, Key::Event(stop.event_of[task]))? else {
            return Err(format!("the event of task {n} holds another record"));
        };
        if event.task != Some(*task) {
            return Err(format!(
                "the event of task {n} is bound to {:?} {when}",
                event.task
            ));
        }
        if stored.lease_expires_at.is_some() != stored.lease_holder.is_some() {
            return Err(format!(
                "task {n} holds a lease holder or an expiry alone {when}"
            ));
        }
        let waits = ports
            .record_store
            .records_with(&IndexEntry::WaitTask(*task), None, LIMIT)
            .map_err(failed("read a task's waits"))?;
        for wait in &waits {
            match wait.record() {
                Record::Wait(wait) if wait.task == *task && wait.state == WaitState::Open => {}
                other => return Err(format!("task {n} holds the wait {other:?} {when}")),
            }
        }
        let found = (stored.state, event.status, stored.lease_holder, waits.len());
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
    let deadline = lease.expires_at.as_millis().checked_add(WAIT_MS);
    let deadline = deadline.ok_or("a wait's deadline lies past the clock's range")?;
    let rule = CancelRule::WithTask;
    let deadline = Timestamp::from_millis(deadline);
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
