use std::sync::Arc;

use destination_dir::reopening::Reopening;
use destination_dir::scratch::Scratch;
use destination_dir::{DirDestination, Durability, further, held};
use tod_core::port_error::PortError;
use tod_core::ports::destination::{Destination, InMemoryDestination};
use tod_core::records::{DestinationId, Operation, OperationId, Receipt};

fn to(text: &str) -> DestinationId {
    DestinationId::new(text).expect("a valid destination")
}

struct Shared(Arc<InMemoryDestination>);

impl Destination for Shared {
    fn deliver(&self, operation: &Operation, payload: &[u8]) -> Result<Receipt, PortError> {
        self.0.deliver(operation, payload)
    }

    fn lookup(&self, operation: &Operation) -> Result<Option<Receipt>, PortError> {
        self.0.lookup(operation)
    }
}

#[test]
fn in_memory() {
    let store = Arc::new(InMemoryDestination::new());
    for (text, run) in [("tracker", 1), ("mail", 2), ("tracker", 3)] {
        let to = to(text);
        let observe = |id: OperationId| -> Vec<Vec<u8>> {
            let writes = store.writes(&to);
            let held = writes.iter().filter(|write| write.operation_id() == id);
            held.map(|write| write.payload().to_vec()).collect()
        };
        further::all(&*store, &*store, &to, &observe, run);
        let open = || -> Box<dyn Destination> { Box::new(Shared(store.clone())) };
        further::across_opens(&open, &to, &observe, run);
    }
}

fn directory(durability: Durability) {
    let scratch = Scratch::new("further");
    let root = scratch.root();
    let first = DirDestination::create(&root, durability).expect("a new directory");
    let second = DirDestination::open(&root, durability).expect("the directory opens");
    let each = Reopening::new(&root, durability);
    let observe = |id: OperationId| held(&root, id).expect("the directory reads");
    let open = || -> Box<dyn Destination> {
        Box::new(DirDestination::open(&root, durability).expect("the directory opens"))
    };
    further::all(&first, &first, &to("tracker"), &observe, 1);
    further::all(&first, &second, &to("mail"), &observe, 2);
    further::all(&each, &second, &to("tracker"), &observe, 3);
    further::across_opens(&open, &to("tracker"), &observe, 4);
}

#[test]
fn directory_with_no_sync() {
    directory(Durability::None);
}

#[test]
fn directory_synced() {
    directory(Durability::Full);
}
