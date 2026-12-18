use std::sync::Arc;

use destination_dir::broken::{Broken, Fault, held_under};
use destination_dir::scratch::Scratch;
use destination_dir::{DirDestination, Durability, held};
use tod_core::port_error::{PortError, PortErrorKind};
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

const TASKS: usize = 120;
const WORKERS: usize = 4;

fn at() -> Timestamp {
    Timestamp::from_millis(1_000_000)
}

fn to(n: usize) -> DestinationId {
    DestinationId::new(["tracker", "mail"][n % 2]).expect("a valid destination")
}

fn payload(n: usize) -> Vec<u8> {
    match n % 6 {
        0 => Vec::new(),
        2 => vec![n.to_le_bytes()[0]; 100_000 + n],
        3 => format!("wording {n}\0\u{e9}\r\n").into_bytes(),
        4 => vec![b'x'; 5_000 + n],
        _ => format!("wording {n}").into_bytes(),
    }
}

/// `Seen` compares stored operation states with destination writes after dispatch and successor
/// reconciliation.
#[derive(Debug, Default, PartialEq, Eq)]
struct Seen {
    confirmed: usize,
    confirmed_with_no_write: usize,
    confirmed_with_other_bytes: usize,
    confirmed_with_another_receipt: usize,
    failed_with_a_write: usize,
    /// `open` counts operations that remain `Dispatched` or `Unknown` after the successor reconciles their
    /// tasks.
    open: usize,
    dispatch_errors: Vec<(String, usize)>,
    reconcile_errors: usize,
}

fn count(errors: &mut Vec<(String, usize)>, error: &KernelError) {
    let text = format!("{error:?}");
    match errors.iter_mut().find(|(known, _)| *known == text) {
        Some((_, count)) => *count += 1,
        None => errors.push((text, 1)),
    }
}

fn operation(ports: &InMemoryPorts, id: OperationId) -> Operation {
    let row = ports.record_store().get(&Key::Operation(id));
    let Ok(Some(row)) = row else {
        panic!("a requested operation reads back");
    };
    let Record::Operation(operation) = row.record() else {
        panic!("an operation under an operation's key");
    };
    operation.clone()
}

/// Stores a scope that grants both destinations, takes `TASKS` deliveries in, binds a task to each and
/// requests one effect a task. `WORKERS` kernels, each on a handle of its own from `open`, then dispatch their
/// tasks' operations at once, one thread a kernel. The kernels and their handles are dropped, and a successor
/// on a new handle reconciles every task. `observe` reads the payloads the destination holds for an id.
fn dispatched(
    open: &dyn Fn() -> Arc<dyn Destination>,
    observe: &dyn Fn(OperationId) -> Vec<Vec<u8>>,
    lost: bool,
) -> Seen {
    let ports = InMemoryPorts::new(7);
    ports.record_store().set(at());
    ports.clock().set(at());
    let scope = ScopeId::mint(at(), 1).expect("a time inside the id range");
    let compartment = CompartmentId::of(scope);
    let authority = Authority::empty()
        .with_read(compartment)
        .with_publish(to(0))
        .with_publish(to(1));
    let budget = Budget::capped_at(Cost::from_billionths(1));
    let source = SourceId::new("feed").expect("a valid source");
    let cursor = SourceCursor::new(source.clone(), 10_000, scope, compartment, at());
    for record in [
        Record::Scope(Scope::new(scope, authority, budget, compartment, at())),
        Record::SourceCursor(cursor),
    ] {
        let put = Transaction::new().put(record, Expect::Absent);
        assert_eq!(ports.record_store().commit(put), Ok(()));
    }
    for n in 0..TASKS {
        let key = DeliveryKey::new(&format!("k-{n}")).expect("a valid key");
        let kind = EventKind::new("feed.a").expect("a valid label");
        let _ = ports.intake().push(
            &source,
            Arrival::new(key, kind, Vec::new(), format!("event {n}").into_bytes()),
        );
    }
    let kernel = |handle: Arc<dyn Destination>, worker: u128| {
        let mut wired = ports.ports();
        wired.destination = handle;
        Kernel::new(
            wired,
            WorkerId::mint(at(), worker).expect("a time inside the id range"),
        )
    };
    let kernels: Vec<Kernel> = (0..WORKERS)
        .map(|worker| {
            let handle = open();
            let handle: Arc<dyn Destination> = if lost { Arc::new(Lost(handle)) } else { handle };
            kernel(handle, 2 + worker as u128)
        })
        .collect();

    let mut events = Vec::new();
    while events.len() < TASKS {
        let outcome = kernels[0]
            .intake(&source, COMMIT_BOUND)
            .expect("the intake answers");
        assert!(
            !outcome.stored.is_empty(),
            "the intake stores every pushed delivery"
        );
        events.extend(outcome.stored);
    }
    let mut work: Vec<Vec<_>> = (0..WORKERS).map(|_| Vec::new()).collect();
    let mut requested = Vec::new();
    for (n, event) in events.into_iter().enumerate() {
        let task = kernels[0]
            .bind(event)
            .expect("the bind answers")
            .expect("an event binds a task");
        let holder = &kernels[n % WORKERS];
        let lease = holder.claim(task).expect("the claim answers");
        let kind = EffectKind::new("comment").expect("a valid label");
        let effect = EffectRequest::new(kind, to(n), payload(n));
        let id = holder
            .request_effect(&lease, effect)
            .expect("the request answers");
        work[n % WORKERS].push((lease, id));
        requested.push((n, task, id));
    }

    let mut seen = Seen::default();
    let answers: Vec<Vec<Result<OperationState, KernelError>>> = std::thread::scope(|threads| {
        let running: Vec<_> = kernels
            .into_iter()
            .zip(work)
            .map(|(kernel, work)| {
                threads.spawn(move || {
                    work.iter()
                        .map(|(lease, id)| kernel.dispatch(lease, *id))
                        .collect()
                })
            })
            .collect();
        running
            .into_iter()
            .map(|thread| thread.join().expect("no dispatch panics"))
            .collect()
    });
    for error in answers
        .iter()
        .flatten()
        .filter_map(|answer| answer.as_ref().err())
    {
        count(&mut seen.dispatch_errors, error);
    }
    seen.dispatch_errors.sort();

    let handle = open();
    let successor = kernel(Arc::clone(&handle), 100);
    for (_, task, _) in &requested {
        seen.reconcile_errors += usize::from(successor.reconcile_task(*task).is_err());
    }
    for (n, _, id) in requested {
        let stored = operation(&ports, id);
        let held = observe(id);
        match stored.state {
            OperationState::Confirmed => {
                seen.confirmed += 1;
                seen.confirmed_with_no_write += usize::from(held.is_empty());
                seen.confirmed_with_other_bytes +=
                    usize::from(!held.is_empty() && held != [payload(n)]);
                let found = handle.lookup(&stored).ok().flatten();
                seen.confirmed_with_another_receipt += usize::from(found != stored.receipt);
            }
            OperationState::Failed => seen.failed_with_a_write += usize::from(!held.is_empty()),
            OperationState::Dispatched | OperationState::Unknown => seen.open += 1,
            OperationState::Intended => panic!("a dispatched operation left `Intended`"),
        }
    }
    seen
}

/// Passes each call on and answers `OutcomeUnknown` for each delivery the destination took: every response
/// to a delivery is lost.
struct Lost(Arc<dyn Destination>);

impl Destination for Lost {
    fn deliver(&self, operation: &Operation, payload: &[u8]) -> Result<Receipt, PortError> {
        self.0.deliver(operation, payload)?;
        Err(PortError::new(
            PortErrorKind::OutcomeUnknown,
            "the destination's response was not received",
        ))
    }

    fn lookup(&self, operation: &Operation) -> Result<Option<Receipt>, PortError> {
        self.0.lookup(operation)
    }
}

fn all_confirmed() -> Seen {
    Seen {
        confirmed: TASKS,
        ..Seen::default()
    }
}

#[test]
fn the_kernel_confirms_every_operation_over_the_in_memory_adapter() {
    for lost in [false, true] {
        let store = Arc::new(InMemoryDestination::new());
        let open = || -> Arc<dyn Destination> { store.clone() };
        let observe = |id: OperationId| -> Vec<Vec<u8>> {
            let writes = [store.writes(&to(0)), store.writes(&to(1))].concat();
            let held = writes.iter().filter(|write| write.operation_id() == id);
            held.map(|write| write.payload().to_vec()).collect()
        };
        assert_eq!(
            dispatched(&open, &observe, lost),
            all_confirmed(),
            "lost responses: {lost}"
        );
    }
}

#[test]
fn the_kernel_confirms_every_operation_over_the_directory() {
    for (durability, lost) in [
        (Durability::Full, false),
        (Durability::None, false),
        (Durability::Full, true),
    ] {
        let scratch = Scratch::new("kernel");
        let root = scratch.root();
        drop(DirDestination::create(&root, durability).expect("a new directory"));
        let open = || -> Arc<dyn Destination> {
            Arc::new(DirDestination::open(&root, durability).expect("the directory opens"))
        };
        let observe = |id: OperationId| held(&root, id).expect("the directory reads");
        assert_eq!(
            dispatched(&open, &observe, lost),
            all_confirmed(),
            "{durability:?}, lost responses: {lost}"
        );
    }
}

/// The variants under which the kernel's stored operations, with every response received, depart from the
/// outcome over the in-memory adapter. `InFlightAbsorbs` departs where two dispatches overlap.
const DEPARTING: &[Fault] = &[
    Fault::ReceiptNamesTheHandle,
    Fault::ReceiptFromRecordState,
    Fault::CutsPayloadAt4096,
    Fault::LengthWrapsAt16Bits,
    Fault::EmptyPayloadHoldsNoWrite,
    Fault::DropsLastLineEnd,
    Fault::InFlightAbsorbs,
    Fault::LookupFromOwnDeliveries,
    Fault::LookupNoneForLongWrite,
    Fault::LookupNoneForEmptyWrite,
    Fault::KeepsTheNewest64,
    Fault::OpenRemovesWrites,
    Fault::DropRemovesOwnWrites,
    Fault::LongLandsThenRefused,
    Fault::LongLandsThenUnavailable,
    Fault::RefusesEmptyPayload,
    Fault::RefusesLongPayload,
];

#[test]
fn each_variant_under_the_kernel() {
    let mut departing = Vec::new();
    for lost in [false, true] {
        println!("lost responses: {lost}");
        for (fault, _, _) in Fault::ALL {
            let scratch = Scratch::new("kernel");
            let root = scratch.root();
            drop(Broken::create(&root, *fault).expect("a new directory"));
            let open = || -> Arc<dyn Destination> {
                Arc::new(Broken::open(&root, *fault).expect("the directory opens"))
            };
            let observe =
                |id: OperationId| held_under(&root, *fault, id).expect("the directory reads");
            let seen = dispatched(&open, &observe, lost);
            if seen == all_confirmed() {
                println!("  {fault:?}: as over the in-memory adapter");
            } else {
                if !lost {
                    departing.push(*fault);
                }
                println!("  {fault:?}: {seen:?}");
            }
        }
    }
    println!(
        "{} variants, {} depart with every response received: {departing:?}",
        Fault::ALL.len(),
        departing.len()
    );
    assert_eq!(
        departing, DEPARTING,
        "the variants that depart with every response received"
    );
}
