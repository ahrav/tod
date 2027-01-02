use std::panic::resume_unwind;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::port_error::{PortError, PortErrorKind};
use crate::records::{
    CompartmentId, ContentHash, DestinationId, EffectKind, Operation, OperationId, OperationState,
    Receipt, ScopeId, Serves, SubjectId, TaskId, Timestamp,
};

/// Both methods key on `operation.id`: a destination holds at most one write for each operation id. Within one
/// destination store, for as long as it holds the write, every `deliver` under one id leaves that one held write,
/// and every successful `deliver` under the id returns its receipt, across callers, handles and overlapping calls.
/// A store releases no write: the caller reads a `None` from `lookup` as a write that never landed and can deliver
/// again, so a released write would let one id take a second write. A store with a retention period is outside
/// this contract until the port states a retention window. The caller must supply an `operation.id` derived with
/// [`OperationId::derive`] for `operation.destination`. The key rule holds within one destination store, so it
/// binds the workers of one destination id only where the host's wiring gives every one of them that one store.
pub trait Destination: Send + Sync {
    /// On success, `deliver` writes `payload` under the operation id and returns the write's receipt. When the id
    /// already holds a write, a successful `deliver` keeps that write and returns its receipt, whatever task the
    /// record names and whatever valid payload it carries. The caller passes as `payload` the bytes that
    /// `operation.payload_hash` names.
    ///
    /// # Errors
    ///
    /// [`PortErrorKind::OutcomeUnknown`] means the write may or may not be held. After it, the caller uses
    /// `lookup` to check whether the destination holds a write for `operation.id`. Even while the store holds the
    /// write, `deliver` can return a `PortError`, including `OutcomeUnknown` or `Unavailable`.
    fn deliver(&self, operation: &Operation, payload: &[u8]) -> Result<Receipt, PortError>;

    /// `lookup` returns the receipt of the write held under the operation id, or `None` when the id holds none
    /// at the time of the call.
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
/// caller's rule of [`Destination`].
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
        let mut state = self.lock();
        state
            .sends
            .push((operation.destination.clone(), operation.id));
        let lost = std::mem::take(&mut state.lose_next_response);
        let dropped = std::mem::take(&mut state.drop_next_request);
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
        lookup(&first),
        Some(receipt.clone()),
        "lookup finds the one write"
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

/// `conformance_shared` races deliveries for each of these operation ids.
pub const OVERLAPPED_IDS: u16 = 32;
/// `conformance_shared` runs this many delivering threads on each handle for one id.
pub const THREADS_PER_HANDLE: usize = 4;

/// `conformance_shared` runs the key rule of [`Destination`] across two handles, `destination` and `other`, of
/// one destination store: a caller over one shared value passes it twice. It derives its operation ids from
/// `run`, so the caller passes a `run` it gave to no other suite call over that destination. `observe` reads the
/// payloads the destination itself holds for an id. The caller passes two distinct `payloads` and a destination
/// that accepts both with no fault armed; the suite leaves its writes in the destination.
///
/// In sequence, `other` finds no write under an id, `destination` delivers one, and `other` finds it and keeps it
/// on its own delivery. For each of [`OVERLAPPED_IDS`] operation ids, [`THREADS_PER_HANDLE`] threads on each
/// handle race to deliver under that id. All the threads get the same receipt,
/// and the destination holds one write with one of the two payloads. The ids differ by subject, and the two
/// handles deliver records of two tasks that serve one finding.
///
/// Either payload can win a fresh race, so the final payload alone cannot distinguish a first write from a
/// replacement. Both handles retry the sequentially established write with different bytes from the original
/// so that a replacement by either handle is detectable.
///
/// # Panics
///
/// The suite panics on two equal payloads, on any error a port call returns, and at the first result that
/// departs from the rules of [`Destination`].
pub fn conformance_shared(
    destination: &dyn Destination,
    other: &dyn Destination,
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
    let mint = "time 0 lies inside the id range";
    let scope = ScopeId::mint(at, draw(0)).expect(mint);
    let compartment = CompartmentId::of(scope);
    let kind = EffectKind::new("conformance-shared").expect("a valid label");
    let tasks = [1, 2].map(|n| TaskId::mint(at, draw(n)).expect(mint));
    // The record each task's handle delivers for the finding `n`, carrying the hash of `payload`.
    let records = |n: u16, payload: &[u8]| {
        let subject = SubjectId::mint(at, draw(3 + n)).expect(mint);
        tasks.map(|task| {
            let serves = Serves::Finding(subject);
            let id = OperationId::derive(compartment, task, serves, &kind, to);
            let hash = ContentHash::of(payload);
            let mut operation = Operation::new(id, task, hash, to.clone(), scope, compartment, at);
            operation.state = OperationState::Dispatched;
            operation
        })
    };

    let [first, other_first] = records(0, wording);
    assert_eq!(
        first.id, other_first.id,
        "two tasks of one finding share the id"
    );
    let lookup = |handle: &dyn Destination, operation: &Operation| {
        handle.lookup(operation).expect("lookup answers")
    };
    assert_eq!(lookup(other, &other_first), None, "an unsent key is absent");
    let receipt = destination
        .deliver(&first, wording)
        .expect("deliver answers");
    assert_eq!(
        lookup(other, &other_first),
        Some(receipt.clone()),
        "the other handle finds the write"
    );
    let mut reworded = other_first;
    reworded.payload_hash = ContentHash::of(new_wording);
    assert_eq!(
        other.deliver(&reworded, new_wording),
        Ok(receipt.clone()),
        "the other handle's delivery under the id keeps the write and its receipt"
    );
    assert_eq!(observe(first.id), [wording], "one write under the id");

    let [reverse, other_reverse] = records(OVERLAPPED_IDS + 1, wording);
    assert_eq!(
        lookup(destination, &reverse),
        None,
        "an unsent key is absent"
    );
    let landed = other
        .deliver(&other_reverse, wording)
        .expect("deliver answers");
    assert_eq!(
        lookup(destination, &reverse),
        Some(landed),
        "the first handle finds the other's write"
    );
    assert_eq!(observe(reverse.id), [wording], "one write under the id");

    let handles = [destination, other];
    let count = handles.len() * THREADS_PER_HANDLE;
    for n in 0..=OVERLAPPED_IDS {
        let sent = [0, 1].map(|side| {
            let payload = if n == 0 {
                new_wording
            } else {
                payloads[(side + usize::from(n)) % 2]
            };
            (records(n, payload)[side].clone(), payload)
        });
        let id = sent[0].0.id;
        if n != 0 {
            assert!(
                observe(id).is_empty(),
                "fresh id {id:?} of round {n} holds no write before its race"
            );
        }
        let receipts = race(handles, &sent, &|_| {});
        assert!(
            receipts.iter().all(|receipt| *receipt == receipts[0]),
            "{count} overlapping deliveries under id {id:?} of round {n} get one receipt: {receipts:?}"
        );
        let held = observe(id);
        if n == 0 {
            assert_eq!(
                held,
                [wording],
                "concurrent retries keep the original payload"
            );
            assert_eq!(
                receipts[0], receipt,
                "concurrent retries return the original receipt"
            );
        } else {
            assert!(
                held.len() == 1 && payloads.contains(&held[0].as_slice()),
                "{count} overlapping deliveries under id {id:?} of round {n} hold one write of one payload: {held:?}"
            );
        }
        for (handle, (record, _)) in handles.into_iter().zip(&sent) {
            assert_eq!(
                lookup(handle, record),
                Some(receipts[0].clone()),
                "each handle finds the one write of round {n}"
            );
        }
    }
}

/// One round of `conformance_shared`: `THREADS_PER_HANDLE` workers on each handle deliver that handle's record
/// and payload of `sent`, and the round returns their receipts in spawn order. `spawning` runs before each spawn
/// with the zero-based spawn index.
fn race(
    handles: [&dyn Destination; 2],
    sent: &[(Operation, &[u8]); 2],
    spawning: &dyn Fn(usize),
) -> Vec<Receipt> {
    let count = handles.len() * THREADS_PER_HANDLE;
    let barrier = std::sync::Barrier::new(count);
    let released = AtomicUsize::new(0);
    std::thread::scope(|threads| {
        // Each worker waits for its permit until every worker is spawned. A failed spawn drops the permits,
        // and each waiting worker then returns without delivering.
        let mut permits = Vec::with_capacity(count);
        let mut running = Vec::with_capacity(count);
        for (handle, (record, payload)) in handles.into_iter().zip(sent) {
            for _ in 0..THREADS_PER_HANDLE {
                spawning(running.len());
                let (permit, start) = std::sync::mpsc::channel::<()>();
                let barrier = &barrier;
                let released = &released;
                running.push(threads.spawn(move || {
                    start.recv().ok()?;
                    barrier.wait();
                    // The `released` gate keeps every worker out of `deliver` until all workers have returned
                    // from `barrier.wait()`. Workers can resume at different times after the barrier opens, and
                    // the gate raises the chance that the two handles' deliveries overlap.
                    pass_together(released, count, std::thread::yield_now);
                    assert_eq!(released.load(Ordering::SeqCst), count, "every worker is in");
                    Some(handle.deliver(record, payload))
                }));
                permits.push(permit);
            }
        }
        assert_eq!(running.len(), count, "every counted worker is spawned");
        for permit in permits {
            permit
                .send(())
                .expect("a spawned worker waits for its permit");
        }
        let joined = running.into_iter().map(|thread| {
            let delivered = thread.join().unwrap_or_else(|panic| resume_unwind(panic));
            delivered
                .expect("every worker got its permit")
                .expect("deliver answers")
        });
        joined.collect()
    })
}

fn pass_together(released: &AtomicUsize, count: usize, mut pause: impl FnMut()) {
    released.fetch_add(1, Ordering::SeqCst);
    while released.load(Ordering::SeqCst) < count {
        pause();
    }
}

#[cfg(test)]
mod tests {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::Arc;
    use std::time::Duration;

    use super::*;

    /// An in-memory destination that counts the `deliver` calls it forwards.
    #[derive(Default)]
    struct Counting {
        store: InMemoryDestination,
        delivered: AtomicUsize,
    }

    impl Destination for Counting {
        fn deliver(&self, operation: &Operation, payload: &[u8]) -> Result<Receipt, PortError> {
            self.delivered.fetch_add(1, Ordering::SeqCst);
            self.store.deliver(operation, payload)
        }

        fn lookup(&self, operation: &Operation) -> Result<Option<Receipt>, PortError> {
            self.store.lookup(operation)
        }
    }

    fn tracker() -> DestinationId {
        DestinationId::new("tracker").expect("a valid destination")
    }

    /// The same record and payload for both handles of one round.
    fn sent() -> [(Operation, &'static [u8]); 2] {
        let at = Timestamp::from_millis(0);
        let mint = "time 0 lies inside the id range";
        let scope = ScopeId::mint(at, 1).expect(mint);
        let compartment = CompartmentId::of(scope);
        let task = TaskId::mint(at, 2).expect(mint);
        let kind = EffectKind::new("race").expect("a valid label");
        let id = OperationId::derive(compartment, task, Serves::Goal, &kind, &tracker());
        let payload: &'static [u8] = b"race";
        let hash = ContentHash::of(payload);
        let operation = Operation::new(id, task, hash, tracker(), scope, compartment, at);
        [(operation.clone(), payload), (operation, payload)]
    }

    #[test]
    fn the_gate_pauses_while_a_caller_is_away_and_opens_once_all_are_in() {
        for (count, away) in [(2, 1), (3, 2)] {
            let released = AtomicUsize::new(0);
            let mut pauses = 0;
            pass_together(&released, count, || {
                pauses += 1;
                assert!(pauses <= away, "no pause follows the last caller");
                released.fetch_add(1, Ordering::SeqCst);
            });
            assert_eq!(pauses, away, "a pause for each caller that is away");
        }
    }

    #[test]
    fn a_failed_spawn_ends_the_round_before_any_delivery() {
        let counting = Arc::new(Counting::default());
        let racing = counting.clone();
        let (done, finished) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let handles: [&dyn Destination; 2] = [&*racing, &*racing];
            // The fifth spawn fails while the first four workers wait for their permits.
            let failing = |index: usize| assert_ne!(index, THREADS_PER_HANDLE, "the spawn fails");
            let aborted = catch_unwind(AssertUnwindSafe(|| race(handles, &sent(), &failing)));
            done.send(aborted.is_err())
                .expect("the test waits for the round");
        });
        let rule = "a failed spawn ends the round within the bound";
        let panicked = finished.recv_timeout(Duration::from_secs(60)).expect(rule);
        assert!(panicked, "a failed spawn panics the round");
        let delivered = counting.delivered.load(Ordering::SeqCst);
        assert_eq!(delivered, 0, "no worker of the aborted round delivers");
    }

    #[test]
    fn a_round_with_every_spawn_delivers_through_each_worker() {
        let counting = Counting::default();
        let receipts = race([&counting, &counting], &sent(), &|_| {});
        assert_eq!(
            receipts.len(),
            2 * THREADS_PER_HANDLE,
            "a receipt for each worker"
        );
        let rule = "the workers of one id get one receipt";
        assert!(
            receipts.iter().all(|receipt| *receipt == receipts[0]),
            "{rule}"
        );
        let delivered = counting.delivered.load(Ordering::SeqCst);
        assert_eq!(
            delivered,
            2 * THREADS_PER_HANDLE,
            "each worker delivers once"
        );
        assert_eq!(
            counting.store.writes(&tracker()).len(),
            1,
            "one write under the id"
        );
    }
}
