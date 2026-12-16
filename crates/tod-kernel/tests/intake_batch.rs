//! `Batches` captures the source's pending-event count at entry to `put_batch` so tests can check commit
//! ordering. A failed or miscounted batch of a call's first chunk fails the call before any record commits. See
//! `docs/decisions/226-a-chunk-s-new-payloads-are-stored-by-one-batch-put.md`.

mod support;

#[path = "support/p5_model.rs"]
#[allow(
    dead_code,
    reason = "the model path's support serves its own cases too"
)]
mod p5_model;

use std::sync::{Arc, Mutex};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::record_store::{InMemoryRecordStore, Record, RecordStore};
use tod_core::records::{
    CompartmentId, ContentHash, Key, ScopeId, SourceCursor, SourceId, Timestamp, WorkerId,
};
use tod_kernel::{Kernel, KernelError};

use p5_model::Draws;
use support::{Hooked, Rig, STALE_AFTER_MS, START, arrival, locked};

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
}

struct Batches {
    inner: Arc<dyn BlobStore>,
    records: InMemoryRecordStore,
    source: SourceId,
    answer: Mutex<Answer>,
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

fn push(rig: &Rig, keys: &[&str]) {
    for key in keys {
        rig.ports.intake().push(&rig.source, arrival(key));
    }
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
        let event = rig.event(*id);
        let key = event.delivery_id.key().as_str().to_owned();
        assert_eq!(
            event.payload_hash,
            ContentHash::of(key.as_bytes()),
            "the event of delivery {key} names its own payload's hash"
        );
        assert_eq!(
            event.compartment, compartment,
            "the event of delivery {key} names the cursor's compartment"
        );
        assert_eq!(
            event.created_at, LATER,
            "the event of delivery {key} is dated behind the batch"
        );
        keys.push(key);
    }
    keys.sort();
    assert_eq!(keys, ["a", "b", "c"], "one event a distinct delivery");
    push(&rig, &["a", "c"]);
    let outcome = kernel
        .intake(&rig.source, 8)
        .expect("the repeats are taken");
    assert_eq!((outcome.stored.len(), outcome.duplicates), (0, 2));
    assert_eq!(
        locked(&batches.calls).len(),
        1,
        "a chunk of repeats alone makes no blob call"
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
    for answer in failed.into_iter().chain([Answer::Short, Answer::Long]) {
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
        push(&rig, &["a", "b", "c"]);
        *locked(&batches.answer) = answer;
        assert_eq!(
            kernel.intake(&rig.source, 8),
            Err(KernelError::Unavailable),
            "{answer:?}: the call fails"
        );
        assert_eq!(
            store.clock_reads(),
            1,
            "{answer:?}: the chunk's check is the call's one reading of the store's time"
        );
        assert_eq!(
            store.commit_attempts(),
            Vec::new(),
            "{answer:?}: the call attempts no commit"
        );
        assert_eq!(locked(&batches.calls).len(), 1, "{answer:?}: one batch");
        assert_eq!(
            draws.drawn(),
            0,
            "{answer:?}: the failed batch draws no event id"
        );
        assert_eq!(
            kernel.pending_events(&rig.source),
            Ok(Vec::new()),
            "{answer:?}: no event is stored"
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
        let outcome = kernel
            .intake(&rig.source, 8)
            .expect("a sound batch commits");
        assert_eq!(
            (outcome.stored.len(), outcome.duplicates),
            (3, 0),
            "{answer:?}: the next call stores the three deliveries"
        );
        assert_eq!(
            draws.drawn(),
            3,
            "{answer:?}: the sound batch's three events draw their ids"
        );
        assert_eq!(
            kernel.pending_events(&rig.source).map(|ids| ids.len()),
            Ok(3)
        );
    }
}
