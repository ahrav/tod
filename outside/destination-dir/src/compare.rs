use std::collections::HashMap;
use std::path::{Path, PathBuf};

use tod_core::ports::destination::{Destination, InMemoryDestination};
use tod_core::records::{DestinationId, OperationId, Receipt};

use crate::{DirDestination, Durability};

pub trait Subject {
    fn handle(&self, index: usize) -> &dyn Destination;
    fn reopen(&mut self);
    fn held(&self, id: OperationId) -> Vec<Vec<u8>>;
}

#[derive(Debug)]
pub struct Directory {
    root: PathBuf,
    durability: Durability,
    handles: Vec<DirDestination>,
}

impl Directory {
    #[must_use]
    pub fn create(root: &Path, durability: Durability) -> Self {
        let first = DirDestination::create(root, durability).expect("a new directory");
        let second = DirDestination::open(root, durability).expect("the directory opens");
        Self {
            root: root.to_owned(),
            durability,
            handles: vec![first, second],
        }
    }
}

impl Subject for Directory {
    fn handle(&self, index: usize) -> &dyn Destination {
        &self.handles[index]
    }

    fn reopen(&mut self) {
        self.handles.clear();
        for _ in 0..2 {
            self.handles.push(
                DirDestination::open(&self.root, self.durability).expect("the directory opens"),
            );
        }
    }

    fn held(&self, id: OperationId) -> Vec<Vec<u8>> {
        crate::held(&self.root, id).expect("the directory reads")
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Counts {
    pub deliveries: u64,
    pub lookups: u64,
    pub reopens: u64,
    pub differing: u64,
}

impl Counts {
    pub fn add(&mut self, other: Counts) {
        self.deliveries += other.deliveries;
        self.lookups += other.lookups;
        self.reopens += other.reopens;
        self.differing += other.differing;
    }
}

/// Subject and reference receipts may differ. For each `OperationId`, each side must match its own first
/// `Receipt`.
#[derive(Default)]
struct Pairs(HashMap<OperationId, (Receipt, Receipt)>);

impl Pairs {
    fn agree(&mut self, id: OperationId, subject: &Receipt, reference: &Receipt) -> bool {
        let pair = self
            .0
            .entry(id)
            .or_insert_with(|| (subject.clone(), reference.clone()));
        pair.0 == *subject && pair.1 == *reference
    }
}

fn reference_held(
    reference: &InMemoryDestination,
    to: &DestinationId,
    id: OperationId,
) -> Vec<Vec<u8>> {
    let writes = reference.writes(to);
    let held = writes.iter().filter(|write| write.operation_id() == id);
    held.map(|write| write.payload().to_vec()).collect()
}

fn lengths(held: &[Vec<u8>]) -> Vec<usize> {
    held.iter().map(Vec::len).collect()
}

fn short(answer: &impl std::fmt::Debug) -> String {
    format!("{answer:?}").chars().take(120).collect()
}

use tod_core::port_error::PortError;

use crate::sequence::{Call, Sequence};

fn same_delivery(
    pairs: &mut Pairs,
    id: OperationId,
    subject: &Result<Receipt, PortError>,
    reference: &Result<Receipt, PortError>,
) -> bool {
    match (subject, reference) {
        (Ok(subject), Ok(reference)) => pairs.agree(id, subject, reference),
        (Err(subject), Err(reference)) => subject.kind() == reference.kind(),
        _ => false,
    }
}

fn same_lookup(
    pairs: &mut Pairs,
    id: OperationId,
    subject: &Result<Option<Receipt>, PortError>,
    reference: &Result<Option<Receipt>, PortError>,
) -> bool {
    match (subject, reference) {
        (Ok(Some(subject)), Ok(Some(reference))) => pairs.agree(id, subject, reference),
        (Ok(None), Ok(None)) => true,
        (Err(subject), Err(reference)) => subject.kind() == reference.kind(),
        _ => false,
    }
}

/// Runs `sequence` over `subject` and over a new `InMemoryDestination`. It compares each pair of answers, the
/// payloads each side holds for the id behind each delivery, and those of every operation at the end. It
/// returns the counts and one line for each difference.
pub fn run(sequence: &Sequence, subject: &mut dyn Subject) -> (Counts, Vec<String>) {
    let reference = InMemoryDestination::new();
    let mut pairs = Pairs::default();
    let mut counts = Counts::default();
    let mut differences = Vec::new();
    for (at, call) in sequence.calls.iter().enumerate() {
        match call {
            Call::Deliver {
                record,
                payload,
                handle,
            } => {
                counts.deliveries += 1;
                let bytes = &sequence.payloads[*payload];
                let ours = subject.handle(*handle).deliver(record, bytes);
                let theirs = reference.deliver(record, bytes);
                if !same_delivery(&mut pairs, record.id, &ours, &theirs) {
                    let length = bytes.len();
                    differences.push(format!(
                        "call {at}, deliver of {length} bytes: {} against {}",
                        short(&ours),
                        short(&theirs)
                    ));
                }
                let held = subject.held(record.id);
                let expected = reference_held(&reference, &record.destination, record.id);
                if held != expected {
                    differences.push(format!(
                        "call {at}, held behind a delivery: lengths {:?} against {:?}",
                        lengths(&held),
                        lengths(&expected)
                    ));
                }
            }
            Call::Lookup { record, handle } => {
                counts.lookups += 1;
                let ours = subject.handle(*handle).lookup(record);
                let theirs = reference.lookup(record);
                if !same_lookup(&mut pairs, record.id, &ours, &theirs) {
                    differences.push(format!(
                        "call {at}, lookup: {} against {}",
                        short(&ours),
                        short(&theirs)
                    ));
                }
            }
            Call::Reopen => {
                counts.reopens += 1;
                subject.reopen();
            }
        }
    }
    for (to, id) in &sequence.operations {
        let held = subject.held(*id);
        let expected = reference_held(&reference, to, *id);
        if held != expected {
            differences.push(format!(
                "at the end, held: lengths {:?} against {:?}",
                lengths(&held),
                lengths(&expected)
            ));
        }
    }
    counts.differing = differences.len() as u64;
    (counts, differences)
}
