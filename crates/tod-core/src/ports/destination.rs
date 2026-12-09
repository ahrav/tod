use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::port_error::{PortError, PortErrorKind};
use crate::records::{
    CompartmentId, ContentHash, DestinationId, EffectKind, Operation, OperationId, Receipt,
    ScopeId, Serves, SubjectId, TaskId, Timestamp,
};

/// Both methods key on `operation.id`: a destination holds at most one write for each operation id.
pub trait Destination: Send + Sync {
    /// `deliver` writes `payload` under the operation id and returns the write's receipt. When the id already
    /// holds a write, `deliver` keeps that write and returns its receipt.
    fn deliver(&self, operation: &Operation, payload: &[u8]) -> Result<Receipt, PortError>;

    /// `lookup` returns the receipt of the write held under the operation id, or `None` when the id holds none.
    fn lookup(&self, operation: &Operation) -> Result<Option<Receipt>, PortError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Write {
    operation: OperationId,
    payload: Vec<u8>,
    receipt: Receipt,
}

impl Write {
    #[must_use]
    pub const fn operation_id(&self) -> OperationId {
        self.operation
    }

    #[must_use]
    pub fn payload(&self) -> &[u8] {
        &self.payload
    }

    #[must_use]
    pub const fn receipt(&self) -> &Receipt {
        &self.receipt
    }
}

#[derive(Debug, Default)]
struct State {
    writes: Vec<(DestinationId, Write)>,
    sends: Vec<(DestinationId, OperationId)>,
    lose_next_response: bool,
    drop_next_request: bool,
}

/// `InMemoryDestination` retains the first write for each `operation.id` across all destination ids.
#[derive(Debug, Default)]
pub struct InMemoryDestination {
    state: Mutex<State>,
}

impl InMemoryDestination {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The next `deliver` call returns [`PortErrorKind::OutcomeUnknown`]. It retains the write unless
    /// `drop_next_request` is also set.
    pub fn lose_next_response(&self) {
        self.lock().lose_next_response = true;
    }

    /// The next `deliver` call records the send, leaves the stored writes unchanged, and returns the same error
    /// as a lost response.
    pub fn drop_next_request(&self) {
        self.lock().drop_next_request = true;
    }

    /// `writes` lists the writes held for `destination`, one for each operation id, in the order they landed.
    #[must_use]
    pub fn writes(&self, destination: &DestinationId) -> Vec<Write> {
        let state = self.lock();
        let held = state.writes.iter().filter(|(to, _)| to == destination);
        held.map(|(_, write)| write.clone()).collect()
    }

    /// `sends` lists the operation id of every `deliver` call to `destination`, in call order, lost and dropped
    /// calls included.
    #[must_use]
    pub fn sends(&self, destination: &DestinationId) -> Vec<OperationId> {
        let state = self.lock();
        let sent = state.sends.iter().filter(|(to, _)| to == destination);
        sent.map(|(_, operation)| *operation).collect()
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn outcome_unknown() -> PortError {
    let detail = "the destination's response was not received";
    PortError::new(PortErrorKind::OutcomeUnknown, detail)
}

fn held(writes: &[(DestinationId, Write)], operation: OperationId) -> Option<&Write> {
    let mut held = writes.iter().map(|(_, write)| write);
    held.find(|write| write.operation == operation)
}

impl Destination for InMemoryDestination {
    fn deliver(&self, operation: &Operation, payload: &[u8]) -> Result<Receipt, PortError> {
        let mut state = self.lock();
        state
            .sends
            .push((operation.destination.clone(), operation.id));
        let lost = std::mem::take(&mut state.lose_next_response);
        if std::mem::take(&mut state.drop_next_request) {
            return Err(outcome_unknown());
        }
        let receipt = if let Some(write) = held(&state.writes, operation.id) {
            write.receipt.clone()
        } else {
            let text = format!("receipt-{}", state.writes.len() + 1);
            let receipt = Receipt::new(&text)
                .map_err(|error| PortError::new(PortErrorKind::Refused, &error.to_string()))?;
            let write = Write {
                operation: operation.id,
                payload: payload.to_vec(),
                receipt: receipt.clone(),
            };
            state.writes.push((operation.destination.clone(), write));
            receipt
        };
        if lost {
            return Err(outcome_unknown());
        }
        Ok(receipt)
    }

    fn lookup(&self, operation: &Operation) -> Result<Option<Receipt>, PortError> {
        let state = self.lock();
        Ok(held(&state.writes, operation.id).map(|write| write.receipt.clone()))
    }
}

/// `conformance` delivers to `to` under operation ids it derives from `run`, so a caller over a shared adapter
/// passes a fresh `run` for each call. `conformance` panics on the first `deliver` or `lookup` error, receipt
/// mismatch, or unexpected lookup result.
pub fn conformance(destination: &dyn Destination, to: &DestinationId, run: u64) {
    let at = Timestamp::from_millis(0);
    let draw = |n: u16| (u128::from(run) << 16) | u128::from(n);
    let scope = ScopeId::mint(at, draw(1));
    let compartment = CompartmentId::of(scope);
    let kind = EffectKind::new("conformance").expect("a valid label");
    let operation = |n: u16, payload: &[u8]| {
        let serves = Serves::Finding(SubjectId::mint(at, draw(n)));
        let id = OperationId::derive(compartment, serves, &kind, to);
        let task = TaskId::mint(at, draw(n));
        let hash = ContentHash::of(payload);
        Operation::new(id, task, hash, to.clone(), scope, compartment, at)
    };
    let lookup = |operation: &Operation| destination.lookup(operation).expect("lookup answers");
    let (wording, new_wording) = (&b"first wording"[..], &b"second wording"[..]);
    let (first, second, unsent) = (
        operation(2, wording),
        operation(3, wording),
        operation(4, wording),
    );
    let mut reworded = first.clone();
    reworded.payload_hash = ContentHash::of(new_wording);

    assert_eq!(lookup(&first), None, "an unsent key is absent");
    let receipt = destination
        .deliver(&first, wording)
        .expect("deliver answers");
    assert_eq!(
        lookup(&first),
        Some(receipt.clone()),
        "lookup finds the write"
    );
    assert_eq!(
        destination.deliver(&reworded, new_wording),
        Ok(receipt.clone()),
        "one key delivered twice holds one write and one receipt"
    );
    assert_eq!(
        lookup(&first),
        Some(receipt.clone()),
        "lookup finds the one write"
    );

    let other = destination
        .deliver(&second, wording)
        .expect("deliver answers");
    assert_ne!(other, receipt, "two keys hold two writes with two receipts");
    assert_eq!(lookup(&second), Some(other), "lookup finds each write");
    assert_eq!(
        lookup(&first),
        Some(receipt),
        "a second key leaves the first"
    );
    assert_eq!(lookup(&unsent), None, "an unsent key is still absent");
}
