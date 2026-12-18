use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use destination_dir::broken::{Broken, Fault, held_under};
use destination_dir::scratch::Scratch;
use destination_dir::{DirDestination, Durability, held};
use tod_core::port_error::PortError;
use tod_core::ports::destination::{Destination, InMemoryDestination};
use tod_core::ports::intake::{Arrival, COMMIT_BOUND};
use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::{
    Authority, Budget, CompartmentId, Cost, DeliveryKey, DestinationId, EffectKind, EventKind, Key,
    Operation, OperationId, OperationState, Receipt, Scope, ScopeId, SourceCursor, SourceId,
    Timestamp, WorkerId,
};
use tod_core::verbs::EffectRequest;
use tod_kernel::{Kernel, KernelError};

const TASKS: usize = 24;

fn to() -> DestinationId {
    DestinationId::new("tracker").expect("a valid destination")
}

fn payload(n: usize) -> Vec<u8> {
    match n % 4 {
        0 => Vec::new(),
        1 => vec![n.to_le_bytes()[0]; 100_000 + n],
        2 => format!("wording {n}\r\n").into_bytes(),
        _ => format!("wording {n}").into_bytes(),
    }
}

struct Gated {
    inner: Arc<dyn Destination>,
    shut: Mutex<bool>,
    opened: Condvar,
    waiting: AtomicUsize,
}

impl Gated {
    fn set(&self, shut: bool) {
        *self.shut.lock().unwrap_or_else(PoisonError::into_inner) = shut;
        self.opened.notify_all();
    }
}

impl Destination for Gated {
    fn deliver(&self, operation: &Operation, payload: &[u8]) -> Result<Receipt, PortError> {
        self.waiting.fetch_add(1, Ordering::SeqCst);
        let mut shut = self.shut.lock().unwrap_or_else(PoisonError::into_inner);
        while *shut {
            shut = self
                .opened
                .wait(shut)
                .unwrap_or_else(PoisonError::into_inner);
        }
        drop(shut);
        self.inner.deliver(operation, payload)
    }

    fn lookup(&self, operation: &Operation) -> Result<Option<Receipt>, PortError> {
        self.inner.lookup(operation)
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Seen {
    confirmed: usize,
    one_write: usize,
    two_writes_or_more: usize,
    no_write: usize,
    other_bytes: usize,
    another_receipt: usize,
    successor_answers: Vec<(String, usize)>,
    holder_answers: Vec<(String, usize)>,
}

fn count(answers: &mut Vec<(String, usize)>, answer: &Result<OperationState, KernelError>) {
    let text = format!("{answer:?}");
    match answers.iter_mut().find(|(known, _)| *known == text) {
        Some((_, count)) => *count += 1,
        None => answers.push((text, 1)),
    }
}

fn stored(ports: &InMemoryPorts, id: OperationId) -> Operation {
    let row = ports.record_store().get(&Key::Operation(id));
    let Ok(Some(row)) = row else {
        panic!("a requested operation reads back");
    };
    let Record::Operation(operation) = row.record() else {
        panic!("an operation under an operation's key");
    };
    operation.clone()
}

/// One key delivered twice by the kernel. For each of `TASKS` tasks a holder marks its operation and its
/// delivery waits ahead of the destination, inside a wrapper of this test. The store's clock passes the
/// holder's lease. A successor on a handle of its own claims the task, reconciles it, requests the effect
/// again and dispatches: its lookup finds no write and it sends. The holder's delivery then reaches the
/// destination under the same id. With `overlap` the successor's delivery waits ahead of the destination as
/// well, and both are released together. `observe` reads the payloads the destination holds for an id.
fn taken_over(
    open: &dyn Fn() -> Arc<dyn Destination>,
    observe: &dyn Fn(OperationId) -> Vec<Vec<u8>>,
    overlap: bool,
) -> Seen {
    let ports = InMemoryPorts::new(7);
    let mut now = Timestamp::from_millis(1_000_000);
    ports.record_store().set(now);
    ports.clock().set(now);
    let scope = ScopeId::mint(now, 1).expect("a time inside the id range");
    let compartment = CompartmentId::of(scope);
    let authority = Authority::empty().with_read(compartment).with_publish(to());
    let budget = Budget::capped_at(Cost::from_billionths(1));
    let source = SourceId::new("feed").expect("a valid source");
    let cursor = SourceCursor::new(source.clone(), 10_000, scope, compartment, now);
    for record in [
        Record::Scope(Scope::new(scope, authority, budget, compartment, now)),
        Record::SourceCursor(cursor),
    ] {
        let put = Transaction::new().put(record, Expect::Absent);
        assert_eq!(ports.record_store().commit(put), Ok(()));
    }
    for n in 0..TASKS {
        let key = DeliveryKey::new(&format!("k-{n}")).expect("a valid key");
        let kind = EventKind::new("feed.a").expect("a valid label");
        let arrival = Arrival::new(key, kind, Vec::new(), format!("event {n}").into_bytes());
        let _ = ports.intake().push(&source, arrival);
    }
    let kernel = |handle: Arc<dyn Destination>, worker: u128| {
        let mut wired = ports.ports();
        wired.destination = handle;
        Kernel::new(
            wired,
            WorkerId::mint(now, worker).expect("a time inside the id range"),
        )
    };
    let gate = |shut: bool| {
        Arc::new(Gated {
            inner: open(),
            shut: Mutex::new(shut),
            opened: Condvar::new(),
            waiting: AtomicUsize::new(0),
        })
    };
    let (gated, later) = (gate(true), gate(false));
    let holder = kernel(gated.clone(), 2);
    let successor = kernel(later.clone(), 3);

    let mut events = Vec::new();
    while events.len() < TASKS {
        let outcome = successor
            .intake(&source, COMMIT_BOUND)
            .expect("the intake answers");
        assert!(
            !outcome.stored.is_empty(),
            "the intake stores every pushed delivery"
        );
        events.extend(outcome.stored);
    }
    let mut seen = Seen::default();
    for (n, event) in events.into_iter().enumerate() {
        let task = successor
            .bind(event)
            .expect("the bind answers")
            .expect("an event binds a task");
        let effect = || {
            EffectRequest::new(
                EffectKind::new("comment").expect("a valid label"),
                to(),
                payload(n),
            )
        };
        let lease = holder.claim(task).expect("the claim answers");
        let id = holder
            .request_effect(&lease, effect())
            .expect("the request answers");
        gated.set(true);
        let (first, second) = std::thread::scope(|threads| {
            let _release = Release(&gated, &later);
            let started = |gate: &Gated, before: usize, sending: &dyn Fn() -> bool| {
                let start = Instant::now();
                while gate.waiting.load(Ordering::SeqCst) == before && !sending() {
                    assert!(
                        start.elapsed() < Duration::from_secs(60),
                        "a dispatch reaches its delivery or returns"
                    );
                    std::thread::yield_now();
                }
            };
            let before = gated.waiting.load(Ordering::SeqCst);
            let sending = threads.spawn(|| holder.dispatch(&lease, id));
            started(&gated, before, &|| sending.is_finished());
            now = Timestamp::from_millis(lease.expires_at.as_millis() + 1);
            ports.record_store().set(now);
            ports.clock().set(now);
            let taken = successor
                .claim(task)
                .expect("the successor's claim answers");
            let _ = successor.reconcile_task(task);
            let again = successor
                .request_effect(&taken, effect())
                .expect("the request answers");
            assert_eq!(
                again, id,
                "the successor's request names the same operation"
            );
            let second = if overlap {
                later.set(true);
                let successor = &successor;
                let before = later.waiting.load(Ordering::SeqCst);
                let sending = threads.spawn(move || successor.dispatch(&taken, id));
                started(&later, before, &|| sending.is_finished());
                later.set(false);
                gated.set(false);
                sending.join().expect("no dispatch panics")
            } else {
                let second = successor.dispatch(&taken, id);
                gated.set(false);
                second
            };
            (sending.join().expect("no dispatch panics"), second)
        });
        count(&mut seen.holder_answers, &first);
        count(&mut seen.successor_answers, &second);
        let operation = stored(&ports, id);
        let writes = observe(id);
        seen.confirmed += usize::from(operation.state == OperationState::Confirmed);
        match writes.len() {
            0 => seen.no_write += 1,
            1 => seen.one_write += 1,
            _ => seen.two_writes_or_more += 1,
        }
        seen.other_bytes += usize::from(writes.iter().any(|held| *held != payload(n)));
        let found = successor_lookup(open, &operation);
        seen.another_receipt += usize::from(found != operation.receipt);
    }
    seen
}

fn successor_lookup(
    open: &dyn Fn() -> Arc<dyn Destination>,
    operation: &Operation,
) -> Option<Receipt> {
    open().lookup(operation).ok().flatten()
}

/// `Release` opens both gates before the scope joins its threads, including during panic unwinding.
struct Release<'a>(&'a Gated, &'a Gated);

impl Drop for Release<'_> {
    fn drop(&mut self) {
        self.0.set(false);
        self.1.set(false);
    }
}

fn one_write_each() -> Seen {
    Seen {
        confirmed: TASKS,
        one_write: TASKS,
        successor_answers: vec![("Ok(Confirmed)".to_owned(), TASKS)],
        holder_answers: vec![("Ok(Confirmed)".to_owned(), TASKS)],
        ..Seen::default()
    }
}

/// When the deliveries overlap, either outcome commit can come first. The assertion therefore compares store
/// and destination state.
fn held_alone(seen: Seen) -> Seen {
    Seen {
        successor_answers: Vec::new(),
        holder_answers: Vec::new(),
        ..seen
    }
}

#[test]
fn a_second_delivery_of_one_key_leaves_one_write_over_the_in_memory_adapter() {
    for overlap in [false, true] {
        let store = Arc::new(InMemoryDestination::new());
        let open = || -> Arc<dyn Destination> { store.clone() };
        let observe = |id: OperationId| -> Vec<Vec<u8>> {
            let writes = store.writes(&to());
            let held = writes.iter().filter(|write| write.operation_id() == id);
            held.map(|write| write.payload().to_vec()).collect()
        };
        let seen = taken_over(&open, &observe, overlap);
        println!("in memory, released together {overlap}: {seen:?}");
        if overlap {
            assert_eq!(held_alone(seen), held_alone(one_write_each()));
        } else {
            assert_eq!(seen, one_write_each());
        }
    }
}

#[test]
fn a_second_delivery_of_one_key_leaves_one_write_over_the_directory() {
    for (durability, overlap) in [
        (Durability::Full, false),
        (Durability::None, false),
        (Durability::Full, true),
        (Durability::None, true),
    ] {
        let scratch = Scratch::new("takeover");
        let root = scratch.root();
        drop(DirDestination::create(&root, durability).expect("a new directory"));
        let open = || -> Arc<dyn Destination> {
            Arc::new(DirDestination::open(&root, durability).expect("the directory opens"))
        };
        let observe = |id: OperationId| held(&root, id).expect("the directory reads");
        let seen = taken_over(&open, &observe, overlap);
        println!("{durability:?}, released together {overlap}: {seen:?}");
        if overlap {
            assert_eq!(held_alone(seen), held_alone(one_write_each()));
        } else {
            assert_eq!(seen, one_write_each(), "{durability:?}");
        }
    }
}

#[test]
fn each_variant_under_a_second_delivery_of_one_key() {
    let mut departing = Vec::new();
    let mut doubled = Vec::new();
    let mut doubled_together = Vec::new();
    for (fault, _, _) in Fault::ALL {
        let scratch = Scratch::new("takeover");
        let root = scratch.root();
        drop(Broken::create(&root, *fault).expect("a new directory"));
        let open = || -> Arc<dyn Destination> {
            Arc::new(Broken::open(&root, *fault).expect("the directory opens"))
        };
        let observe = |id: OperationId| held_under(&root, *fault, id).expect("the directory reads");
        let seen = taken_over(&open, &observe, false);
        let together = {
            let scratch = Scratch::new("takeover");
            let root = scratch.root();
            drop(Broken::create(&root, *fault).expect("a new directory"));
            let open = || -> Arc<dyn Destination> {
                Arc::new(Broken::open(&root, *fault).expect("the directory opens"))
            };
            let observe =
                |id: OperationId| held_under(&root, *fault, id).expect("the directory reads");
            taken_over(&open, &observe, true)
        };
        if together.two_writes_or_more > 0 {
            doubled_together.push(*fault);
        }
        if held_alone(together) != held_alone(one_write_each()) {
            println!("{fault:?}, released together: departs");
        }
        if seen.two_writes_or_more > 0 {
            doubled.push(*fault);
        }
        if seen == one_write_each() {
            println!("{fault:?}: as over the in-memory adapter");
        } else {
            departing.push(*fault);
            println!("{fault:?}: {seen:?}");
        }
    }
    println!(
        "{} variants, {} depart: {departing:?}",
        Fault::ALL.len(),
        departing.len()
    );
    println!("two writes under one key: {doubled:?}");
    println!("two writes under one key, released together: {doubled_together:?}");
    assert_eq!(
        doubled, DOUBLED,
        "the variants that leave two writes under one key"
    );
    let caught = [
        Fault::SecondWriteOnRetry,
        Fault::StaleListSecondWrite,
        Fault::SecondWriteWhenLinkRefused,
    ];
    assert!(
        doubled_together.iter().all(|fault| caught.contains(fault)),
        "released together, two writes under one key stand under variants that both suites catch"
    );
}

/// The variants under which one key holds two writes behind the kernel's second delivery. Both suites catch
/// each of them.
const DOUBLED: &[Fault] = &[Fault::SecondWriteOnRetry, Fault::StaleListSecondWrite];
