//! The directory adapter must return each original payload under the hash recorded by `Kernel::intake`.

use std::sync::Arc;

use blob_dir::defaults::DefaultBodies;
use blob_dir::scratch::Scratch;
use blob_dir::{DirBlobStore, Durability};
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::intake::{Arrival, COMMIT_BOUND};
use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::{
    Authority, Budget, CompartmentId, ContentHash, Cost, DeliveryKey, EventKind, Key, Scope,
    ScopeId, SourceCursor, SourceId, Timestamp, WorkerId,
};
use tod_kernel::{Kernel, KernelError};

const PUSHES: usize = 80;

fn at() -> Timestamp {
    Timestamp::from_millis(1_000_000)
}

fn payload(n: usize) -> Vec<u8> {
    match n % 10 {
        0 => Vec::new(),
        3 => vec![n.to_le_bytes()[0]; 100_000 + n],
        5 => b"a payload that eight deliveries share".to_vec(),
        _ => format!("payload {n}").into_bytes(),
    }
}

fn numbered(n: usize) -> Arrival {
    Arrival::new(
        DeliveryKey::new(&format!("k-{n}")).expect("a valid key"),
        EventKind::new("feed.a").expect("a valid label"),
        Vec::new(),
        payload(n),
    )
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Taken {
    events: usize,
    other_hash: usize,
    missing: usize,
    not_the_payload: usize,
    errors: Vec<KernelError>,
}

fn take_in(blobs: Arc<dyn BlobStore>) -> Taken {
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
    for n in 1..=PUSHES {
        let _ = ports.intake().push(&source, numbered(n));
    }
    let mut wired = ports.ports();
    wired.blob_store = Arc::clone(&blobs);
    let worker = WorkerId::mint(at(), 2).expect("a time inside the id range");
    let kernel = Kernel::new(wired, worker);

    let mut taken = Taken::default();
    for _ in 0..40 {
        let outcome = match kernel.intake(&source, COMMIT_BOUND) {
            Ok(outcome) => outcome,
            Err(error) => {
                taken.errors.push(error);
                break;
            }
        };
        if outcome.stored.is_empty() && outcome.duplicates == 0 {
            break;
        }
        for id in outcome.stored {
            let row = ports.record_store().get(&Key::Event(id));
            let Ok(Some(row)) = row else {
                panic!("a stored event reads back");
            };
            let Record::Event(event) = row.record() else {
                panic!("an event under an event's key");
            };
            let key = event.delivery_id.key().as_str();
            let n: usize = key[2..].parse().expect("a pushed key");
            taken.events += 1;
            taken.other_hash += usize::from(event.payload_hash != ContentHash::of(&payload(n)));
            match blobs.get(compartment, &event.payload_hash) {
                Ok(Some(bytes)) if bytes == payload(n) => {}
                Ok(None) => taken.missing += 1,
                _ => taken.not_the_payload += 1,
            }
        }
    }
    taken
}

fn all_taken() -> Taken {
    Taken {
        events: PUSHES,
        ..Taken::default()
    }
}

#[test]
fn the_kernel_stores_every_payload_over_the_adapter() {
    for durability in [Durability::Full, Durability::NoSync] {
        let scratch = Scratch::new("kernel");
        let store = DirBlobStore::new(scratch.path().join("root"), durability);
        assert_eq!(take_in(Arc::new(store)), all_taken());
    }
}

#[test]
fn the_kernel_stores_every_payload_over_the_default_bodies() {
    let scratch = Scratch::new("kernel");
    let store = DirBlobStore::new(scratch.path().join("root"), Durability::NoSync);
    assert_eq!(take_in(Arc::new(DefaultBodies(store))), all_taken());
}

#[cfg(feature = "mutants")]
mod variants {
    use std::sync::Arc;

    use blob_dir::Durability;
    use blob_dir::broken::{Broken, Mutant};
    use blob_dir::scratch::Scratch;

    use super::{PUSHES, Taken, take_in};

    fn over(mutant: Mutant) -> Taken {
        let scratch = Scratch::new("kernel");
        let root = scratch.path().join("root");
        take_in(Arc::new(Broken::new(root, Durability::NoSync, mutant)))
    }

    #[test]
    fn the_kernel_over_each_variant() {
        let mut silent = Vec::new();
        for mutant in Mutant::ALL {
            let taken = over(*mutant);
            println!(
                "{:?} {}: {} of {PUSHES} events, {} under another payload's hash, {} payloads missing, {} read as an error or as other bytes, errors {:?}",
                mutant.rule(),
                mutant.name(),
                taken.events,
                taken.other_hash,
                taken.missing,
                taken.not_the_payload,
                taken.errors
            );
            let harmed = taken.other_hash + taken.missing + taken.not_the_payload > 0;
            if harmed && taken.errors.is_empty() {
                silent.push(mutant.name());
            }
        }
        println!(
            "{} variants leave an event whose payload is missing, reads as an error or as other bytes, or is another's, with no failed call: {silent:?}",
            silent.len()
        );
    }

    #[test]
    fn three_variants_that_the_suite_passes_leave_events_whose_payload_the_store_lacks() {
        let events = |missing, other_hash, not_the_payload| Taken {
            events: PUSHES,
            other_hash,
            missing,
            not_the_payload,
            errors: Vec::new(),
        };
        assert_eq!(over(Mutant::BatchStoresUpTo16), events(25, 0, 0));
        assert_eq!(over(Mutant::BatchCutsAt4096), events(0, 0, 8));
        assert_eq!(over(Mutant::BatchOrdersByIndexText), events(0, 68, 68));
    }
}
