//! `intake` stores a chunk's pending payloads by one `put_batch` call ahead of its record commit, and a failed
//! batch, or one that answers another count of hashes, fails the call with nothing stored. See
//! `docs/decisions/226-a-chunk-s-new-payloads-are-stored-by-one-batch-put.md`.

mod support;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::entropy::Entropy;
use tod_core::ports::record_store::{InMemoryRecordStore, Record, RecordStore};
use tod_core::records::{CompartmentId, ContentHash, Key, SourceId, Timestamp, WorkerId};
use tod_kernel::{Kernel, KernelError};

use support::{Rig, START, arrival, locked};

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
        let mut hashes = payloads
            .iter()
            .map(|bytes| self.inner.put(compartment, bytes))
            .collect::<Result<Vec<_>, _>>()?;
        match answer {
            Answer::Short => drop(hashes.pop()),
            Answer::Long => hashes.push(ContentHash::of(b"a hash of no payload")),
            Answer::Sound | Answer::Fail(_) => {}
        }
        Ok(hashes)
    }
}

/// The kernel's entropy, which counts its draws: each event id's mint draws once.
struct Draws {
    inner: Arc<dyn Entropy>,
    drawn: AtomicUsize,
}

impl Entropy for Draws {
    fn next_u128(&self) -> u128 {
        self.drawn.fetch_add(1, Ordering::SeqCst);
        self.inner.next_u128()
    }
}

/// The rig, a further worker's kernel whose blob store is the double and whose entropy counts its draws, the
/// double and the count.
fn fixture() -> (Rig, Kernel, Arc<Batches>, Arc<Draws>) {
    let rig = Rig::new();
    let (mut ports, _) = rig.worker_ports();
    let draws = Arc::new(Draws {
        inner: ports.entropy.clone(),
        drawn: AtomicUsize::new(0),
    });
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
    (rig, kernel, batches, draws)
}

fn push(rig: &Rig, keys: &[&str]) {
    for key in keys {
        rig.ports.intake().push(&rig.source, arrival(key));
    }
}

#[test]
fn a_chunk_stores_its_pending_payloads_by_one_batch_ahead_of_its_commit() {
    let (rig, kernel, batches, _) = fixture();
    let home = CompartmentId::of(rig.scope);
    push(&rig, &["a", "b", "a", "c"]);
    let outcome = kernel
        .intake(&rig.source, 4)
        .expect("the one chunk commits");
    assert_eq!((outcome.stored.len(), outcome.duplicates), (3, 1));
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
    let payloads = vec![b"a".to_vec(), b"b".to_vec(), b"c".to_vec()];
    assert_eq!(
        *locked(&batches.calls),
        vec![Call::Batch(home, payloads, 0)],
        "one batch of the three new payloads in arrival order, ahead of every stored event, and no single put"
    );
    for (id, key) in outcome.stored.iter().zip(["a", "b", "c"]) {
        assert_eq!(
            rig.event(*id).payload_hash,
            ContentHash::of(key.as_bytes()),
            "the event of delivery {key} names its own payload's hash"
        );
        assert_eq!(
            rig.event(*id).created_at,
            LATER,
            "the event of delivery {key} is dated behind the batch"
        );
    }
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
fn a_failed_or_miscounted_batch_fails_the_call_and_stores_nothing() {
    let failed = [
        PortErrorKind::Unavailable,
        PortErrorKind::Refused,
        PortErrorKind::OutcomeUnknown,
    ]
    .map(Answer::Fail);
    for answer in failed.into_iter().chain([Answer::Short, Answer::Long]) {
        let (rig, kernel, batches, draws) = fixture();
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
        assert_eq!(locked(&batches.calls).len(), 1, "{answer:?}: one batch");
        assert_eq!(
            draws.drawn.load(Ordering::SeqCst),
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
            draws.drawn.load(Ordering::SeqCst),
            3,
            "{answer:?}: the sound batch's three events draw their ids"
        );
        assert_eq!(
            kernel.pending_events(&rig.source).map(|ids| ids.len()),
            Ok(3)
        );
    }
}
