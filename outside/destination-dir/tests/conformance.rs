//! The port's two suites over the directory destination, in the arrangements a store that outlives its
//! process has: one handle, two handles on one directory, a new handle for each call, and the same directory
//! again behind a new open.

use destination_dir::reopening::Reopening;
use destination_dir::scratch::Scratch;
use destination_dir::{DirDestination, Durability, held};
use tod_core::ports::destination::{Destination, conformance, conformance_shared};
use tod_core::records::{DestinationId, OperationId};

/// The payloads of the core's own case.
const PAYLOADS: [&[u8]; 2] = [b"first\0\xff wording\r\n", b"second wording"];

fn to(text: &str) -> DestinationId {
    DestinationId::new(text).expect("a valid destination")
}

/// Both suites over `first` and `second` for the tracker, the mail and the tracker again, each under a run of
/// its own from `base`, as the core's case orders them.
fn suites(first: &dyn Destination, second: &dyn Destination, root: &std::path::Path, base: u64) {
    let observe = |id: OperationId| held(root, id).expect("the directory reads");
    for (text, run) in [("tracker", 1), ("mail", 3), ("tracker", 5)] {
        conformance(first, &to(text), PAYLOADS, &observe, base + run);
        conformance_shared(first, second, &to(text), PAYLOADS, &observe, base + run + 1);
    }
}

fn arrangements(durability: Durability) {
    let scratch = Scratch::new("conformance");
    let root = scratch.root();
    let one = DirDestination::create(&root, durability).expect("a new directory");
    suites(&one, &one, &root, 0);
    let other = DirDestination::open(&root, durability).expect("the directory opens");
    suites(&one, &other, &root, 10);
    drop((one, other));
    let again = DirDestination::open(&root, durability).expect("the directory opens");
    let peer = DirDestination::open(&root, durability).expect("the directory opens");
    suites(&again, &peer, &root, 20);
    let reopening = Reopening::new(&root, durability);
    suites(&reopening, &reopening, &root, 30);
    suites(&reopening, &again, &root, 40);
}

#[test]
fn directory_synced() {
    arrangements(Durability::Full);
}

#[test]
fn directory_with_no_sync() {
    arrangements(Durability::None);
}
