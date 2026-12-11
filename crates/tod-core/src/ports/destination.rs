use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::port_error::{PortError, PortErrorKind};
use crate::records::{
    CompartmentId, ContentHash, DestinationId, EffectKind, Operation, OperationId, OperationState,
    Receipt, ScopeId, Serves, SubjectId, TaskId, Timestamp,
};

/// Both methods key on `operation.id`: a destination holds at most one write for each operation id, also when two
/// `deliver` calls for one id overlap. The caller must supply an `operation.id` derived with
/// [`OperationId::derive`] for `operation.destination`.
pub trait Destination: Send + Sync {
    /// On success, `deliver` writes `payload` under the operation id and returns the write's receipt. When the id
    /// already holds a write, a successful `deliver` keeps that write and returns its receipt. The caller passes as
    /// `payload` the bytes that `operation.payload_hash` names.
    ///
    /// # Errors
    ///
    /// [`PortErrorKind::OutcomeUnknown`] means the write may or may not be held. After it, the caller uses
    /// `lookup` to check whether the destination holds a write for `operation.id`.
    fn deliver(&self, operation: &Operation, payload: &[u8]) -> Result<Receipt, PortError>;

    /// `lookup` returns the receipt of the write held under the operation id, or `None` when the id holds none.
    fn lookup(&self, operation: &Operation) -> Result<Option<Receipt>, PortError>;
}

/// A destination holds each `Write` for a specific operation.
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

/// `InMemoryDestination` retains the first write for each `operation.id`, one write for an id across all
/// destination ids. A `deliver` or `lookup` whose record names another destination than the one that holds the id's
/// write panics, after `deliver` has recorded the send and consumed every armed shot: such a record breaks the
/// caller's rule of [`Destination`]. A `deliver` whose payload's [`ContentHash`] differs from the record's
/// `payload_hash` panics at the same point, since it breaks the caller's other rule of [`Destination::deliver`].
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
    /// `drop_next_request` is also set. A call that breaks a caller's rule, by a payload that differs from its
    /// `payload_hash` or a record that names another destination than the one holding the id's write, uses up
    /// the shot, writes nothing and panics, as the type's doc says.
    pub fn lose_next_response(&self) {
        self.lock().lose_next_response = true;
    }

    /// The next `deliver` call records the send, leaves the stored writes unchanged, and returns the same error
    /// as a lost response. A call that breaks a caller's rule, by a payload that differs from its
    /// `payload_hash` or a record that names another destination than the one holding the id's write, uses up
    /// the shot and panics, as the type's doc says.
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

fn held<'a>(writes: &'a [(DestinationId, Write)], operation: &Operation) -> Option<&'a Write> {
    let (to, write) = writes
        .iter()
        .find(|(_, write)| write.operation == operation.id)?;
    assert!(
        *to == operation.destination,
        "the operation id holds a write at another destination than the record names"
    );
    Some(write)
}

impl Destination for InMemoryDestination {
    fn deliver(&self, operation: &Operation, payload: &[u8]) -> Result<Receipt, PortError> {
        let named = ContentHash::of(payload) == operation.payload_hash;
        let mut state = self.lock();
        state
            .sends
            .push((operation.destination.clone(), operation.id));
        let lost = std::mem::take(&mut state.lose_next_response);
        let dropped = std::mem::take(&mut state.drop_next_request);
        assert!(
            named,
            "the payload differs from the bytes the operation's payload_hash names"
        );
        let held = held(&state.writes, operation).map(|write| write.receipt.clone());
        if dropped {
            return Err(outcome_unknown());
        }
        let receipt = if let Some(receipt) = held {
            receipt
        } else {
            let text = format!("receipt-{}", state.writes.len() + 1);
            let receipt = Receipt::new(&text).expect("receipt-<n> stays within the receipt bound");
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
        Ok(held(&state.writes, operation).map(|write| write.receipt.clone()))
    }
}

/// `conformance` delivers the caller's two distinct `payloads` to `to` under operation ids it derives from `run`,
/// so a caller over a shared adapter passes a fresh `run` for each call. `observe` reads the payloads for an
/// operation id directly from the destination under test. The suite runs sequentially and panics at the first
/// `deliver` or `lookup` result or held payload that departs from the rules of [`Destination`].
pub fn conformance(
    destination: &dyn Destination,
    to: &DestinationId,
    payloads: [&[u8]; 2],
    observe: &dyn Fn(OperationId) -> Vec<Vec<u8>>,
    run: u64,
) {
    let [wording, new_wording] = payloads;
    assert_ne!(
        wording, new_wording,
        "the caller passes two distinct payloads"
    );
    let at = Timestamp::from_millis(0);
    let draw = |n: u16| (u128::from(run) << 16) | u128::from(n);
    let scope = ScopeId::mint(at, draw(1)).expect("time 0 lies inside the id range");
    let compartment = CompartmentId::of(scope);
    let serves =
        Serves::Finding(SubjectId::mint(at, draw(2)).expect("time 0 lies inside the id range"));
    let operation = |kind: &str, task: TaskId, payload: &[u8]| {
        let kind = EffectKind::new(kind).expect("a valid label");
        let id = OperationId::derive(compartment, task, serves, &kind, to);
        let hash = ContentHash::of(payload);
        let mut operation = Operation::new(id, task, hash, to.clone(), scope, compartment, at);
        operation.state = OperationState::Dispatched;
        operation
    };
    let task = TaskId::mint(at, draw(3)).expect("time 0 lies inside the id range");
    let (first, second, unsent) = (
        operation("conformance-first", task, wording),
        operation("conformance-second", task, wording),
        operation("conformance-unsent", task, wording),
    );
    let mut reworded = first.clone();
    reworded.task = TaskId::mint(at, draw(4)).expect("time 0 lies inside the id range");
    reworded.payload_hash = ContentHash::of(new_wording);
    let mut reconciled = first.clone();
    reconciled.state = OperationState::Unknown;
    let lookup = |operation: &Operation| destination.lookup(operation).expect("lookup answers");
    let held = |operation: &Operation| observe(operation.id);

    assert_eq!(lookup(&first), None, "an unsent key is absent");
    let receipt = destination
        .deliver(&first, wording)
        .expect("deliver answers");
    assert_eq!(
        lookup(&first),
        Some(receipt.clone()),
        "lookup finds the write"
    );
    assert_eq!(held(&first), [wording], "the destination holds the write");
    assert_eq!(
        lookup(&second),
        None,
        "another key of the same task is absent"
    );
    for record in [&reworded, &reconciled] {
        assert_eq!(
            lookup(record),
            Some(receipt.clone()),
            "lookup finds the write from any record with its id"
        );
    }
    assert_eq!(
        destination.deliver(&reworded, new_wording),
        Ok(receipt.clone()),
        "one key delivered twice holds one write and one receipt"
    );
    assert_eq!(
        held(&first),
        [wording],
        "a second delivery keeps the first write"
    );

    let other = destination
        .deliver(&second, wording)
        .expect("deliver answers");
    assert_eq!(lookup(&second), Some(other), "lookup finds each write");
    assert_eq!(held(&second), [wording], "a second key holds its own write");
    assert_eq!(
        lookup(&first),
        Some(receipt),
        "a second key leaves the first"
    );
    assert_eq!(
        held(&first),
        [wording],
        "a second key leaves the first write"
    );
    assert_eq!(lookup(&unsent), None, "an unsent key is still absent");
    assert!(held(&unsent).is_empty(), "an unsent key holds no write");
}
