//! The kernel's `intake` verb over the adapter and over each variant of it: how many of 80 pushed deliveries
//! reach the record store as events, and what the kernel's calls answer.
//!
//! A kernel over a reader's handle takes in from the source ahead of its first push. A producer's handle pushes
//! 40 deliveries and the kernel takes in until a call consumes nothing or fails. The producer pushes 20 more and
//! the kernel takes in again. Then a second kernel over a new open of the log, with the same record store,
//! takes in 20 more.

use std::collections::BTreeMap;
use std::sync::Arc;

use intake_log::mutant::{Mutant, Rule};
use intake_log::scratch::Scratch;
use intake_log::{Durability, IntakeLog};
use tod_core::ports::intake::{Arrival, COMMIT_BOUND, Intake};
use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::{
    Authority, Budget, CompartmentId, ContentHash, Cost, DeliveryKey, EventKind, Key, Position,
    Scope, ScopeId, SourceCursor, SourceId, SubjectId, Timestamp, WorkerId,
};
use tod_kernel::{Kernel, KernelError};

const START: u64 = 1_000_000;
const PUSHES: usize = 80;

fn at() -> Timestamp {
    Timestamp::from_millis(START)
}

/// The delivery `n`: a key of its own, 100 bytes long for every tenth; one of two kinds; 0 to 3 subjects out of
/// rising order; a payload of 0, 300 or 8 bytes.
fn numbered(n: usize) -> Arrival {
    let key = match n % 10 {
        0 => format!("k-{n}-{}", "x".repeat(100)),
        _ => format!("k-{n}"),
    };
    let kind = ["feed.a", "feed.b"][n % 2];
    let subjects = (0..n % 4)
        .rev()
        .map(|draw| SubjectId::mint(at(), draw as u128).expect("a time inside the id range"))
        .collect();
    let payload = match n % 7 {
        0 => Vec::new(),
        1 => vec![n as u8; 300],
        _ => (n as u64).to_le_bytes().to_vec(),
    };
    Arrival::new(
        DeliveryKey::new(&key).expect("a valid key"),
        EventKind::new(kind).expect("a valid label"),
        subjects,
        payload,
    )
}

struct World {
    ports: InMemoryPorts,
    source: SourceId,
}

impl World {
    /// The in-memory ports with one scope and one registered source.
    fn new() -> Self {
        let ports = InMemoryPorts::new(7);
        ports.record_store().set(at());
        ports.clock().set(at());
        let scope = ScopeId::mint(at(), 1).expect("a time inside the id range");
        let compartment = CompartmentId::of(scope);
        let authority = Authority::empty().with_read(compartment);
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
        Self { ports, source }
    }

    fn kernel(&self, intake: IntakeLog, draw: u128) -> Kernel {
        let mut wired = self.ports.ports();
        wired.intake = Arc::new(intake);
        Kernel::new(
            wired,
            WorkerId::mint(at(), draw).expect("a time inside the id range"),
        )
    }
}

/// What the kernel's calls made of the pushes.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Taken {
    /// The pushed deliveries that stand as events, by their number.
    stored: BTreeMap<usize, bool>,
    /// The stored events whose kind, subjects or payload hash differ from the pushed arrival's.
    altered: usize,
    /// The events stored under a key that no push took.
    strange: usize,
    duplicates: usize,
    /// The errors that ended a round of calls, in order.
    errors: Vec<KernelError>,
}

impl World {
    /// `take_in` calls `intake` with the commit bound until a call consumes nothing or fails.
    fn take_in(&self, kernel: &Kernel, taken: &mut Taken) {
        let pushed: BTreeMap<String, usize> = (1..=PUSHES)
            .map(|n| (numbered(n).key().as_str().to_owned(), n))
            .collect();
        for _ in 0..40 {
            let outcome = match kernel.intake(&self.source, COMMIT_BOUND) {
                Ok(outcome) => outcome,
                Err(error) => {
                    taken.errors.push(error);
                    return;
                }
            };
            taken.duplicates += outcome.duplicates;
            if outcome.stored.is_empty() && outcome.duplicates == 0 {
                return;
            }
            for id in outcome.stored {
                let row = self.ports.record_store().get(&Key::Event(id));
                let Ok(Some(row)) = row else {
                    panic!("a stored event reads back");
                };
                let Record::Event(event) = row.record() else {
                    panic!("an event under an event's key");
                };
                let Some(n) = pushed.get(event.delivery_id.key().as_str()) else {
                    taken.strange += 1;
                    continue;
                };
                let arrival = numbered(*n);
                let same = event.kind == *arrival.kind()
                    && event.subjects == arrival.subjects()
                    && event.payload_hash == ContentHash::of(arrival.payload());
                taken.altered += usize::from(!same);
                taken.stored.insert(*n, same);
            }
        }
        panic!("forty calls of intake end a round");
    }
}

/// The four rounds over the adapter, or over the variant `mutant` of it, and the count of deliveries that a
/// read of the source from the start still returns at the end.
fn rounds(mutant: Option<Mutant>) -> (Taken, usize) {
    let scratch = Scratch::new("kernel");
    drop(IntakeLog::create(&scratch.log(), 0, Durability::Unsynced).expect("a new log"));
    let open = || {
        match mutant {
            Some(mutant) => IntakeLog::open_broken(&scratch.log(), Durability::Unsynced, mutant),
            None => IntakeLog::open(&scratch.log(), Durability::Unsynced),
        }
        .expect("the log")
    };
    let world = World::new();
    let producer = open();
    let push = |from: usize, to: usize| {
        for n in from..=to {
            let _ = producer.push(&world.source, numbered(n));
        }
    };
    let mut taken = Taken::default();
    let first = world.kernel(open(), 2);
    world.take_in(&first, &mut taken);
    push(1, 40);
    world.take_in(&first, &mut taken);
    push(41, 60);
    world.take_in(&first, &mut taken);
    drop(first);
    let second = world.kernel(open(), 3);
    push(61, PUSHES);
    world.take_in(&second, &mut taken);
    let left = producer
        .read(&world.source, Position::START, usize::MAX)
        .map_or(0, |batch| batch.arrivals().len());
    (taken, left)
}

#[test]
fn the_kernel_takes_in_every_delivery_over_the_adapter() {
    let (taken, left) = rounds(None);
    assert_eq!(
        taken.stored.len(),
        PUSHES,
        "every pushed delivery stands as an event"
    );
    assert_eq!((taken.altered, taken.strange, taken.duplicates), (0, 0, 0));
    assert_eq!(taken.errors, [], "no call fails");
    assert_eq!(left, 0, "every delivery is acknowledged");
}

/// Prints, for each variant, the events of the 80 pushes that the kernel stored and the errors of its calls.
#[test]
fn the_kernel_over_each_variant() {
    let mut silent = Vec::new();
    for mutant in Mutant::ALL {
        let (taken, left) = rounds(Some(*mutant));
        let lost = PUSHES - taken.stored.len();
        println!(
            "{:?} {}: {} of {PUSHES} stored, {} altered, {} under no pushed key, {} duplicates, {left} left unacknowledged, errors {:?}",
            mutant.rule(),
            mutant.name(),
            taken.stored.len(),
            taken.altered,
            taken.strange,
            taken.duplicates,
            taken.errors
        );
        let wrong = lost > 0 || taken.altered > 0 || taken.strange > 0;
        if wrong && taken.errors.is_empty() && !matches!(mutant.rule(), Rule::Legal) {
            silent.push(*mutant);
        }
    }
    println!(
        "{} variants lose or alter a delivery with no error of a call: {silent:?}",
        silent.len()
    );
}

/// Two variants that the port's suite passes in every arrangement lose deliveries under the kernel.
#[test]
fn two_variants_the_suite_passes_lose_deliveries_under_the_kernel() {
    let (skips, left) = rounds(Some(Mutant::SkipsEveryEighth));
    assert_eq!(
        (skips.stored.len(), skips.errors.len(), left),
        (70, 0, 0),
        "ten deliveries are acknowledged unread and no call fails"
    );
    let (restarts, left) = rounds(Some(Mutant::RestartsWhenDrained));
    assert_eq!(
        (restarts.stored.len(), &restarts.errors[..], left),
        (40, &[KernelError::SourceUnreadable][..], 0),
        "forty deliveries are acknowledged unread behind one refused read"
    );
}
