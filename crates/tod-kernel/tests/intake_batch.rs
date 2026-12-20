//! `Batches` captures the source's pending-event count at entry to `put_batch` so tests can check commit
//! ordering. A failed or miscounted batch of a call's first chunk fails the call before any record commits. See
//! `docs/decisions/226-a-chunk-s-new-payloads-are-stored-by-one-batch-put.md`.
//! A repeated delivery stores its event's lost payload again; see
//! `docs/decisions/407-a-repeat-of-a-delivery-puts-its-event-s-lost-payload-again.md`.

mod support;

#[path = "support/p5_model.rs"]
#[allow(
    dead_code,
    reason = "the model path's support serves its own cases too"
)]
mod p5_model;

use std::sync::{Arc, Mutex};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::{BlobStore, BoundedBlob, InMemoryBlobStore};
use tod_core::ports::intake::{Arrival, COMMIT_BOUND};
use tod_core::ports::record_store::{
    CommitError, DueIndex, InMemoryRecordStore, IndexEntry, PageLimit, PendingSummary, Record,
    RecordKind, RecordStore, Transaction, Versioned,
};
use tod_core::ports::wiring::Ports;
use tod_core::records::{
    CompartmentId, ContentHash, CorrelationId, DeliveryId, DeliveryKey, EventId, EventKind,
    EventStatus, Key, MAX_BODY_LEN, ScopeId, SourceCursor, SourceId, SubjectId, TaskId, Timestamp,
    WorkerId,
};
use tod_core::verbs::{Step, StepEnd};
use tod_kernel::{Kernel, KernelError};

use p5_model::Draws;
use support::{Hooked, Rig, STALE_AFTER_MS, START, arrival, locked, peer_put, wait_on};

const LOOKUP: Timestamp = Timestamp::from_millis(START + 500);

/// The store's time that the double sets at each batch, so an event dated behind the batch reads it.
const LATER: Timestamp = Timestamp::from_millis(START + 1_000);

/// The double's answer to a `put_batch` call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answer {
    Sound,
    Fail(PortErrorKind),
    /// The double stores every payload and answers one hash short.
    Short,
    /// The double stores every payload and answers one hash more.
    Long,
}

#[derive(Debug, PartialEq, Eq)]
enum Call {
    /// A batch's compartment, its payloads, and the count of the source's stored pending events at the call.
    Batch(CompartmentId, Vec<Vec<u8>>, usize),
    Put(CompartmentId, Vec<u8>),
    Get(CompartmentId, ContentHash),
    GetWithin(CompartmentId, ContentHash, u64),
}

struct Batches {
    inner: Arc<dyn BlobStore>,
    records: InMemoryRecordStore,
    source: SourceId,
    answer: Mutex<Answer>,
    presence: Mutex<Option<PortErrorKind>>,
    calls: Mutex<Vec<Call>>,
}

impl BlobStore for Batches {
    fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
        locked(&self.calls).push(Call::Put(compartment, bytes.to_vec()));
        self.inner.put(compartment, bytes)
    }

    fn get(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
    ) -> Result<Option<Vec<u8>>, PortError> {
        locked(&self.calls).push(Call::Get(compartment, *hash));
        self.inner.get(compartment, hash)
    }

    fn get_within(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
        bound: u64,
    ) -> Result<BoundedBlob, PortError> {
        locked(&self.calls).push(Call::GetWithin(compartment, *hash, bound));
        if let Some(kind) = *locked(&self.presence) {
            return Err(PortError::new(kind, "a scripted read failure"));
        }
        self.inner.get_within(compartment, hash, bound)
    }

    fn put_batch(
        &self,
        compartment: CompartmentId,
        payloads: &[&[u8]],
    ) -> Result<Vec<ContentHash>, PortError> {
        let summary = self.records.pending_event_summary(&self.source);
        let held = summary.expect("the summary answers").count();
        let copies = payloads.iter().map(|bytes| bytes.to_vec()).collect();
        locked(&self.calls).push(Call::Batch(compartment, copies, held));
        self.records.set(LATER);
        let answer = *locked(&self.answer);
        if let Answer::Fail(kind) = answer {
            return Err(PortError::new(kind, "a scripted batch failure"));
        }
        let mut hashes = self.inner.put_batch(compartment, payloads)?;
        match answer {
            Answer::Short => drop(hashes.pop()),
            Answer::Long => hashes.push(ContentHash::of(b"a hash of no payload")),
            Answer::Sound | Answer::Fail(_) => {}
        }
        Ok(hashes)
    }
}

/// The source cursor routes payloads to a compartment outside `rig.scope`.
struct Fixture {
    rig: Rig,
    kernel: Kernel,
    store: Arc<Hooked>,
    batches: Arc<Batches>,
    draws: Arc<Draws>,
    compartment: CompartmentId,
}

fn fixture() -> Fixture {
    let rig = Rig::new();
    let elsewhere = ScopeId::mint(rig.at(), rig.draw()).unwrap();
    let compartment = CompartmentId::of(elsewhere);
    let cursor = SourceCursor::new(
        rig.source.clone(),
        STALE_AFTER_MS,
        rig.scope,
        compartment,
        rig.at(),
    );
    rig.put(Record::SourceCursor(cursor));
    let store = Hooked::over(rig.worker_store());
    let (mut ports, _) = rig.worker_ports();
    ports.record_store = store.clone();
    let draws = Draws::over(ports.entropy.clone());
    ports.entropy = draws.clone();
    let batches = Arc::new(Batches {
        inner: ports.blob_store.clone(),
        records: rig.worker_store(),
        source: rig.source.clone(),
        answer: Mutex::new(Answer::Sound),
        presence: Mutex::default(),
        calls: Mutex::default(),
    });
    ports.blob_store = batches.clone();
    let kernel = Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap());
    Fixture {
        rig,
        kernel,
        store,
        batches,
        draws,
        compartment,
    }
}

fn doubled(rig: &Rig, mut ports: Ports, inner: Arc<dyn BlobStore>) -> (Kernel, Arc<Batches>) {
    let batches = Arc::new(Batches {
        inner,
        records: rig.worker_store(),
        source: rig.source.clone(),
        answer: Mutex::new(Answer::Sound),
        presence: Mutex::default(),
        calls: Mutex::default(),
    });
    ports.blob_store = batches.clone();
    let kernel = Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap());
    (kernel, batches)
}

/// The kernel shares the rig's record store and starts with a separate, empty blob store.
fn over_empty_blobs(rig: &Rig) -> (Kernel, Arc<Batches>) {
    let (ports, _) = rig.worker_ports();
    doubled(rig, ports, Arc::new(InMemoryBlobStore::new()))
}

fn push(rig: &Rig, keys: &[&str]) {
    for key in keys {
        rig.ports.intake().push(&rig.source, arrival(key));
    }
}

fn carrying(key: &str, payload: &[u8]) -> Arrival {
    let kind = EventKind::new("build").unwrap();
    Arrival::new(
        DeliveryKey::new(key).unwrap(),
        kind,
        vec![],
        payload.to_vec(),
    )
}

/// The 16-byte subject ids alone exceed `MAX_BODY_LEN`, so `intake` refuses the arrival.
fn oversized(rig: &Rig, key: &str) -> Arrival {
    let subjects = (0..=MAX_BODY_LEN / 16)
        .map(|_| SubjectId::mint(rig.at(), rig.draw()).unwrap())
        .collect();
    let kind = EventKind::new("build").unwrap();
    Arrival::new(DeliveryKey::new(key).unwrap(), kind, subjects, key.into())
}

/// `arrival` uses the delivery key's bytes as the payload.
#[track_caller]
fn names_its_payload(rig: &Rig, id: EventId, at: CompartmentId) -> String {
    let event = rig.event(id);
    let key = event.delivery_id.key().as_str().to_owned();
    assert_eq!(
        event.payload_hash,
        ContentHash::of(key.as_bytes()),
        "the event of delivery {key} names its own payload's hash"
    );
    assert_eq!(
        event.compartment, at,
        "the event of delivery {key} names the cursor's compartment"
    );
    assert_eq!(
        event.created_at, LATER,
        "the event of delivery {key} is dated behind the batch"
    );
    key
}

#[test]
fn a_chunk_stores_its_pending_payloads_by_one_batch_ahead_of_its_commit() {
    let Fixture {
        rig,
        kernel,
        store,
        batches,
        compartment,
        ..
    } = fixture();
    assert_ne!(compartment, CompartmentId::of(rig.scope));
    let seen = Arc::new(Mutex::new(None));
    let (records, hooked, at_lookup) = (rig.worker_store(), Arc::clone(&store), Arc::clone(&seen));
    store.before_read(move || {
        records.set(LOOKUP);
        *locked(&at_lookup) = Some(hooked.lookups().len());
    });
    push(&rig, &["c", "a", "c", "b"]);
    let outcome = kernel
        .intake(&rig.source, 4)
        .expect("the one chunk commits");
    assert_eq!((outcome.stored.len(), outcome.duplicates), (3, 1));
    assert_eq!(
        *locked(&seen),
        Some(1),
        "the chunk's first delivery lookup moves the store's time"
    );
    let Record::SourceCursor(cursor) = rig
        .row(&Key::SourceCursor(rig.source.clone()))
        .into_record()
    else {
        panic!("a cursor under the cursor's key");
    };
    assert_eq!(
        cursor.checked_at,
        Some(rig.at()),
        "the chunk's check is dated by the store's reading ahead of the lookups"
    );
    let payloads = vec![b"c".to_vec(), b"a".to_vec(), b"b".to_vec()];
    assert_eq!(
        *locked(&batches.calls),
        vec![Call::Batch(compartment, payloads, 0)],
        "one batch of the three new payloads in arrival order into the cursor's compartment, ahead of every \
         stored event, and no other blob call"
    );
    let mut keys = Vec::new();
    for id in &outcome.stored {
        keys.push(names_its_payload(&rig, *id, compartment));
    }
    assert_eq!(
        keys,
        ["c", "a", "b"],
        "one event a distinct delivery, in the order the deliveries were first seen"
    );
    push(&rig, &["a", "c"]);
    let outcome = kernel
        .intake(&rig.source, 8)
        .expect("the repeats are taken");
    assert_eq!((outcome.stored.len(), outcome.duplicates), (0, 2));
    let read = |key: &str| Call::GetWithin(compartment, ContentHash::of(key.as_bytes()), 0);
    assert_eq!(
        locked(&batches.calls)[1..],
        [read("a"), read("c")],
        "a chunk of repeats alone makes one bounded read for each repeat and no write"
    );
    push(&rig, &["d"]);
    let outcome = kernel
        .intake(&rig.source, 8)
        .expect("the one new delivery is taken");
    assert_eq!((outcome.stored.len(), outcome.duplicates), (1, 0));
    assert_eq!(names_its_payload(&rig, outcome.stored[0], compartment), "d");
    push(&rig, &["a", "e", "f"]);
    let outcome = kernel
        .intake(&rig.source, 8)
        .expect("the two new deliveries behind a repeat are taken");
    assert_eq!((outcome.stored.len(), outcome.duplicates), (2, 1));
    let mut keys = Vec::new();
    for id in &outcome.stored {
        keys.push(names_its_payload(&rig, *id, compartment));
    }
    assert_eq!(
        keys,
        ["e", "f"],
        "one event a new delivery behind the repeat, in the order of the deliveries"
    );
    assert_eq!(
        locked(&batches.calls)[1..],
        [
            read("a"),
            read("c"),
            Call::Batch(compartment, vec![b"d".to_vec()], 3),
            read("a"),
            Call::Batch(compartment, vec![b"e".to_vec(), b"f".to_vec()], 4),
        ],
        "a chunk with one new payload is one batch of that payload, a chunk with a repeat ahead of two new \
         payloads is one batch of the two, and no chunk makes a single put"
    );
}

#[test]
fn a_full_chunk_is_one_batch_of_the_chunk_bounds_payloads_and_the_next_chunk_a_batch_of_its_own() {
    let Fixture {
        rig,
        kernel,
        batches,
        compartment,
        ..
    } = fixture();
    assert_eq!(COMMIT_BOUND, 30, "the caller's bound of a batch");
    let keys: Vec<String> = (0..=COMMIT_BOUND).map(|nth| format!("k{nth:02}")).collect();
    let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
    push(&rig, &keys);
    let outcome = kernel
        .intake(&rig.source, keys.len())
        .expect("the full chunk and the chunk of one commit");
    assert_eq!(
        (outcome.stored.len(), outcome.duplicates),
        (COMMIT_BOUND + 1, 0)
    );
    let mut named = Vec::new();
    for id in &outcome.stored {
        named.push(names_its_payload(&rig, *id, compartment));
    }
    named.sort();
    assert_eq!(named, keys, "one event a delivery");
    let payloads = |keys: &[&str]| -> Vec<Vec<u8>> {
        keys.iter().map(|key| key.as_bytes().to_vec()).collect()
    };
    assert_eq!(
        *locked(&batches.calls),
        vec![
            Call::Batch(compartment, payloads(&keys[..COMMIT_BOUND]), 0),
            Call::Batch(compartment, payloads(&keys[COMMIT_BOUND..]), COMMIT_BOUND),
        ],
        "a full chunk sends each of its payloads in one batch, and the chunk behind it sends its own behind the \
         full chunk's events"
    );
}

#[test]
fn a_plan_narrowed_behind_a_refused_arrival_sends_its_prefix_as_a_batch_of_its_own() {
    let Fixture {
        rig,
        kernel,
        batches,
        compartment,
        ..
    } = fixture();
    push(&rig, &["a", "b"]);
    rig.ports
        .intake()
        .push(&rig.source, oversized(&rig, "large"));
    push(&rig, &["c"]);
    let outcome = kernel
        .intake(&rig.source, 8)
        .expect("the prefix ahead of the refused arrival commits");
    assert_eq!((outcome.stored.len(), outcome.duplicates), (2, 0));
    let mut keys = Vec::new();
    for id in &outcome.stored {
        keys.push(names_its_payload(&rig, *id, compartment));
    }
    keys.sort();
    assert_eq!(keys, ["a", "b"], "one event a delivery of the prefix");
    let payloads = |keys: &[&str]| -> Vec<Vec<u8>> {
        keys.iter().map(|key| key.as_bytes().to_vec()).collect()
    };
    assert_eq!(
        *locked(&batches.calls),
        vec![
            Call::Batch(compartment, payloads(&["a", "b", "large", "c"]), 0),
            Call::Batch(compartment, payloads(&["a", "b"]), 0),
            Call::Batch(compartment, payloads(&["large", "c"]), 2),
        ],
        "the first plan sends every pending payload, the narrowed plan sends its prefix again ahead of every \
         stored event, and the plan at the refused head sends the rest behind the prefix's two events"
    );
}

#[test]
fn a_failed_or_miscounted_first_batch_fails_the_call_and_commits_no_record() {
    let failed = [
        PortErrorKind::Unavailable,
        PortErrorKind::Refused,
        PortErrorKind::OutcomeUnknown,
    ]
    .map(Answer::Fail);
    let answers = failed.into_iter().chain([Answer::Short, Answer::Long]);
    let chunks: [&[&str]; 2] = [&["a", "b", "c"], &["a"]];
    for (answer, keys) in answers.flat_map(|answer| chunks.map(|keys| (answer, keys))) {
        let pending = keys.len();
        let Fixture {
            rig,
            kernel,
            store,
            batches,
            draws,
            ..
        } = fixture();
        let cursor = Key::SourceCursor(rig.source.clone());
        let before = rig.row(&cursor);
        let acked = rig.ports.intake().acked(&rig.source);
        push(&rig, keys);
        *locked(&batches.answer) = answer;
        assert_eq!(
            kernel.intake(&rig.source, 8),
            Err(KernelError::Unavailable),
            "{answer:?} for {pending} pending: the call fails"
        );
        assert_eq!(
            store.clock_reads(),
            1,
            "{answer:?} for {pending} pending: the chunk's check is the call's one reading of the store's time"
        );
        assert_eq!(
            store.commit_attempts(),
            Vec::new(),
            "{answer:?} for {pending} pending: the call attempts no commit"
        );
        assert_eq!(
            locked(&batches.calls).len(),
            1,
            "{answer:?} for {pending} pending: one batch"
        );
        assert_eq!(
            draws.drawn(),
            0,
            "{answer:?} for {pending} pending: the failed batch draws no event id"
        );
        assert_eq!(
            kernel.pending_events(&rig.source),
            Ok(Vec::new()),
            "{answer:?} for {pending} pending: no event is stored"
        );
        assert_eq!(
            rig.ports.intake().acked(&rig.source),
            acked,
            "{answer:?} for {pending} pending: nothing is acknowledged"
        );
        assert_eq!(
            rig.row(&cursor),
            before,
            "{answer:?} for {pending} pending: the cursor's row is unchanged"
        );
        *locked(&batches.answer) = Answer::Sound;
        let outcome = kernel
            .intake(&rig.source, 8)
            .expect("a sound batch commits");
        assert_eq!(
            (outcome.stored.len(), outcome.duplicates),
            (pending, 0),
            "{answer:?} for {pending} pending: the next call stores each delivery"
        );
        assert_eq!(
            draws.drawn(),
            pending,
            "{answer:?} for {pending} pending: each event of the sound batch draws its id"
        );
        assert_eq!(
            kernel.pending_events(&rig.source).map(|ids| ids.len()),
            Ok(pending)
        );
    }
}

#[test]
fn a_lost_payload_comes_back_with_a_repeat_of_the_same_bytes_and_other_bytes_bring_nothing() {
    let rig = Rig::new();
    let lost = rig.take_in(arrival("goal"));
    let task = rig.kernel.bind(lost).unwrap().expect("a new task");
    let lease = rig.kernel.claim(task).unwrap();
    let (kernel, batches) = over_empty_blobs(&rig);
    let home = CompartmentId::of(rig.scope);
    let hash = ContentHash::of(b"goal");
    let event = rig.event(lost);
    assert_eq!((event.compartment, event.payload_hash), (home, hash));
    let row = rig.row(&Key::Event(lost));
    let read = || Call::GetWithin(home, hash, 0);
    let shared = rig.correlation();
    let step = || {
        let wait = wait_on(shared, START + 2_000);
        Step::new(vec![lost], vec![wait], vec![], StepEnd::Continue)
    };
    let kind = EventKind::new("build").unwrap();
    let key = DeliveryKey::new("goal").unwrap();
    let other = Arrival::new(key, kind, vec![], b"other bytes".to_vec());
    rig.ports.intake().push(&rig.source, other);
    let outcome = kernel.intake(&rig.source, 8).expect("the repeat is taken");
    assert_eq!((outcome.stored, outcome.duplicates), (Vec::new(), 1));
    assert_eq!(
        *locked(&batches.calls),
        [read()],
        "a repeat with other bytes is one bounded read of the event's payload and no batch"
    );
    assert_eq!(
        batches.inner.get(home, &hash),
        Ok(None),
        "the payload stays lost"
    );
    assert_eq!(
        rig.row(&Key::Event(lost)),
        row,
        "the repeat with other bytes leaves the event's row as it stood"
    );
    assert_eq!(rig.event_status(lost), EventStatus::Pending);
    assert_eq!(
        kernel.commit_step(&lease, step()),
        Err(KernelError::PayloadMissing)
    );
    assert_eq!(rig.event_status(lost), EventStatus::Pending);

    push(&rig, &["goal", "next"]);
    let outcome = kernel
        .intake(&rig.source, 8)
        .expect("the repeat and the new delivery are taken");
    assert_eq!(outcome.duplicates, 1);
    let [new] = outcome.stored[..] else {
        panic!("intake stored {:?} for one new delivery", outcome.stored);
    };
    assert_eq!(
        *locked(&batches.calls),
        [
            read(),
            Call::Get(home, hash),
            read(),
            Call::Batch(home, vec![b"next".to_vec(), b"goal".to_vec()], 1),
        ],
        "behind the guard's read, one bounded read and one batch of the new payload and then the lost one"
    );
    assert_eq!(rig.event(new).payload_hash, ContentHash::of(b"next"));
    assert_eq!(batches.inner.get(home, &hash), Ok(Some(b"goal".to_vec())));
    assert_eq!(
        rig.row(&Key::Event(lost)),
        row,
        "the repeat that puts the payload again leaves the event's row as it stood"
    );
    assert_eq!(kernel.commit_step(&lease, step()), Ok(()));
    assert_eq!(rig.event_status(lost), EventStatus::Handled);

    let handled = rig.row(&Key::Event(lost));
    let (kernel, batches) = over_empty_blobs(&rig);
    push(&rig, &["goal"]);
    let outcome = kernel
        .intake(&rig.source, 8)
        .expect("the repeat alone is taken");
    assert_eq!((outcome.stored, outcome.duplicates), (Vec::new(), 1));
    assert_eq!(
        *locked(&batches.calls),
        [read(), Call::Batch(home, vec![b"goal".to_vec()], 1)],
        "a chunk of the repeat alone of a handled event is one bounded read and one batch of the lost payload"
    );
    assert_eq!(batches.inner.get(home, &hash), Ok(Some(b"goal".to_vec())));
    assert_eq!(
        rig.row(&Key::Event(lost)),
        handled,
        "the handled event's row stands as it stood"
    );
}

#[test]
fn an_arrival_of_the_same_bytes_behind_one_of_other_bytes_in_one_read_puts_the_lost_payload_once() {
    let rig = Rig::new();
    let lost = rig.take_in(arrival("goal"));
    let (kernel, batches) = over_empty_blobs(&rig);
    let home = CompartmentId::of(rig.scope);
    let hash = ContentHash::of(b"goal");
    let row = rig.row(&Key::Event(lost));
    rig.ports
        .intake()
        .push(&rig.source, carrying("goal", b"other bytes"));
    push(&rig, &["goal", "goal"]);
    let last = rig
        .ports
        .intake()
        .push(&rig.source, carrying("goal", b"other bytes"));
    let outcome = kernel
        .intake(&rig.source, 4)
        .expect("the four repeats are taken");
    assert_eq!((outcome.stored, outcome.duplicates), (Vec::new(), 4));
    assert_eq!(
        *locked(&batches.calls),
        [
            Call::GetWithin(home, hash, 0),
            Call::Batch(home, vec![b"goal".to_vec()], 1),
        ],
        "one bounded read for the key, and one batch that writes the matching bytes once"
    );
    assert_eq!(batches.inner.get(home, &hash), Ok(Some(b"goal".to_vec())));
    assert_eq!(
        outcome.position, last,
        "the chunk reports the position of its last repeat"
    );
    assert_eq!(
        rig.ports.intake().acked(&rig.source),
        last,
        "the chunk is acknowledged through its last repeat"
    );
    assert_eq!(rig.row(&Key::Event(lost)), row);
}

#[test]
fn the_last_arrival_of_a_full_chunk_of_one_key_brings_the_lost_payload_back() {
    let rig = Rig::new();
    rig.take_in(arrival("goal"));
    let (kernel, batches) = over_empty_blobs(&rig);
    let home = CompartmentId::of(rig.scope);
    let hash = ContentHash::of(b"goal");
    for _ in 1..COMMIT_BOUND {
        rig.ports
            .intake()
            .push(&rig.source, carrying("goal", b"other bytes"));
    }
    let last = rig.ports.intake().push(&rig.source, arrival("goal"));
    let outcome = kernel
        .intake(&rig.source, COMMIT_BOUND)
        .expect("the full chunk of repeats is taken");
    assert_eq!(
        (outcome.stored, outcome.duplicates, outcome.position),
        (Vec::new(), COMMIT_BOUND, last)
    );
    assert_eq!(
        *locked(&batches.calls),
        [
            Call::GetWithin(home, hash, 0),
            Call::Batch(home, vec![b"goal".to_vec()], 1),
        ],
        "one bounded read for the key, and one batch of the bytes that the chunk's last arrival brings"
    );
    assert_eq!(batches.inner.get(home, &hash), Ok(Some(b"goal".to_vec())));
}

#[test]
fn each_lost_payload_of_one_read_comes_back_from_an_arrival_of_its_own_key_alone() {
    let rig = Rig::new();
    let ids = [rig.take_in(arrival("goal")), rig.take_in(arrival("next"))];
    let (kernel, batches) = over_empty_blobs(&rig);
    let home = CompartmentId::of(rig.scope);
    let (goal, next) = (ContentHash::of(b"goal"), ContentHash::of(b"next"));
    let rows = ids.map(|id| rig.row(&Key::Event(id)));
    let reads = || {
        [
            Call::GetWithin(home, goal, 0),
            Call::GetWithin(home, next, 0),
        ]
    };
    rig.ports
        .intake()
        .push(&rig.source, carrying("goal", b"other bytes"));
    let last = rig
        .ports
        .intake()
        .push(&rig.source, carrying("next", b"goal"));
    let outcome = kernel
        .intake(&rig.source, 2)
        .expect("the two repeats are taken");
    assert_eq!(
        (outcome.stored, outcome.duplicates, outcome.position),
        (Vec::new(), 2, last)
    );
    assert_eq!(
        *locked(&batches.calls),
        reads(),
        "the first payload's bytes under the second found key put nothing"
    );
    assert_eq!(batches.inner.get(home, &goal), Ok(None));
    assert_eq!(batches.inner.get(home, &next), Ok(None));

    rig.ports
        .intake()
        .push(&rig.source, carrying("goal", b"other bytes"));
    push(&rig, &["next", "goal"]);
    let outcome = kernel
        .intake(&rig.source, 3)
        .expect("the three repeats are taken");
    assert_eq!((outcome.stored, outcome.duplicates), (Vec::new(), 3));
    let mut calls = std::mem::take(&mut *locked(&batches.calls));
    let Some(Call::Batch(at, mut payloads, held)) = calls.pop() else {
        panic!("the second read made no batch: {calls:?}");
    };
    payloads.sort();
    assert_eq!(
        (at, payloads, held),
        (home, vec![b"goal".to_vec(), b"next".to_vec()], 2),
        "one batch writes each lost payload once"
    );
    let twice: Vec<Call> = reads().into_iter().chain(reads()).collect();
    assert_eq!(
        calls, twice,
        "each read makes one bounded read for each key"
    );
    assert_eq!(batches.inner.get(home, &goal), Ok(Some(b"goal".to_vec())));
    assert_eq!(batches.inner.get(home, &next), Ok(Some(b"next".to_vec())));
    assert_eq!(ids.map(|id| rig.row(&Key::Event(id))), rows);
}

#[test]
fn a_failed_or_miscounted_batch_of_a_lost_payload_fails_the_call_and_commits_no_record() {
    let failed = [
        PortErrorKind::Unavailable,
        PortErrorKind::Refused,
        PortErrorKind::OutcomeUnknown,
    ]
    .map(Answer::Fail);
    for answer in failed.into_iter().chain([Answer::Short, Answer::Long]) {
        let rig = Rig::new();
        rig.take_in(arrival("goal"));
        let (ports, records) = rig.worker_ports();
        let (kernel, batches) = doubled(&rig, ports, Arc::new(InMemoryBlobStore::new()));
        let home = CompartmentId::of(rig.scope);
        let hash = ContentHash::of(b"goal");
        let read = || Call::GetWithin(home, hash, 0);
        let put = || Call::Batch(home, vec![b"goal".to_vec()], 1);
        let cursor = Key::SourceCursor(rig.source.clone());
        let (before, acked) = (rig.row(&cursor), rig.ports.intake().acked(&rig.source));
        let last = rig.ports.intake().push(&rig.source, arrival("goal"));
        *locked(&batches.answer) = answer;
        assert_eq!(
            kernel.intake(&rig.source, 1),
            Err(KernelError::Unavailable),
            "{answer:?}: the call fails"
        );
        assert_eq!(
            *locked(&batches.calls),
            [read(), put()],
            "{answer:?}: one bounded read and one batch of the lost payload"
        );
        assert_eq!(
            records.commit_attempts(),
            Vec::new(),
            "{answer:?}: the call attempts no commit"
        );
        assert_eq!(
            rig.ports.intake().acked(&rig.source),
            acked,
            "{answer:?}: nothing is acknowledged"
        );
        assert_eq!(
            rig.row(&cursor),
            before,
            "{answer:?}: the cursor's row is unchanged"
        );
        *locked(&batches.answer) = Answer::Sound;
        let outcome = kernel.intake(&rig.source, 1).expect("a sound batch passes");
        assert_eq!(
            (outcome.stored, outcome.duplicates, outcome.position),
            (Vec::new(), 1, last),
            "{answer:?}: the repeat stays in the source and the next call takes it"
        );
        let mut again = vec![read(), put(), read()];
        if matches!(answer, Answer::Fail(_)) {
            again.push(put());
        }
        assert_eq!(
            *locked(&batches.calls),
            again,
            "{answer:?}: the next call reads the payload again and puts it where the failed batch stored nothing"
        );
        assert_eq!(
            rig.ports.intake().acked(&rig.source),
            last,
            "{answer:?}: the repeat is acknowledged"
        );
        assert_eq!(
            batches.inner.get(home, &hash),
            Ok(Some(b"goal".to_vec())),
            "{answer:?}: the payload stands"
        );
    }
}

#[test]
fn a_short_mixed_batch_keeps_both_deliveries_in_the_source() {
    let rig = Rig::new();
    rig.take_in(arrival("lost"));
    let (ports, records) = rig.worker_ports();
    let (kernel, batches) = doubled(&rig, ports, Arc::new(InMemoryBlobStore::new()));
    let cursor = Key::SourceCursor(rig.source.clone());
    let (before, acked) = (rig.row(&cursor), rig.ports.intake().acked(&rig.source));
    push(&rig, &["lost", "new"]);
    *locked(&batches.answer) = Answer::Short;
    assert_eq!(kernel.intake(&rig.source, 2), Err(KernelError::Unavailable));
    let home = CompartmentId::of(rig.scope);
    assert_eq!(
        *locked(&batches.calls),
        [
            Call::GetWithin(home, ContentHash::of(b"lost"), 0),
            Call::Batch(home, vec![b"new".to_vec(), b"lost".to_vec()], 1),
        ]
    );
    assert_eq!(records.commit_attempts(), []);
    assert_eq!(rig.row(&cursor), before);
    assert_eq!(rig.ports.intake().acked(&rig.source), acked);
    *locked(&batches.answer) = Answer::Sound;
    let outcome = kernel.intake(&rig.source, 2).unwrap();
    assert_eq!((outcome.stored.len(), outcome.duplicates), (1, 1));
}

#[test]
fn a_new_key_can_restore_another_events_payload_in_the_same_compartment() {
    let rig = Rig::new();
    let lost = rig.take_in(arrival("goal"));
    let task = rig.kernel.bind(lost).unwrap().unwrap();
    let lease = rig.kernel.claim(task).unwrap();
    let (kernel, _) = over_empty_blobs(&rig);
    let wait = wait_on(rig.correlation(), START + 2_000);
    let step = || Step::new(vec![lost], vec![wait.clone()], vec![], StepEnd::Continue);
    assert_eq!(
        kernel.commit_step(&lease, step()),
        Err(KernelError::PayloadMissing)
    );
    rig.ports
        .intake()
        .push(&rig.source, carrying("new", b"goal"));
    let outcome = kernel.intake(&rig.source, 1).unwrap();
    assert_eq!((outcome.stored.len(), outcome.duplicates), (1, 0));
    assert_eq!(kernel.commit_step(&lease, step()), Ok(()));
    assert_eq!(rig.event_status(lost), EventStatus::Handled);
}

#[test]
fn a_plan_that_runs_again_behind_a_put_reads_the_payload_present_and_batches_the_new_payload_alone()
{
    let rig = Rig::new();
    let lost = rig.take_in(arrival("goal"));
    let store = Hooked::over(rig.worker_store());
    let (mut ports, _) = rig.worker_ports();
    ports.record_store = store.clone();
    let (kernel, batches) = doubled(&rig, ports, Arc::new(InMemoryBlobStore::new()));
    let home = CompartmentId::of(rig.scope);
    let hash = ContentHash::of(b"goal");
    push(&rig, &["next", "goal"]);
    store.before_commit(peer_put(&rig, Record::Event(rig.event(lost))));
    let outcome = kernel
        .intake(&rig.source, 2)
        .expect("the second plan commits");
    assert_eq!(
        store.commit_attempts(),
        [Err(CommitError::Conflict(Key::Event(lost))), Ok(())],
        "the first plan's commit meets the peer's write of the found event"
    );
    assert_eq!(outcome.duplicates, 1);
    let [new] = outcome.stored[..] else {
        panic!("intake stored {:?} for one new delivery", outcome.stored);
    };
    let read = || Call::GetWithin(home, hash, 0);
    assert_eq!(
        *locked(&batches.calls),
        [
            read(),
            Call::Batch(home, vec![b"next".to_vec(), b"goal".to_vec()], 1),
            read(),
            Call::Batch(home, vec![b"next".to_vec()], 1),
        ],
        "the second plan reads the payload present and batches the new payload alone"
    );
    assert_eq!(rig.event(new).payload_hash, ContentHash::of(b"next"));
    assert_eq!(batches.inner.get(home, &hash), Ok(Some(b"goal".to_vec())));
}

#[test]
fn a_plan_narrowed_behind_a_put_reads_the_payload_present_and_batches_its_new_payload_alone() {
    let rig = Rig::new();
    let lost = rig.take_in(arrival("goal"));
    let (ports, records) = rig.worker_ports();
    let (kernel, batches) = doubled(&rig, ports, Arc::new(InMemoryBlobStore::new()));
    let home = CompartmentId::of(rig.scope);
    let hash = ContentHash::of(b"goal");
    let row = rig.row(&Key::Event(lost));
    push(&rig, &["goal"]);
    let last = rig.ports.intake().push(&rig.source, arrival("next"));
    rig.ports
        .intake()
        .push(&rig.source, oversized(&rig, "large"));
    let outcome = kernel
        .intake(&rig.source, 8)
        .expect("the prefix ahead of the refused arrival commits");
    assert_eq!(
        (outcome.duplicates, outcome.position),
        (1, last),
        "the narrowed plan counts the repeat and ends at the new delivery"
    );
    let [new] = outcome.stored[..] else {
        panic!("intake stored {:?} for one new delivery", outcome.stored);
    };
    assert_eq!(
        records.commit_attempts(),
        [Ok(()), Ok(())],
        "the plan that narrows attempts no commit; the narrowed plan and the refusal commit once each"
    );
    let read = || Call::GetWithin(home, hash, 0);
    let payloads = |keys: &[&str]| -> Vec<Vec<u8>> {
        keys.iter().map(|key| key.as_bytes().to_vec()).collect()
    };
    assert_eq!(
        *locked(&batches.calls),
        [
            read(),
            Call::Batch(home, payloads(&["next", "large", "goal"]), 1),
            read(),
            Call::Batch(home, payloads(&["next"]), 1),
            Call::Batch(home, payloads(&["large"]), 2),
        ],
        "the first plan puts the lost payload behind its pending ones, the narrowed plan reads it present and \
         batches the new payload alone, and the plan at the refused head makes no read"
    );
    assert_eq!(rig.event(new).payload_hash, ContentHash::of(b"next"));
    assert_eq!(batches.inner.get(home, &hash), Ok(Some(b"goal".to_vec())));
    assert_eq!(
        rig.ports.intake().acked(&rig.source),
        last,
        "the narrowed plan is acknowledged through the new delivery"
    );
    assert_eq!(
        rig.row(&Key::Event(lost)),
        row,
        "the event's row stands as it stood"
    );
}

#[test]
fn a_repeat_of_an_event_in_another_compartment_than_the_cursor_s_puts_nothing() {
    let Fixture {
        rig,
        kernel,
        batches,
        compartment,
        ..
    } = fixture();
    push(&rig, &["a"]);
    let outcome = kernel
        .intake(&rig.source, 8)
        .expect("the delivery is taken in");
    let [id] = outcome.stored[..] else {
        panic!("intake stored {:?} for one delivery", outcome.stored);
    };
    let home = CompartmentId::of(rig.scope);
    assert_ne!(home, compartment);
    let mut event = rig.event(id);
    event.compartment = home;
    rig.put(Record::Event(event));
    push(&rig, &["a"]);
    let outcome = kernel.intake(&rig.source, 8).expect("the repeat is taken");
    assert_eq!((outcome.stored, outcome.duplicates), (Vec::new(), 1));
    let hash = ContentHash::of(b"a");
    assert_eq!(
        *locked(&batches.calls),
        [
            Call::Batch(compartment, vec![b"a".to_vec()], 0),
            Call::GetWithin(home, hash, 0),
        ],
        "one bounded read in the event's compartment and no batch"
    );
    assert_eq!(batches.inner.get(home, &hash), Ok(None));
}

#[test]
fn a_failed_read_of_presence_fails_the_call_and_commits_no_record() {
    let failed = [
        PortErrorKind::Unavailable,
        PortErrorKind::Refused,
        PortErrorKind::OutcomeUnknown,
    ];
    for kind in failed {
        let Fixture {
            rig,
            kernel,
            store,
            batches,
            draws,
            compartment,
        } = fixture();
        push(&rig, &["a"]);
        let outcome = kernel
            .intake(&rig.source, 8)
            .expect("the delivery is taken in");
        assert_eq!(outcome.stored.len(), 1, "{kind:?}");
        let cursor = Key::SourceCursor(rig.source.clone());
        let before = rig.row(&cursor);
        let acked = rig.ports.intake().acked(&rig.source);
        let attempts = store.commit_attempts();
        *locked(&batches.presence) = Some(kind);
        push(&rig, &["a"]);
        assert_eq!(
            kernel.intake(&rig.source, 8),
            Err(KernelError::Unavailable),
            "{kind:?}: the call fails"
        );
        assert_eq!(
            store.commit_attempts(),
            attempts,
            "{kind:?}: the call attempts no commit"
        );
        assert_eq!(
            rig.ports.intake().acked(&rig.source),
            acked,
            "{kind:?}: nothing is acknowledged"
        );
        assert_eq!(
            rig.row(&cursor),
            before,
            "{kind:?}: the cursor's row is unchanged"
        );
        let read = || Call::GetWithin(compartment, ContentHash::of(b"a"), 0);
        assert_eq!(
            *locked(&batches.calls),
            [Call::Batch(compartment, vec![b"a".to_vec()], 0), read()],
            "{kind:?}: one bounded read behind the first batch"
        );
        *locked(&batches.presence) = None;
        let outcome = kernel.intake(&rig.source, 8).expect("a sound read passes");
        assert_eq!(
            (outcome.stored, outcome.duplicates),
            (Vec::new(), 1),
            "{kind:?}: the repeat stays in the source and the next call takes it"
        );

        *locked(&batches.presence) = Some(kind);
        push(&rig, &["x", "a", "y"]);
        let (calls, drawn) = (locked(&batches.calls).len(), draws.drawn());
        let (attempts, held) = (store.commit_attempts(), kernel.pending_events(&rig.source));
        let (before, acked) = (rig.row(&cursor), rig.ports.intake().acked(&rig.source));
        assert_eq!(
            kernel.intake(&rig.source, 8),
            Err(KernelError::Unavailable),
            "{kind:?}: a failed read between two new deliveries fails the call"
        );
        assert_eq!(
            locked(&batches.calls)[calls..],
            [read()],
            "{kind:?}: the failed plan makes one bounded read and no batch"
        );
        assert_eq!(
            draws.drawn(),
            drawn,
            "{kind:?}: the failed plan draws no id"
        );
        assert_eq!(
            store.commit_attempts(),
            attempts,
            "{kind:?}: the call attempts no commit"
        );
        assert_eq!(
            rig.ports.intake().acked(&rig.source),
            acked,
            "{kind:?}: nothing is acknowledged"
        );
        assert_eq!(
            rig.row(&cursor),
            before,
            "{kind:?}: the cursor's row is unchanged"
        );
        assert_eq!(
            kernel.pending_events(&rig.source),
            held,
            "{kind:?}: no event is stored"
        );
        *locked(&batches.presence) = None;
        let outcome = kernel.intake(&rig.source, 8).expect("a sound read passes");
        assert_eq!(
            (outcome.stored.len(), outcome.duplicates),
            (2, 1),
            "{kind:?}: the next call stores the two new deliveries and counts the repeat"
        );
        let fresh = vec![b"x".to_vec(), b"y".to_vec()];
        assert_eq!(
            locked(&batches.calls)[calls..],
            [read(), read(), Call::Batch(compartment, fresh, 1)],
            "{kind:?}: the next call reads the repeat again and puts the two new payloads by one batch"
        );
        assert_eq!(
            draws.drawn(),
            drawn + 2,
            "{kind:?}: each new event draws its id"
        );
        let mut keys = Vec::new();
        for id in &outcome.stored {
            keys.push(names_its_payload(&rig, *id, compartment));
        }
        assert_eq!(keys, ["x", "y"], "{kind:?}: one event a new delivery");
    }
}

#[test]
fn a_repeat_of_a_stored_payload_of_no_bytes_reads_it_present_and_puts_nothing() {
    let Fixture {
        rig,
        kernel,
        batches,
        compartment,
        ..
    } = fixture();
    let none = || {
        let kind = EventKind::new("build").unwrap();
        Arrival::new(DeliveryKey::new("none").unwrap(), kind, vec![], Vec::new())
    };
    rig.ports.intake().push(&rig.source, none());
    let outcome = kernel
        .intake(&rig.source, 8)
        .expect("the delivery is taken in");
    assert_eq!(outcome.stored.len(), 1);
    let hash = ContentHash::of(b"");
    assert_eq!(
        batches.inner.get_within(compartment, &hash, 0),
        Ok(BoundedBlob::Within(Vec::new())),
        "the stored payload of no bytes reads within a bound of 0"
    );
    rig.ports.intake().push(&rig.source, none());
    let outcome = kernel.intake(&rig.source, 8).expect("the repeat is taken");
    assert_eq!((outcome.stored, outcome.duplicates), (Vec::new(), 1));
    assert_eq!(
        *locked(&batches.calls),
        [
            Call::Batch(compartment, vec![Vec::new()], 0),
            Call::GetWithin(compartment, hash, 0),
        ],
        "the repeat is one bounded read that reads the payload present, and no batch"
    );
}

/// `Misfiled` answers the row under `answer` for every delivery lookup and counts its lookups and its commit
/// attempts.
struct Misfiled {
    inner: InMemoryRecordStore,
    answer: Key,
    lookups: Mutex<usize>,
    commits: Mutex<usize>,
}

impl RecordStore for Misfiled {
    fn max_version(&self) -> u64 {
        self.inner.max_version()
    }

    fn now(&self) -> Result<Timestamp, PortError> {
        self.inner.now()
    }

    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
        self.inner.get(key)
    }

    fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
        panic!("a kernel verb scans the {kind:?} records")
    }

    fn event_by_delivery(&self, _: &DeliveryId) -> Result<Option<Versioned>, PortError> {
        *locked(&self.lookups) += 1;
        self.inner.get(&self.answer)
    }

    fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
        self.inner.pending_event_summary(source)
    }

    fn pending_events_by_correlation(
        &self,
        correlation: CorrelationId,
        after: Option<EventId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.inner
            .pending_events_by_correlation(correlation, after, limit)
    }

    fn open_waits_of_task(
        &self,
        task: TaskId,
        after: Option<CorrelationId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.inner.open_waits_of_task(task, after, limit)
    }

    fn records_with(
        &self,
        entry: &IndexEntry,
        after: Option<&Key>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.inner.records_with(entry, after, limit)
    }

    fn records_due(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.inner.records_due(index, through, after, limit)
    }

    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        *locked(&self.commits) += 1;
        self.inner.commit(transaction)
    }
}

#[test]
fn a_delivery_lookup_that_answers_a_row_of_another_kind_fails_the_call_ahead_of_every_blob_call() {
    let rig = Rig::new();
    rig.take_in(arrival("a"));
    let cursor = Key::SourceCursor(rig.source.clone());
    let misfiled = Arc::new(Misfiled {
        inner: rig.worker_store(),
        answer: cursor.clone(),
        lookups: Mutex::default(),
        commits: Mutex::default(),
    });
    let (mut ports, _) = rig.worker_ports();
    ports.record_store = misfiled.clone();
    let inner = ports.blob_store.clone();
    let (kernel, batches) = doubled(&rig, ports, inner);
    let (before, acked) = (rig.row(&cursor), rig.ports.intake().acked(&rig.source));
    push(&rig, &["a"]);
    assert_eq!(
        kernel.intake(&rig.source, 8),
        Err(KernelError::Unavailable),
        "a cursor's row under the delivery lookup fails the call"
    );
    assert_eq!(
        *locked(&misfiled.lookups),
        1,
        "the repeat's one lookup answers the cursor's row"
    );
    assert_eq!(*locked(&misfiled.commits), 0, "the call attempts no commit");
    assert_eq!(*locked(&batches.calls), [], "the call makes no blob call");
    assert_eq!(
        rig.ports.intake().acked(&rig.source),
        acked,
        "nothing is acknowledged"
    );
    assert_eq!(rig.row(&cursor), before, "the cursor's row is unchanged");
}
