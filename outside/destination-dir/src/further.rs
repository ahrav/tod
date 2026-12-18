//! Each case requires two handles to the same destination store.

use std::sync::Barrier;
use std::sync::atomic::{AtomicUsize, Ordering};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::destination::Destination;
use tod_core::records::{
    CompartmentId, ContentHash, DestinationId, EffectKind, Operation, OperationId, OperationState,
    Receipt, ScopeId, Serves, SubjectId, TaskId, Timestamp,
};

pub type Observe<'a> = &'a dyn Fn(OperationId) -> Vec<Vec<u8>>;
pub type Case = fn(&dyn Destination, &dyn Destination, &DestinationId, Observe<'_>, u64);

pub const CASES: &[(&str, Case)] = &[
    ("longer", longer),
    ("long", long),
    ("empty", empty),
    ("time", time),
    ("many", many),
    ("apart", apart),
    ("stays", stays),
];

pub fn all(
    destination: &dyn Destination,
    other: &dyn Destination,
    to: &DestinationId,
    observe: Observe<'_>,
    run: u64,
) {
    for (_, case) in CASES {
        case(destination, other, to, observe, run);
    }
}

struct Records<'a> {
    to: &'a DestinationId,
    kind: EffectKind,
    scope: ScopeId,
    task: TaskId,
    run: u64,
}

const MINT: &str = "time 0 lies inside the id range";

impl<'a> Records<'a> {
    fn new(to: &'a DestinationId, kind: &str, run: u64) -> Self {
        let at = Timestamp::from_millis(0);
        let draw = |n: u128| (u128::from(run) << 32) | n;
        Self {
            to,
            kind: EffectKind::new(kind).expect("a valid label"),
            scope: ScopeId::mint(at, draw(0)).expect(MINT),
            task: TaskId::mint(at, draw(1)).expect(MINT),
            run,
        }
    }

    fn record(&self, n: u32, payload: &[u8]) -> Operation {
        let at = Timestamp::from_millis(0);
        let draw = (u128::from(self.run) << 32) | (u128::from(n) + 2);
        let serves = Serves::Finding(SubjectId::mint(at, draw).expect(MINT));
        let compartment = CompartmentId::of(self.scope);
        let id = OperationId::derive(compartment, self.task, serves, &self.kind, self.to);
        let hash = ContentHash::of(payload);
        let mut operation = Operation::new(
            id,
            self.task,
            hash,
            self.to.clone(),
            self.scope,
            compartment,
            at,
        );
        operation.state = OperationState::Dispatched;
        operation
    }
}

fn reworded(record: &Operation, payload: &[u8]) -> Operation {
    let mut record = record.clone();
    record.payload_hash = ContentHash::of(payload);
    record
}

fn lookup(handle: &dyn Destination, record: &Operation) -> Option<Receipt> {
    handle.lookup(record).expect("lookup answers")
}

fn bytes(length: usize, salt: u8) -> Vec<u8> {
    (0..length).map(|at| (at % 251) as u8 ^ salt).collect()
}

/// After `Refused` or `Unavailable` from the one delivery under a fresh id, the id holds no write.
fn took_no_effect(
    error: &PortError,
    handle: &dyn Destination,
    record: &Operation,
    observe: Observe<'_>,
    what: &str,
) {
    let kind = error.kind();
    if matches!(kind, PortErrorKind::Refused | PortErrorKind::Unavailable) {
        let found = lookup(handle, record);
        assert_eq!(
            found, None,
            "after a delivery of {what} answered {kind}, lookup finds no write"
        );
        let held = observe(record.id).len();
        assert_eq!(
            held, 0,
            "after a delivery of {what} answered {kind}, the destination holds no write"
        );
    }
}

/// Runs `work` for each index below `count` on a thread of its own, all released together, and runs
/// `meanwhile` on the calling thread before it joins them. A worker waits for its permit until every worker is
/// spawned, so a failed spawn ends the round with no call of `work`.
fn together<T: Send>(
    count: usize,
    work: &(dyn Fn(usize) -> T + Sync),
    meanwhile: &dyn Fn(),
) -> Vec<T> {
    let barrier = Barrier::new(count);
    let released = AtomicUsize::new(0);
    std::thread::scope(|threads| {
        let mut permits = Vec::with_capacity(count);
        let mut running = Vec::with_capacity(count);
        for index in 0..count {
            let (permit, start) = std::sync::mpsc::channel::<()>();
            let (barrier, released) = (&barrier, &released);
            running.push(threads.spawn(move || {
                start.recv().ok()?;
                barrier.wait();
                released.fetch_add(1, Ordering::SeqCst);
                while released.load(Ordering::SeqCst) < count {
                    std::thread::yield_now();
                }
                Some(work(index))
            }));
            permits.push(permit);
        }
        for permit in permits {
            permit
                .send(())
                .expect("a spawned worker waits for its permit");
        }
        meanwhile();
        let joined = running.into_iter().map(|thread| {
            let worked = thread
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
            worked.expect("every worker got its permit")
        });
        joined.collect()
    })
}

/// A payload of 200,000 bytes under a fresh id is found, held whole and kept at a second delivery.
pub fn long(
    destination: &dyn Destination,
    other: &dyn Destination,
    to: &DestinationId,
    observe: Observe<'_>,
    run: u64,
) {
    let records = Records::new(to, "further-long", run);
    let payload = bytes(200_000, 0);
    let record = records.record(0, &payload);
    assert_eq!(lookup(other, &record), None, "an unsent key is absent");
    match destination.deliver(&record, &payload) {
        Ok(receipt) => {
            let found = lookup(other, &record);
            assert_eq!(
                found,
                Some(receipt.clone()),
                "lookup finds a write of 200,000 bytes"
            );
            let held = observe(record.id);
            let lengths: Vec<usize> = held.iter().map(Vec::len).collect();
            assert!(
                held == [payload.clone()],
                "the destination holds a write of 200,000 bytes whole: {lengths:?}"
            );
            let mut retry = payload.clone();
            retry[199_999] ^= 1;
            let again = other.deliver(&reworded(&record, &retry), &retry);
            assert_eq!(
                again,
                Ok(receipt),
                "a second delivery of 200,000 bytes returns the first receipt"
            );
            assert!(
                observe(record.id) == [payload],
                "a second delivery of 200,000 bytes keeps the first write"
            );
        }
        Err(error) => took_no_effect(&error, other, &record, observe, "200,000 bytes"),
    }
}

/// A payload of no bytes under a fresh id is a held write: found, observed and kept at a second delivery.
pub fn empty(
    destination: &dyn Destination,
    other: &dyn Destination,
    to: &DestinationId,
    observe: Observe<'_>,
    run: u64,
) {
    let records = Records::new(to, "further-empty", run);
    let record = records.record(0, b"");
    assert_eq!(lookup(other, &record), None, "an unsent key is absent");
    match destination.deliver(&record, b"") {
        Ok(receipt) => {
            let found = lookup(other, &record);
            assert_eq!(
                found,
                Some(receipt.clone()),
                "lookup finds a write of no bytes"
            );
            assert_eq!(
                observe(record.id),
                [Vec::<u8>::new()],
                "the destination holds a write of no bytes"
            );
            let retry = b"bytes behind a write of none";
            let again = other.deliver(&reworded(&record, retry), retry);
            assert_eq!(
                again,
                Ok(receipt),
                "a delivery under a held write of no bytes returns its receipt"
            );
            assert_eq!(
                observe(record.id),
                [Vec::<u8>::new()],
                "a delivery under a held write of no bytes keeps it"
            );
        }
        Err(error) => took_no_effect(&error, other, &record, observe, "no bytes"),
    }
}

/// A second delivery keeps the held write whether its payload is longer or shorter than the held one.
pub fn longer(
    destination: &dyn Destination,
    other: &dyn Destination,
    to: &DestinationId,
    observe: Observe<'_>,
    run: u64,
) {
    let records = Records::new(to, "further-longer", run);
    let (short, long) = (
        b"short".as_slice(),
        b"a longer wording of the same action".as_slice(),
    );
    for (n, (held, retry)) in [(short, long), (long, short)].into_iter().enumerate() {
        let record = records.record(n as u32, held);
        let receipt = destination.deliver(&record, held).expect("deliver answers");
        for handle in [destination, other] {
            let again = handle.deliver(&reworded(&record, retry), retry);
            let rule = "a delivery of another length under a held id";
            assert_eq!(
                again,
                Ok(receipt.clone()),
                "{rule} returns the held receipt"
            );
            assert_eq!(observe(record.id), [held], "{rule} keeps the held write");
        }
    }
}

/// A record with the id and another creation time finds the write and keeps it at a delivery.
pub fn time(
    destination: &dyn Destination,
    other: &dyn Destination,
    to: &DestinationId,
    observe: Observe<'_>,
    run: u64,
) {
    let records = Records::new(to, "further-time", run);
    let payload = b"one action recorded at two times";
    let record = records.record(0, payload);
    let receipt = destination
        .deliver(&record, payload)
        .expect("deliver answers");
    let mut later = record.clone();
    later.created_at = Timestamp::from_millis(86_400_000);
    let rule = "a record with the id and another creation time";
    for handle in [destination, other] {
        assert_eq!(
            lookup(handle, &later),
            Some(receipt.clone()),
            "lookup finds the write from {rule}"
        );
        let again = handle.deliver(&later, payload);
        assert_eq!(
            again,
            Ok(receipt.clone()),
            "a delivery from {rule} returns the held receipt"
        );
        assert_eq!(
            observe(record.id),
            [payload],
            "a delivery from {rule} keeps one write"
        );
    }
}

/// The count of ids of the case `many`.
pub const MANY: u32 = 1_000;

/// Each of `MANY` ids is absent before its delivery and found behind all of them, through the handle that did
/// not deliver it.
pub fn many(
    destination: &dyn Destination,
    other: &dyn Destination,
    to: &DestinationId,
    observe: Observe<'_>,
    run: u64,
) {
    let records = Records::new(to, "further-many", run);
    let payload = |n: u32| format!("payload {n} of {MANY}").into_bytes();
    let handles = [destination, other];
    let mut receipts = Vec::with_capacity(MANY as usize);
    for n in 0..MANY {
        let record = records.record(n, &payload(n));
        let (writer, reader) = (handles[n as usize % 2], handles[(n as usize + 1) % 2]);
        assert_eq!(
            lookup(reader, &record),
            None,
            "id {n} of {MANY} is absent before its delivery"
        );
        receipts.push(
            writer
                .deliver(&record, &payload(n))
                .expect("deliver answers"),
        );
    }
    for (n, receipt) in (0..MANY).zip(receipts) {
        let record = records.record(n, &payload(n));
        let found = lookup(handles[(n as usize + 1) % 2], &record);
        assert_eq!(
            found,
            Some(receipt),
            "id {n} of {MANY} is found behind {MANY} deliveries"
        );
        if n % 50 == 0 || n == MANY - 1 {
            let held = observe(record.id);
            assert_eq!(
                held,
                [payload(n)],
                "id {n} of {MANY} holds its own write behind {MANY} deliveries"
            );
        }
    }
}

/// Eight ids delivered at once, four on each handle, each hold their own write. Twelve rounds.
pub fn apart(
    destination: &dyn Destination,
    other: &dyn Destination,
    to: &DestinationId,
    observe: Observe<'_>,
    run: u64,
) {
    const WORKERS: u32 = 8;
    let records = Records::new(to, "further-apart", run);
    let handles = [destination, other];
    for round in 0..12 {
        let sent: Vec<(Operation, Vec<u8>)> = (0..WORKERS)
            .map(|worker| {
                let payload = bytes(2_000, (round * WORKERS + worker) as u8);
                (records.record(round * WORKERS + worker, &payload), payload)
            })
            .collect();
        let deliver = |worker: usize| handles[worker % 2].deliver(&sent[worker].0, &sent[worker].1);
        let receipts = together(WORKERS as usize, &deliver, &|| {});
        for (worker, ((record, payload), receipt)) in sent.iter().zip(receipts).enumerate() {
            let receipt = receipt.expect("deliver answers");
            let found = lookup(handles[(worker + 1) % 2], record);
            let rule = format!("each of {WORKERS} ids delivered at once");
            assert_eq!(
                found,
                Some(receipt),
                "{rule} is found (round {round}, worker {worker})"
            );
            let held = observe(record.id);
            let lengths: Vec<usize> = held.iter().map(Vec::len).collect();
            assert!(
                held == [payload.clone()],
                "{rule} holds its own write (round {round}, worker {worker}): {lengths:?}"
            );
        }
    }
}

/// The first write the destination shows under an id stays the id's write. Two deliveries under one id start
/// together, one of 5 bytes and one of 2 MiB; the caller reads the id's payloads until it sees a write, and
/// again behind both deliveries. Twelve rounds: the two payloads on two handles, either way, and on one handle.
pub fn stays(
    destination: &dyn Destination,
    other: &dyn Destination,
    to: &DestinationId,
    observe: Observe<'_>,
    run: u64,
) {
    let records = Records::new(to, "further-stays", run);
    let handles = [destination, other];
    let (small, large) = (b"small".to_vec(), bytes(2 << 20, 7));
    for round in 0..12 {
        let (quick, slow) = [(0, 1), (1, 0), (0, 0)][round as usize % 3];
        let record = records.record(round, &small);
        let sent = [
            (record.clone(), &small, quick),
            (reworded(&record, &large), &large, slow),
        ];
        let deliver = |worker: usize| {
            let (record, payload, handle) = &sent[worker];
            handles[*handle].deliver(record, payload)
        };
        let first = std::cell::RefCell::new(Vec::new());
        let watch = || {
            let start = std::time::Instant::now();
            while first.borrow().is_empty() {
                assert!(
                    start.elapsed().as_secs() < 60,
                    "a delivery shows its write within 60 seconds"
                );
                *first.borrow_mut() = observe(record.id);
                std::thread::yield_now();
            }
        };
        let receipts = together(2, &deliver, &watch);
        let quick = receipts[0].clone().expect("deliver answers");
        if let Ok(slow) = &receipts[1] {
            assert_eq!(
                &quick, slow,
                "two deliveries under one id at once get one receipt (round {round})"
            );
        }
        let lengths = |held: &[Vec<u8>]| held.iter().map(Vec::len).collect::<Vec<usize>>();
        let (first, last) = (first.into_inner(), observe(record.id));
        assert!(
            first == last && last.len() == 1,
            "the first write a destination shows under an id stays the id's one write (round {round}): lengths {:?}, then {:?}",
            lengths(&first),
            lengths(&last)
        );
    }
}

/// A write stands across the handles of one store: `open` gives a new handle on the store, the case drops each
/// handle before it takes the next, and every id delivered through an earlier handle is found, held and kept
/// through each later one. A caller over a store that lives in one value passes that value's handle each time.
pub fn across_opens(
    open: &dyn Fn() -> Box<dyn Destination>,
    to: &DestinationId,
    observe: Observe<'_>,
    run: u64,
) {
    let records = Records::new(to, "further-opens", run);
    let payload = |n: u32| format!("the write of open {n}").into_bytes();
    let mut receipts: Vec<Receipt> = Vec::new();
    for n in 0..4 {
        let handle = open();
        for (earlier, receipt) in (0..n).zip(&receipts) {
            let record = records.record(earlier, &payload(earlier));
            let rule = format!("the write of open {earlier} behind open {n}");
            assert_eq!(
                lookup(&*handle, &record),
                Some(receipt.clone()),
                "lookup finds {rule}"
            );
            assert_eq!(
                observe(record.id),
                [payload(earlier)],
                "the destination holds {rule}"
            );
            let retry = payload(n + 100);
            let again = handle.deliver(&reworded(&record, &retry), &retry);
            assert_eq!(
                again,
                Ok(receipt.clone()),
                "a delivery keeps the receipt of {rule}"
            );
            assert_eq!(
                observe(record.id),
                [payload(earlier)],
                "a delivery keeps {rule}"
            );
        }
        let record = records.record(n, &payload(n));
        assert_eq!(lookup(&*handle, &record), None, "an unsent key is absent");
        receipts.push(
            handle
                .deliver(&record, &payload(n))
                .expect("deliver answers"),
        );
    }
}
