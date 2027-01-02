//! The kernel's three trace methods. Each is a host-side write or read with no fence: the host calls them,
//! supplies each entry's task, scope and compartment in a `TraceContext`, and authorizes every read of a rebuilt
//! prompt, since no gate check stands in front of a rebuild. Beside the minted writes stand three crate-private
//! writes at an id the caller passes, which the model path uses for a run's derived ids.

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::BoundedBlob;
use tod_core::ports::record_store::{CommitError, Expect, Guard, Record, Transaction, Versioned};
use tod_core::records::{
    Cause, CompartmentId, ContentHash, EvidenceRef, Key, PayloadRef, TraceEntry, TraceId, TraceKind,
};
use tod_core::trace::{
    MAX_MANIFEST_LEN, Manifest, ManifestError, Prompt, TraceContext, TraceError, TraceLabel,
    TracePayload,
};

use crate::entries::first_key;
use crate::{Kernel, KernelError};

impl Kernel {
    /// Records one trace entry of any kind label: it puts `payload`'s bytes in the blob store of the context's
    /// compartment, or keeps a pointer as given, then mints the id, takes `created_at` from the record store's
    /// clock and commits the entry under `Expect::Absent`. It checks nothing of a `request` entry's payload;
    /// a rebuild checks it. A failure after the put can leave the blob unreferenced, and a commit refused as
    /// `OutcomeUnknown` may have applied. It is a trusted host operation: it copies the context's task, scope and
    /// compartment as given and checks no task authority and no lease fence.
    pub fn record_trace(
        &self,
        context: &TraceContext,
        kind: TraceKind,
        payload: TracePayload,
    ) -> Result<TraceId, KernelError> {
        Ok(self.write_entry(context, kind, payload)?)
    }

    /// Records a model request. Before any write it encodes the manifest within its bound and reads every part
    /// in the context's compartment, refusing a part as a rebuild does and a summed length unequal to
    /// `total_len`; it trusts `prompt_hash`, which each rebuild proves. Then it records the manifest's bytes as
    /// `record_trace` does, with the label `request`. Like `record_trace` it is a trusted host operation with no
    /// fence: the part checks prove the references consistent in the context's compartment and authorize no one.
    /// It holds one part at a time, so a request it records can still be refused at rebuild as
    /// `TraceError::PromptTooLarge`.
    pub fn record_model_request(
        &self,
        context: &TraceContext,
        manifest: &Manifest,
    ) -> Result<TraceId, KernelError> {
        let payload = TracePayload::Bytes(self.checked_manifest(context, manifest)?);
        Ok(self.write_entry(context, TraceLabel::Request.kind(), payload)?)
    }

    pub(crate) fn request_blob(
        &self,
        context: &TraceContext,
        manifest: &Manifest,
    ) -> Result<(ContentHash, ContentHash), TraceError> {
        let bytes = self.checked_manifest(context, manifest)?;
        let stored = self.ports.blob_store.put(context.compartment, &bytes)?;
        Ok((stored, ContentHash::of(&bytes)))
    }

    /// The manifest's bytes, after every part reads in the context's compartment and the parts' summed length
    /// equals `total_len`.
    fn checked_manifest(
        &self,
        context: &TraceContext,
        manifest: &Manifest,
    ) -> Result<Vec<u8>, TraceError> {
        let bytes = manifest.to_bytes().map_err(TraceError::MalformedManifest)?;
        check_parts(manifest, |index, part, bound| {
            let read = self.read_part(context.compartment, index, part, bound);
            read.map(|(_, len)| len)
        })?;
        Ok(bytes)
    }

    /// Rebuilds a request's prompt from the stores of the entry's own compartment and returns it only when every
    /// check passed: the entry, its manifest, each part in order, the length and the whole hash. The checks prove
    /// the references consistent inside that compartment; the host decides who may read the prompt. The bytes are
    /// the recorded prompt's, and the breakpoint offsets match the recorded ones while the request entry, each
    /// referenced event's `payload_hash` and compartment and each referenced trace entry's `payload_ref` and
    /// compartment stay as they were committed; the length and the whole hash prove the bytes, not the boundaries
    /// between parts. A prompt for whose bytes or breakpoint offsets it cannot reserve room is
    /// `TraceError::PromptTooLarge`, after every part, the length and the whole hash are checked.
    pub fn rebuild_prompt(&self, trace: TraceId) -> Result<Prompt, KernelError> {
        Ok(self.rebuild(trace)?)
    }

    fn rebuild(&self, trace: TraceId) -> Result<Prompt, TraceError> {
        let entry = self.trace_entry(trace)?;
        self.rebuild_entry(&entry)
    }

    pub(crate) fn trace_entry(&self, trace: TraceId) -> Result<TraceEntry, TraceError> {
        let Some(Record::TraceEntry(entry)) = self
            .ports
            .record_store
            .get(&Key::TraceEntry(trace))?
            .map(Versioned::into_record)
        else {
            return Err(TraceError::UnknownTrace);
        };
        Ok(entry)
    }

    pub(crate) fn rebuild_entry(&self, entry: &TraceEntry) -> Result<Prompt, TraceError> {
        let hash = match entry.payload_ref {
            PayloadRef::Stored(hash) if entry.kind.as_str() == TraceLabel::Request.as_str() => hash,
            _ => return Err(TraceError::NotARequest),
        };
        let manifest = self.stored_manifest(entry.compartment, &hash)?;
        let mut actual: u128 = 0;
        manifest.rebuild(|index, part| {
            let bound = left(&manifest, actual);
            let (bytes, len) = self.read_part(entry.compartment, index, part, bound)?;
            actual += u128::from(len);
            if index + 1 == manifest.parts().len() {
                manifest.check_len(actual)?;
            }
            Ok(bytes)
        })
    }

    pub(crate) fn stored_manifest(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
    ) -> Result<Manifest, TraceError> {
        let bound = MAX_MANIFEST_LEN as u64;
        match self.read_within(compartment, hash, bound)? {
            BoundedBlob::Absent => Err(TraceError::MissingManifest),
            BoundedBlob::Within(bytes) => {
                Manifest::from_blob(&bytes, hash).map_err(TraceError::MalformedManifest)
            }
            BoundedBlob::Longer(_) => Err(TraceError::MalformedManifest(ManifestError::TooLong)),
        }
    }

    /// `read_part` returns the part's bytes and their length for a part of at most `bound` bytes whose hash
    /// matches, and an empty buffer with the stored length for a part longer than `bound`.
    pub(crate) fn read_part(
        &self,
        compartment: CompartmentId,
        index: usize,
        part: &EvidenceRef,
        bound: u64,
    ) -> Result<(Vec<u8>, u64), TraceError> {
        let hash = match *part {
            EvidenceRef::Blob(hash) => hash,
            EvidenceRef::Event(id) => match self.part_record(&Key::Event(id), index)? {
                Record::Event(event) if event.compartment == compartment => event.payload_hash,
                _ => return Err(TraceError::ForeignPart(index)),
            },
            EvidenceRef::Trace(id) => match self.part_record(&Key::TraceEntry(id), index)? {
                Record::TraceEntry(entry) => stored_hash(&entry, compartment, index)?,
                _ => return Err(TraceError::ForeignPart(index)),
            },
        };
        match self.read_within(compartment, &hash, bound)? {
            BoundedBlob::Absent => Err(TraceError::MissingPart(index)),
            BoundedBlob::Within(bytes) if ContentHash::of(&bytes) == hash => {
                let len = bytes.len() as u64;
                Ok((bytes, len))
            }
            BoundedBlob::Within(_) => Err(TraceError::PartMismatch(index)),
            BoundedBlob::Longer(len) => Ok((Vec::new(), len)),
        }
    }

    pub(crate) fn read_within(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
        bound: u64,
    ) -> Result<BoundedBlob, TraceError> {
        match self.ports.blob_store.get_within(compartment, hash, bound)? {
            BoundedBlob::Longer(len) if len <= bound => Err(TraceError::Port(PortError::new(
                PortErrorKind::OutcomeUnknown,
                "the blob store answered a length within the bound as longer",
            ))),
            answer => Ok(answer),
        }
    }

    pub(crate) fn verified_blob(
        &self,
        compartment: CompartmentId,
        index: usize,
        hash: ContentHash,
    ) -> Result<Vec<u8>, TraceError> {
        let bytes = self
            .ports
            .blob_store
            .get(compartment, &hash)?
            .ok_or(TraceError::MissingPart(index))?;
        if ContentHash::of(&bytes) == hash {
            Ok(bytes)
        } else {
            Err(TraceError::PartMismatch(index))
        }
    }

    fn part_record(&self, key: &Key, index: usize) -> Result<Record, TraceError> {
        self.ports
            .record_store
            .get(key)?
            .map(Versioned::into_record)
            .ok_or(TraceError::MissingPart(index))
    }

    fn write_entry(
        &self,
        context: &TraceContext,
        kind: TraceKind,
        payload: TracePayload,
    ) -> Result<TraceId, TraceError> {
        let payload_ref = self.payload_ref(context, payload)?;
        let id = TraceId::mint(self.ports.clock.now(), self.ports.entropy.next_u128())
            .ok_or(TraceError::IdUnavailable)?;
        let put = self.entry_put(Transaction::new(), id, context, kind, payload_ref)?;
        self.ports
            .record_store
            .commit(put)
            .map_err(commit_refusal)?;
        Ok(id)
    }

    /// `record_trace` of `bytes` at `id` in place of a minted id, committed with a check that each entry of
    /// `absent` is still absent.
    #[cfg(test)]
    pub(crate) fn write_entry_at(
        &self,
        id: TraceId,
        context: &TraceContext,
        kind: TraceKind,
        bytes: &[u8],
        absent: &[TraceId],
    ) -> Result<Written, TraceError> {
        let guards = absent.iter().fold(Transaction::new(), |tx, &id| {
            tx.check(Key::TraceEntry(id), Expect::Absent)
        });
        self.write_guarded_entry(id, context, kind, bytes, &guards)
    }

    #[cfg(test)]
    pub(crate) fn write_guarded_entry(
        &self,
        id: TraceId,
        context: &TraceContext,
        kind: TraceKind,
        bytes: &[u8],
        guards: &Transaction,
    ) -> Result<Written, TraceError> {
        let stored = self.ports.blob_store.put(context.compartment, bytes)?;
        self.commit_entry(id, context, kind, stored, guards)
    }

    /// `commit_entry` commits the entry at `id` in one transaction with `base`. A conflict on `Key::TraceEntry(id)`
    /// yields `Written::Taken`; a conflict on any other `key` that `base` checks or puts yields
    /// `Written::Guarded(key)`.
    pub(crate) fn commit_entry(
        &self,
        id: TraceId,
        context: &TraceContext,
        kind: TraceKind,
        stored: ContentHash,
        base: &Transaction,
    ) -> Result<Written, TraceError> {
        let payload_ref = PayloadRef::Stored(stored);
        let put = self.entry_put(base.clone(), id, context, kind, payload_ref)?;
        match self.ports.record_store.commit(put) {
            Ok(()) => Ok(Written::New),
            Err(CommitError::Conflict(key)) if key == Key::TraceEntry(id) => Ok(Written::Taken),
            Err(CommitError::Fenced(_)) => Ok(Written::Fenced),
            Err(CommitError::Conflict(key))
                if base.puts().iter().any(|put| put.key() == key)
                    || base
                        .guards()
                        .iter()
                        .any(|guard| matches!(guard, Guard::Check(check, _) if check == &key)) =>
            {
                Ok(Written::Guarded(key))
            }
            Err(error) => Err(commit_refusal(error)),
        }
    }

    fn payload_ref(
        &self,
        context: &TraceContext,
        payload: TracePayload,
    ) -> Result<PayloadRef, TraceError> {
        Ok(match payload {
            TracePayload::Bytes(bytes) => {
                PayloadRef::Stored(self.ports.blob_store.put(context.compartment, &bytes)?)
            }
            TracePayload::Pointer { locator, hash } => PayloadRef::Fetchable { locator, hash },
        })
    }

    /// The put of the entry at `id` under `Expect::Absent`, its `created_at` from the record store's clock and its
    /// `cause` the first entry of the context's task.
    fn entry_put(
        &self,
        transaction: Transaction,
        id: TraceId,
        context: &TraceContext,
        kind: TraceKind,
        payload_ref: PayloadRef,
    ) -> Result<Transaction, TraceError> {
        let mut entry = TraceEntry::new(
            id,
            context.task,
            context.run,
            kind,
            payload_ref,
            context.cost,
            context.scope,
            context.compartment,
            self.ports.record_store.now()?,
        );
        entry.cause = Cause::By(first_key(context.task));
        entry.model_version.clone_from(&context.model_version);
        entry
            .instruction_version
            .clone_from(&context.instruction_version);
        Ok(transaction.put(Record::TraceEntry(entry), Expect::Absent))
    }
}

/// `check_parts` returns `Ok` when the lengths `read` reports for all parts sum to `total_len`.
pub(crate) fn check_parts(
    manifest: &Manifest,
    mut read: impl FnMut(usize, &EvidenceRef, u64) -> Result<u64, TraceError>,
) -> Result<(), TraceError> {
    let mut actual: u128 = 0;
    for (index, part) in manifest.parts().iter().enumerate() {
        actual += u128::from(read(index, part, left(manifest, actual))?);
    }
    manifest.check_len(actual)
}

fn left(manifest: &Manifest, sum: u128) -> u64 {
    u64::try_from(sum).map_or(0, |sum| manifest.total_len().saturating_sub(sum))
}

pub(crate) fn stored_hash(
    entry: &TraceEntry,
    compartment: CompartmentId,
    index: usize,
) -> Result<ContentHash, TraceError> {
    match entry.payload_ref {
        _ if entry.compartment != compartment => Err(TraceError::ForeignPart(index)),
        PayloadRef::Stored(hash) => Ok(hash),
        PayloadRef::Fetchable { .. } => Err(TraceError::PointerPart(index)),
    }
}

/// The outcome of a commit at a given trace id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Written {
    /// The commit applied.
    New,
    /// The store reported a conflict on the entry's own key.
    Taken,
    /// The store reported a conflict on `Key`, which the commit's transaction checks or puts beside the entry.
    Guarded(Key),
    /// The store's fence refused the lease token of the commit's guards.
    Fenced,
}

/// `Conflict`, `Fenced` and `Invalid` leave every record unchanged, so they are `Refused`. `Unavailable` can be a
/// lost answer to a commit that applied, so it and any later result are `OutcomeUnknown`.
fn commit_refusal(error: CommitError) -> TraceError {
    let kind = match error {
        CommitError::Conflict(_) | CommitError::Fenced(_) | CommitError::Invalid => {
            PortErrorKind::Refused
        }
        _ => PortErrorKind::OutcomeUnknown,
    };
    TraceError::Port(PortError::new(kind, &error.to_string()))
}

/// The model path's trace refusal: a port failure keeps its kind and loses its detail, so no adapter's text
/// leaves the path, and every other trace refusal stands as given.
pub(crate) fn kind_only(error: TraceError) -> KernelError {
    KernelError::Trace(match error {
        TraceError::Port(failure) => TraceError::Port(PortError::new(failure.kind(), "")),
        other => other,
    })
}

impl From<TraceError> for KernelError {
    fn from(error: TraceError) -> Self {
        Self::Trace(error)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex, PoisonError};

    use tod_core::port_error::{PortError, PortErrorKind};
    use tod_core::ports::blob_store::{BlobStore, BoundedBlob, InMemoryBlobStore};
    use tod_core::ports::entropy::Entropy;
    use tod_core::ports::record_store::{
        CommitError, Expect, Record, RecordKind, RecordStore, Transaction, Versioned,
    };
    use tod_core::ports::wiring::{InMemoryPorts, Ports};
    use tod_core::records::{
        CompartmentId, ContentHash, Cost, DeliveryId, DeliveryKey, Event, EventId, EventKind,
        EvidenceRef, FencingToken, InstructionVersion, Key, Locator, ModelVersion, PayloadRef,
        RunId, ScopeId, SourceId, Spend, TaskId, Timestamp, TraceEntry, TraceId, TraceKind,
        WorkerId,
    };
    use tod_core::trace::{
        MANIFEST_FORMAT, MAX_MANIFEST_LEN, Manifest, ManifestError, TraceContext, TraceError,
        TraceLabel, TracePayload,
    };

    use super::Written;
    use crate::{Kernel, KernelError};

    fn at(millis: u64) -> Timestamp {
        Timestamp::from_millis(millis)
    }

    /// A context whose compartment is bounded by a scope other than the entry's own scope.
    fn context(draw: u128) -> TraceContext {
        let mut context = TraceContext::new(
            TaskId::mint(at(1), draw + 10).expect("time 1 has ids"),
            RunId::mint(at(1), draw + 20).expect("time 1 has ids"),
            Cost::from_billionths(42),
            ScopeId::mint(at(1), draw).expect("time 1 has ids"),
            CompartmentId::of(ScopeId::mint(at(1), draw + 30).expect("time 1 has ids")),
        );
        context.model_version = Some(ModelVersion::new("model-7").expect("a version"));
        context.instruction_version = Some(InstructionVersion::new("rules-3").expect("a version"));
        context
    }

    fn kernel(ports: Ports) -> Kernel {
        Kernel::new(ports, WorkerId::mint(at(1), 1).expect("time 1 has ids"))
    }

    fn refusal<T: std::fmt::Debug>(result: Result<T, KernelError>) -> TraceError {
        match result {
            Err(KernelError::Trace(error)) => error,
            other => panic!("a trace refusal was expected, got {other:?}"),
        }
    }

    fn bytes_of(manifest: &Manifest) -> Vec<u8> {
        manifest
            .to_bytes()
            .expect("the manifest is within its bound")
    }

    fn output(kernel: &Kernel, context: &TraceContext, bytes: &[u8]) -> TraceId {
        let payload = TracePayload::Bytes(bytes.to_vec());
        kernel
            .record_trace(context, TraceLabel::Output.kind(), payload)
            .expect("the output is recorded")
    }

    fn entry(store: &dyn RecordStore, id: TraceId) -> TraceEntry {
        match store.get(&Key::TraceEntry(id)).expect("the store reads") {
            Some(row) => match row.into_record() {
                Record::TraceEntry(entry) => entry,
                other => panic!("a trace entry was expected, got {other:?}"),
            },
            None => panic!("the entry is stored"),
        }
    }

    fn entries(store: &dyn RecordStore) -> Vec<Versioned> {
        store.scan(RecordKind::TraceEntry).expect("the store scans")
    }

    /// An entropy port that gives one draw every time, so two entries minted at one time share an id.
    struct Constant;

    impl Entropy for Constant {
        fn next_u128(&self) -> u128 {
            7
        }
    }

    /// A blob port over an in-memory store that counts its puts and, when armed, flips the last byte that `get`
    /// returns for one hash, fails every put, or fails `get` for one hash.
    #[derive(Default)]
    struct Faulty {
        inner: InMemoryBlobStore,
        tamper: Mutex<Option<ContentHash>>,
        fail_put: Mutex<Option<PortError>>,
        fail_get: Mutex<Option<(ContentHash, PortError)>>,
        puts: Mutex<usize>,
        gets: Mutex<usize>,
    }

    fn locked<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
        mutex.lock().unwrap_or_else(PoisonError::into_inner)
    }

    impl Faulty {
        fn tamper(&self, hash: ContentHash) {
            *locked(&self.tamper) = Some(hash);
        }

        fn puts(&self) -> usize {
            *locked(&self.puts)
        }

        fn gets(&self) -> usize {
            *locked(&self.gets)
        }
    }

    impl BlobStore for Faulty {
        fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
            *locked(&self.puts) += 1;
            if let Some(error) = locked(&self.fail_put).clone() {
                return Err(error);
            }
            self.inner.put(compartment, bytes)
        }

        fn get(
            &self,
            compartment: CompartmentId,
            hash: &ContentHash,
        ) -> Result<Option<Vec<u8>>, PortError> {
            *locked(&self.gets) += 1;
            if let Some((_, error)) = locked(&self.fail_get).as_ref().filter(|(at, _)| at == hash) {
                return Err(error.clone());
            }
            let mut bytes = self.inner.get(compartment, hash)?;
            if *locked(&self.tamper) == Some(*hash)
                && let Some(last) = bytes.as_mut().and_then(|bytes| bytes.last_mut())
            {
                *last ^= 1;
            }
            Ok(bytes)
        }
    }

    /// A record port over an in-memory store that, when armed, applies a commit and then answers `Unavailable`,
    /// answers one commit with a given refusal and applies nothing, fails `get` for one key, or fails `now`.
    struct Flaky {
        inner: Arc<dyn RecordStore>,
        lose_reply: Mutex<bool>,
        refuse_commit: Mutex<Option<CommitError>>,
        fail_get: Mutex<Option<Key>>,
        fail_now: Mutex<bool>,
        attempts: Mutex<usize>,
    }

    const READ_FAILED: &str = "the read failed";

    impl Flaky {
        fn over(inner: Arc<dyn RecordStore>) -> Arc<Self> {
            Arc::new(Self {
                inner,
                lose_reply: Mutex::new(false),
                refuse_commit: Mutex::new(None),
                fail_get: Mutex::new(None),
                fail_now: Mutex::new(false),
                attempts: Mutex::new(0),
            })
        }
    }

    impl RecordStore for Flaky {
        fn max_version(&self) -> u64 {
            self.inner.max_version()
        }

        fn now(&self) -> Result<Timestamp, PortError> {
            if *locked(&self.fail_now) {
                return Err(PortError::new(PortErrorKind::Unavailable, READ_FAILED));
            }
            self.inner.now()
        }

        fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
            if locked(&self.fail_get).as_ref() == Some(key) {
                return Err(PortError::new(PortErrorKind::OutcomeUnknown, READ_FAILED));
            }
            self.inner.get(key)
        }

        fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
            self.inner.scan(kind)
        }

        fn event_by_delivery(
            &self,
            delivery: &tod_core::records::DeliveryId,
        ) -> Result<Option<Versioned>, PortError> {
            self.inner.event_by_delivery(delivery)
        }

        fn pending_event_summary(
            &self,
            source: &tod_core::records::SourceId,
        ) -> Result<tod_core::ports::record_store::PendingSummary, PortError> {
            self.inner.pending_event_summary(source)
        }

        fn pending_events_by_correlation(
            &self,
            correlation: tod_core::records::CorrelationId,
            after: Option<tod_core::records::EventId>,
            limit: tod_core::ports::record_store::PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            self.inner
                .pending_events_by_correlation(correlation, after, limit)
        }

        fn open_waits_of_task(
            &self,
            task: TaskId,
            after: Option<tod_core::records::CorrelationId>,
            limit: tod_core::ports::record_store::PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            self.inner.open_waits_of_task(task, after, limit)
        }

        fn records_with(
            &self,
            entry: &tod_core::ports::record_store::IndexEntry,
            after: Option<&Key>,
            limit: tod_core::ports::record_store::PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            self.inner.records_with(entry, after, limit)
        }

        fn records_due(
            &self,
            index: tod_core::ports::record_store::DueIndex,
            through: Timestamp,
            after: Option<&(Timestamp, Key)>,
            limit: tod_core::ports::record_store::PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            self.inner.records_due(index, through, after, limit)
        }

        fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
            *locked(&self.attempts) += 1;
            if let Some(refusal) = locked(&self.refuse_commit).take() {
                return Err(refusal);
            }
            self.inner.commit(transaction)?;
            if *locked(&self.lose_reply) {
                return Err(CommitError::Unavailable);
            }
            Ok(())
        }
    }

    #[test]
    fn an_entry_holds_its_context_and_the_store_time() {
        let memory = InMemoryPorts::new(3);
        memory.record_store().set(at(5_000));
        memory.clock().set(at(9_000));
        let ports = memory.ports();
        let home = context(1);
        assert_ne!(home.compartment, CompartmentId::of(home.scope));
        let id = output(&kernel(ports.clone()), &home, b"model output");
        let stored = entry(&*ports.record_store, id);
        assert_eq!(stored.id, id);
        assert_eq!(stored.kind, TraceLabel::Output.kind());
        assert_eq!(
            (stored.task, stored.run, stored.cost),
            (home.task, home.run, home.cost)
        );
        assert_eq!(
            (stored.scope, stored.compartment),
            (home.scope, home.compartment)
        );
        assert_eq!(stored.model_version, home.model_version);
        assert_eq!(stored.instruction_version, home.instruction_version);
        assert_eq!(
            stored.created_at,
            at(5_000),
            "created_at is the store's time"
        );
        assert_eq!(
            id.to_bytes()[..6],
            9_000_u64.to_be_bytes()[2..],
            "the id's time comes from the clock port"
        );
        let hash = ContentHash::of(b"model output");
        assert_eq!(stored.payload_ref, PayloadRef::Stored(hash));
        assert_eq!(
            ports.blob_store.get(home.compartment, &hash),
            Ok(Some(b"model output".to_vec()))
        );
        // An empty output is put and read back as any other.
        let empty = output(&kernel(ports.clone()), &home, b"");
        let none = ContentHash::of(b"");
        assert_eq!(
            entry(&*ports.record_store, empty).payload_ref,
            PayloadRef::Stored(none)
        );
        assert_eq!(
            ports.blob_store.get(home.compartment, &none),
            Ok(Some(vec![]))
        );
        let request = Manifest::new(vec![EvidenceRef::Trace(empty)], vec![1], 0, none)
            .expect("one breakpoint");
        let kernel = kernel(ports);
        let id = kernel
            .record_model_request(&home, &request)
            .expect("the request is recorded");
        let prompt = kernel.rebuild_prompt(id).expect("the prompt rebuilds");
        assert_eq!(
            (prompt.bytes(), prompt.breakpoint_offsets()),
            (&[][..], &[0][..])
        );
    }

    #[test]
    fn a_pointer_entry_keeps_its_locator_and_hash_and_puts_nothing() {
        let faulty = Arc::new(Faulty::default());
        let ports = Ports {
            blob_store: faulty.clone(),
            ..InMemoryPorts::new(3).ports()
        };
        let home = context(1);
        let locator = Locator::new("elsewhere/7").expect("a locator");
        let hash = ContentHash::of(b"bytes held elsewhere");
        let payload = TracePayload::Pointer {
            locator: locator.clone(),
            hash,
        };
        let id = kernel(ports.clone())
            .record_trace(&home, TraceLabel::Output.kind(), payload)
            .expect("the pointer entry is recorded");
        assert_eq!(
            entry(&*ports.record_store, id).payload_ref,
            PayloadRef::Fetchable { locator, hash }
        );
        assert_eq!(faulty.puts(), 0, "a pointer entry puts no blob");
        assert_eq!(ports.blob_store.get(home.compartment, &hash), Ok(None));
    }

    #[test]
    fn a_refused_commit_is_a_port_error() {
        let memory = InMemoryPorts::new(3);
        let home = context(1);
        memory
            .record_store()
            .kill_after(memory.record_store().commits());
        let ports = memory.ports();
        let error = refusal(kernel(ports.clone()).record_trace(
            &home,
            TraceLabel::Output.kind(),
            TracePayload::Bytes(b"first".to_vec()),
        ));
        assert_eq!(
            error,
            TraceError::Port(PortError::new(
                PortErrorKind::OutcomeUnknown,
                "record store unavailable"
            ))
        );
        assert_eq!(
            ports
                .blob_store
                .get(home.compartment, &ContentHash::of(b"first")),
            Ok(Some(b"first".to_vec())),
            "the blob is put before the entry is committed"
        );

        let constant = Ports {
            entropy: Arc::new(Constant),
            ..InMemoryPorts::new(3).ports()
        };
        let store = Arc::clone(&constant.record_store);
        let kernel = kernel(constant);
        let id = output(&kernel, &home, b"once");
        let first = store.get(&Key::TraceEntry(id)).expect("the store reads");
        assert_eq!(first.as_ref().map(Versioned::version), Some(1));
        let TraceError::Port(error) = refusal(kernel.record_trace(
            &home,
            TraceLabel::Output.kind(),
            TracePayload::Bytes(b"twice".to_vec()),
        )) else {
            panic!("a second entry under one id is a port error");
        };
        assert_eq!(error.kind(), PortErrorKind::Refused);
        assert_eq!(
            error.detail(),
            format!("conflict on {:?}", Key::TraceEntry(id))
        );
        assert_eq!(
            store.get(&Key::TraceEntry(id)),
            Ok(first),
            "the refused entry leaves the first one as it was"
        );
    }

    /// Each commit result maps to its kind, with the result's text as the detail.
    #[test]
    fn each_commit_result_has_its_port_error() {
        let task = TaskId::mint(at(1), 1).expect("time 1 has ids");
        let key = Key::TraceEntry(TraceId::mint(at(1), 2).expect("time 1 has ids"));
        for (error, kind) in [
            (CommitError::Conflict(key), PortErrorKind::Refused),
            (CommitError::Fenced(task), PortErrorKind::Refused),
            (CommitError::Invalid, PortErrorKind::Refused),
            (CommitError::Unavailable, PortErrorKind::OutcomeUnknown),
        ] {
            let detail = error.to_string();
            assert_eq!(
                super::commit_refusal(error),
                TraceError::Port(PortError::new(kind, &detail))
            );
        }
    }

    /// The commit lands and its answer is lost: the caller hears `OutcomeUnknown`, and the store holds the entry.
    #[test]
    fn a_commit_that_applies_and_answers_unavailable_is_outcome_unknown() {
        let memory = InMemoryPorts::new(3);
        let flaky = Flaky::over(memory.ports().record_store);
        *locked(&flaky.lose_reply) = true;
        let ports = Ports {
            record_store: flaky.clone(),
            ..memory.ports()
        };
        let home = context(1);
        let error = refusal(kernel(ports).record_trace(
            &home,
            TraceLabel::Output.kind(),
            TracePayload::Bytes(b"landed".to_vec()),
        ));
        assert_eq!(
            error,
            TraceError::Port(PortError::new(
                PortErrorKind::OutcomeUnknown,
                "record store unavailable"
            ))
        );
        assert_eq!(
            *locked(&flaky.attempts),
            1,
            "the kernel submits the commit once"
        );
        assert_eq!(memory.record_store().commits(), 1, "one commit applies");
        let stored = entries(memory.record_store());
        assert_eq!(stored.len(), 1, "the entry landed once");
        let Record::TraceEntry(landed) = stored[0].record() else {
            panic!("a trace entry is stored");
        };
        let hash = ContentHash::of(b"landed");
        assert_eq!(landed.payload_ref, PayloadRef::Stored(hash));
        assert_eq!(
            memory.ports().blob_store.get(home.compartment, &hash),
            Ok(Some(b"landed".to_vec()))
        );
    }

    #[test]
    fn a_write_at_an_id_names_the_key_its_commit_met() {
        let memory = InMemoryPorts::new(3);
        let flaky = Flaky::over(memory.ports().record_store);
        let ports = Ports {
            record_store: flaky.clone(),
            ..memory.ports()
        };
        let kernel = kernel(ports);
        let home = context(1);
        let id = |draw| TraceId::mint(at(1), draw).expect("time 1 has ids");
        let (own, guard, free, other) = (id(1), id(2), id(3), id(4));
        let write = |id, absent: &[TraceId]| {
            kernel.write_entry_at(id, &home, TraceLabel::Input.kind(), b"x", absent)
        };
        assert_eq!(write(guard, &[]), Ok(Written::New));
        let met = Key::TraceEntry(guard);
        assert_eq!(write(own, &[free, guard]), Ok(Written::Guarded(met)));
        assert_eq!(write(own, &[free]), Ok(Written::New));
        assert_eq!(write(own, &[free]), Ok(Written::Taken));
        assert_eq!(entries(memory.record_store()).len(), 2);

        let task = Key::Task(home.task);
        let guarded = |guards: Transaction| {
            kernel.write_guarded_entry(free, &home, TraceLabel::Input.kind(), b"x", &guards)
        };
        let versioned = Transaction::new().check(task.clone(), Expect::Version(7));
        assert_eq!(guarded(versioned), Ok(Written::Guarded(task)));
        let fenced = Transaction::new().fence(home.task, FencingToken::INITIAL);
        assert_eq!(guarded(fenced), Ok(Written::Fenced));
        assert_eq!(entries(memory.record_store()).len(), 2);

        // A store that names a key the commit holds neither as its entry nor as a guard.
        for key in [Key::TraceEntry(other), Key::Task(home.task)] {
            let conflict = CommitError::Conflict(key);
            let detail = conflict.to_string();
            *locked(&flaky.refuse_commit) = Some(conflict);
            assert_eq!(
                write(free, &[own]),
                Err(TraceError::Port(PortError::new(
                    PortErrorKind::Refused,
                    &detail
                )))
            );
        }
    }

    #[test]
    fn a_write_beside_a_put_names_the_put_s_key_and_refuses_a_foreign_one() {
        let memory = InMemoryPorts::new(3);
        let flaky = Flaky::over(memory.ports().record_store);
        let ports = Ports {
            record_store: flaky.clone(),
            ..memory.ports()
        };
        let kernel = kernel(ports);
        let home = context(1);
        let id = |draw| TraceId::mint(at(1), draw).expect("time 1 has ids");
        let (own, other) = (id(1), id(2));
        let row = Spend::new(home.scope, home.compartment, at(1));
        let moved = Transaction::new().put(Record::Spend(row), Expect::Version(7));
        let write =
            || kernel.write_guarded_entry(own, &home, TraceLabel::Input.kind(), b"x", &moved);
        assert_eq!(write(), Ok(Written::Guarded(Key::Spend(home.scope))));
        for key in [Key::TraceEntry(other), Key::Spend(context(2).scope)] {
            let conflict = CommitError::Conflict(key);
            let detail = conflict.to_string();
            *locked(&flaky.refuse_commit) = Some(conflict);
            let refused = PortError::new(PortErrorKind::Refused, &detail);
            assert_eq!(write(), Err(TraceError::Port(refused)));
        }
        assert_eq!(memory.record_store().commits(), 0, "no write applies");
    }

    #[test]
    fn an_id_past_the_clock_range_is_unavailable() {
        let memory = InMemoryPorts::new(3);
        memory.clock().set(at(1 << 48));
        let error = refusal(kernel(memory.ports()).record_trace(
            &context(1),
            TraceLabel::Output.kind(),
            TracePayload::Bytes(vec![]),
        ));
        assert_eq!(error, TraceError::IdUnavailable);
        assert_eq!(memory.record_store().commits(), 0);
    }

    #[test]
    fn a_request_entry_is_a_part_of_its_manifest_bytes() {
        let ports = InMemoryPorts::new(3).ports();
        let kernel = kernel(ports);
        let home = context(1);
        let part = output(&kernel, &home, b"answer");
        let answer = ContentHash::of(b"answer");
        let first = Manifest::new(vec![EvidenceRef::Trace(part)], vec![1], 6, answer)
            .expect("one breakpoint");
        let request = kernel
            .record_model_request(&home, &first)
            .expect("the request is recorded");
        let whole = [b"answer".as_slice(), &bytes_of(&first)].concat();
        let second = Manifest::new(
            vec![EvidenceRef::Trace(part), EvidenceRef::Trace(request)],
            vec![1, 2],
            whole.len() as u64,
            ContentHash::of(&whole),
        )
        .expect("rising breakpoints");
        let id = kernel
            .record_model_request(&home, &second)
            .expect("the request is recorded");
        let prompt = kernel.rebuild_prompt(id).expect("the prompt rebuilds");
        assert_eq!(prompt.bytes(), whole);
        assert_eq!(prompt.breakpoint_offsets(), [6, whole.len() as u64]);
    }

    #[test]
    fn a_request_of_no_parts_records_and_rebuilds_empty() {
        let kernel = kernel(InMemoryPorts::new(3).ports());
        let home = context(1);
        let empty = Manifest::new(vec![], vec![], 0, ContentHash::of(b"")).expect("no breakpoints");
        let id = kernel
            .record_model_request(&home, &empty)
            .expect("the request is recorded");
        let prompt = kernel.rebuild_prompt(id).expect("the prompt rebuilds");
        assert_eq!(
            (prompt.bytes(), prompt.breakpoint_offsets()),
            (&[][..], &[][..])
        );
    }

    /// Recording and rebuilding a request both reject a foreign event or trace entry even when the request's
    /// compartment holds identical bytes.
    #[test]
    fn a_part_is_read_in_the_requests_compartment_alone() {
        let ports = InMemoryPorts::new(3).ports();
        let kernel = kernel(ports.clone());
        let (home, away) = (context(1), context(100));
        assert_ne!(home.compartment, away.compartment);
        let event = |draw: u128, context: &TraceContext| {
            let hash = ports
                .blob_store
                .put(context.compartment, b"event")
                .expect("the blob store takes the blob");
            let id = EventId::mint(at(1), draw).expect("time 1 has ids");
            let delivery = DeliveryId::new(
                SourceId::new("session").expect("a source name"),
                DeliveryKey::new(&format!("d{draw}")).expect("a delivery key"),
            );
            let kind = EventKind::new("message").expect("a label");
            let (scope, compartment) = (context.scope, context.compartment);
            let record = Event::new(id, delivery, kind, hash, scope, compartment, at(1));
            let put = Transaction::new().put(Record::Event(record), Expect::Absent);
            ports.record_store.commit(put).expect("the event commits");
            id
        };
        let request = |parts: Vec<EvidenceRef>| {
            Manifest::new(parts, vec![], 11, ContentHash::of(b"eventanswer"))
                .expect("no breakpoints")
        };
        let local = request(vec![
            EvidenceRef::Event(event(1, &home)),
            EvidenceRef::Trace(output(&kernel, &home, b"answer")),
        ]);
        let id = kernel
            .record_model_request(&home, &local)
            .expect("the request is recorded");
        let prompt = kernel.rebuild_prompt(id).expect("the prompt rebuilds");
        assert_eq!(prompt.bytes(), b"eventanswer");

        let (foreign_event, foreign_entry) = (event(2, &away), output(&kernel, &away, b"answer"));
        let rows = [
            (vec![EvidenceRef::Event(foreign_event), local.parts()[1]], 0),
            (vec![local.parts()[0], EvidenceRef::Trace(foreign_entry)], 1),
        ];
        for (parts, index) in rows {
            let manifest = request(parts);
            assert_eq!(
                refusal(kernel.record_model_request(&home, &manifest)),
                TraceError::ForeignPart(index)
            );
            let payload = TracePayload::Bytes(bytes_of(&manifest));
            let id = kernel
                .record_trace(&home, TraceLabel::Request.kind(), payload)
                .expect("the entry is recorded");
            assert_eq!(
                refusal(kernel.rebuild_prompt(id)),
                TraceError::ForeignPart(index)
            );
        }
    }

    /// The bound is checked before any part is read: the parts name nothing stored, and the refusal is the
    /// manifest's length, with no put and no commit.
    #[test]
    fn a_manifest_past_its_bound_is_refused_before_any_read() {
        let faulty = Arc::new(Faulty::default());
        let memory = InMemoryPorts::new(3);
        let ports = Ports {
            blob_store: faulty.clone(),
            ..memory.ports()
        };
        let parts =
            vec![EvidenceRef::Blob(ContentHash::of(b"never put")); MAX_MANIFEST_LEN / 33 + 1];
        let long = Manifest::new(parts, vec![], 0, ContentHash::of(b"")).expect("no breakpoints");
        assert_eq!(
            refusal(kernel(ports).record_model_request(&context(1), &long)),
            TraceError::MalformedManifest(ManifestError::TooLong)
        );
        assert_eq!((faulty.puts(), memory.record_store().commits()), (0, 0));
    }

    #[test]
    fn the_rebuild_checks_the_manifest_and_each_part_against_its_hash() {
        let faulty = Arc::new(Faulty::default());
        let memory = InMemoryPorts::new(3);
        let ports = Ports {
            blob_store: faulty.clone(),
            ..memory.ports()
        };
        let kernel = kernel(ports.clone());
        let home = context(1);
        let head = ports
            .blob_store
            .put(home.compartment, b"head")
            .expect("the blob store takes the blob");
        let part = output(&kernel, &home, b"part");
        let parts = vec![EvidenceRef::Blob(head), EvidenceRef::Trace(part)];
        let manifest =
            Manifest::new(parts, vec![], 8, ContentHash::of(b"headpart")).expect("no breakpoints");
        let manifest_hash = ContentHash::of(&bytes_of(&manifest));

        // At recording, a part whose bytes do not match its hash is refused before any write.
        faulty.tamper(ContentHash::of(b"part"));
        let (puts, commits) = (faulty.puts(), memory.record_store().commits());
        assert_eq!(
            refusal(kernel.record_model_request(&home, &manifest)),
            TraceError::PartMismatch(1)
        );
        assert_eq!(
            (faulty.puts(), memory.record_store().commits()),
            (puts, commits)
        );
        assert_eq!(
            ports.blob_store.get(home.compartment, &manifest_hash),
            Ok(None)
        );

        *locked(&faulty.tamper) = None;
        let request = kernel
            .record_model_request(&home, &manifest)
            .expect("the request is recorded");
        faulty.tamper(manifest_hash);
        assert_eq!(
            refusal(kernel.rebuild_prompt(request)),
            TraceError::MalformedManifest(ManifestError::NotItsHash)
        );
        faulty.tamper(ContentHash::of(b"part"));
        assert_eq!(
            refusal(kernel.rebuild_prompt(request)),
            TraceError::PartMismatch(1)
        );
        *locked(&faulty.tamper) = None;

        // Valid manifest bytes under any kind but `request` are no request.
        for kind in [
            TraceLabel::Checkpoint.kind(),
            TraceKind::new("tool").expect("a label"),
        ] {
            let payload = TracePayload::Bytes(bytes_of(&manifest));
            let id = kernel
                .record_trace(&home, kind, payload)
                .expect("the entry is recorded");
            assert_eq!(refusal(kernel.rebuild_prompt(id)), TraceError::NotARequest);
        }

        let newer = [&[0x02][..], &bytes_of(&manifest)[1..]].concat();
        let payload = TracePayload::Bytes(newer);
        let id = kernel
            .record_trace(&home, TraceLabel::Request.kind(), payload)
            .expect("the entry is recorded");
        assert_eq!(
            refusal(kernel.rebuild_prompt(id)),
            TraceError::MalformedManifest(ManifestError::NewerFormat {
                stored: 2,
                reader: MANIFEST_FORMAT
            })
        );

        let missing = TraceId::mint(at(1), 5).expect("time 1 has ids");
        let entry = TraceEntry::new(
            missing,
            home.task,
            home.run,
            TraceLabel::Request.kind(),
            PayloadRef::Stored(ContentHash::of(b"never put")),
            home.cost,
            home.scope,
            home.compartment,
            at(0),
        );
        let put = Transaction::new().put(Record::TraceEntry(entry), Expect::Absent);
        ports.record_store.commit(put).expect("the entry commits");
        assert_eq!(
            refusal(kernel.rebuild_prompt(missing)),
            TraceError::MissingManifest
        );
    }

    /// Each port failure comes back as `TraceError::Port` with the adapter's own error, and a failure before the
    /// commit commits nothing.
    #[test]
    fn a_failed_read_or_put_is_the_ports_own_error() {
        let memory = InMemoryPorts::new(3);
        let faulty = Arc::new(Faulty::default());
        let flaky = Flaky::over(memory.ports().record_store);
        let ports = Ports {
            blob_store: faulty.clone(),
            record_store: flaky.clone(),
            ..memory.ports()
        };
        let kernel = kernel(ports.clone());
        let home = context(1);
        let blob = ports
            .blob_store
            .put(home.compartment, b"head")
            .expect("the blob store takes the blob");
        let part = output(&kernel, &home, b"tail");
        let manifest = Manifest::new(
            vec![EvidenceRef::Blob(blob), EvidenceRef::Trace(part)],
            vec![2],
            8,
            ContentHash::of(b"headtail"),
        )
        .expect("one breakpoint");
        let request = kernel
            .record_model_request(&home, &manifest)
            .expect("the request is recorded");
        let failed = PortError::new(PortErrorKind::Unavailable, "the put failed");
        let read_failed = PortError::new(PortErrorKind::OutcomeUnknown, READ_FAILED);

        let commits = memory.record_store().commits();
        *locked(&faulty.fail_put) = Some(failed.clone());
        let payload = TracePayload::Bytes(b"lost".to_vec());
        let kind = TraceLabel::Output.kind();
        assert_eq!(
            refusal(kernel.record_trace(&home, kind, payload)),
            TraceError::Port(failed.clone())
        );
        assert_eq!(
            refusal(kernel.record_model_request(&home, &manifest)),
            TraceError::Port(failed)
        );
        assert_eq!(
            memory.record_store().commits(),
            commits,
            "a failed put commits nothing"
        );
        *locked(&faulty.fail_put) = None;

        // A blob read that fails, including one an integrity-checking adapter refuses, is the adapter's error.
        let manifest_hash = ContentHash::of(&bytes_of(&manifest));
        let refused = PortError::new(PortErrorKind::Refused, "the blob does not match its hash");
        for error in [read_failed.clone(), refused] {
            for hash in [blob, ContentHash::of(b"tail"), manifest_hash] {
                *locked(&faulty.fail_get) = Some((hash, error.clone()));
                assert_eq!(
                    refusal(kernel.rebuild_prompt(request)),
                    TraceError::Port(error.clone())
                );
                if hash != manifest_hash {
                    assert_eq!(
                        refusal(kernel.record_model_request(&home, &manifest)),
                        TraceError::Port(error.clone())
                    );
                }
            }
        }
        *locked(&faulty.fail_get) = None;

        for key in [Key::TraceEntry(request), Key::TraceEntry(part)] {
            *locked(&flaky.fail_get) = Some(key);
            assert_eq!(
                refusal(kernel.rebuild_prompt(request)),
                TraceError::Port(read_failed.clone())
            );
        }
        *locked(&flaky.fail_get) = Some(Key::TraceEntry(part));
        assert_eq!(
            refusal(kernel.record_model_request(&home, &manifest)),
            TraceError::Port(read_failed)
        );
        *locked(&flaky.fail_get) = None;

        *locked(&flaky.fail_now) = true;
        let payload = TracePayload::Bytes(b"late".to_vec());
        let kind = TraceLabel::Output.kind();
        assert_eq!(
            refusal(kernel.record_trace(&home, kind, payload)),
            TraceError::Port(PortError::new(PortErrorKind::Unavailable, READ_FAILED))
        );
        assert_eq!(
            memory.record_store().commits(),
            commits,
            "a failed read commits nothing"
        );
    }

    /// A request whose manifest is exactly the bound records and rebuilds: one empty blob listed 31,773 times with
    /// breakpoints 1 to 29 is 1,048,576 bytes. One more breakpoint is one byte past the bound, refused before any
    /// part is read or anything is written.
    #[test]
    fn a_manifest_at_its_bound_records_and_one_byte_more_does_not() {
        let faulty = Arc::new(Faulty::default());
        let memory = InMemoryPorts::new(3);
        let ports = Ports {
            blob_store: faulty.clone(),
            ..memory.ports()
        };
        let home = context(1);
        let empty = ports
            .blob_store
            .put(home.compartment, b"")
            .expect("the blob store takes the blob");
        let parts = vec![EvidenceRef::Blob(empty); 31_773];
        let at_bound = |breakpoints: u64| {
            Manifest::new(
                parts.clone(),
                (1..=breakpoints).collect(),
                0,
                ContentHash::of(b""),
            )
            .expect("rising breakpoints within the parts")
        };
        let exact = at_bound(29);
        assert_eq!(bytes_of(&exact).len(), 1_048_576);
        let kernel = kernel(ports);
        let id = kernel
            .record_model_request(&home, &exact)
            .expect("a manifest at the bound is recorded");
        let prompt = kernel.rebuild_prompt(id).expect("the prompt rebuilds");
        assert_eq!(prompt.bytes(), b"");
        assert_eq!(prompt.breakpoint_offsets(), &[0; 29]);

        let (gets, puts, commits) = (
            faulty.gets(),
            faulty.puts(),
            memory.record_store().commits(),
        );
        assert_eq!(
            refusal(kernel.record_model_request(&home, &at_bound(30))),
            TraceError::MalformedManifest(ManifestError::TooLong)
        );
        assert_eq!(
            (
                faulty.gets(),
                faulty.puts(),
                memory.record_store().commits()
            ),
            (gets, puts, commits),
            "the refusal reads no part and writes nothing"
        );
    }

    /// `Within(n)` means `get_within` returned `n` bytes.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Read {
        Absent,
        Within(usize),
        Longer(u64),
    }

    /// `Listing` records the hash, bound, and `Read` outcome for each `get_within` call that returns `Ok`, and
    /// panics on each `get` call.
    #[derive(Default)]
    struct Listing {
        inner: InMemoryBlobStore,
        reads: Mutex<Vec<(ContentHash, u64, Read)>>,
    }

    impl Listing {
        fn taken(&self) -> Vec<(ContentHash, u64, Read)> {
            std::mem::take(&mut *locked(&self.reads))
        }
    }

    impl BlobStore for Listing {
        fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
            self.inner.put(compartment, bytes)
        }

        fn get(
            &self,
            _compartment: CompartmentId,
            hash: &ContentHash,
        ) -> Result<Option<Vec<u8>>, PortError> {
            panic!("the trace path reads {hash:?} through get");
        }

        fn get_within(
            &self,
            compartment: CompartmentId,
            hash: &ContentHash,
            bound: u64,
        ) -> Result<BoundedBlob, PortError> {
            let answer = self.inner.get_within(compartment, hash, bound)?;
            let read = match &answer {
                BoundedBlob::Absent => Read::Absent,
                BoundedBlob::Within(bytes) => Read::Within(bytes.len()),
                BoundedBlob::Longer(len) => Read::Longer(*len),
            };
            locked(&self.reads).push((*hash, bound, read));
            Ok(answer)
        }
    }

    fn listed() -> (Arc<Listing>, InMemoryPorts, Kernel) {
        let listing = Arc::new(Listing::default());
        let memory = InMemoryPorts::new(3);
        let ports = Ports {
            blob_store: listing.clone(),
            ..memory.ports()
        };
        (listing, memory, kernel(ports))
    }

    #[test]
    fn a_stored_manifest_past_its_bound_is_refused_by_its_length_alone() {
        let (listing, _memory, kernel) = listed();
        let home = context(1);
        let bound = MAX_MANIFEST_LEN as u64;
        let longer = MAX_MANIFEST_LEN + 1;
        for head in [&[0x01][..], &[0x02], &[0xff; 10]] {
            let mut blob = head.to_vec();
            blob.resize(longer, 0);
            let hash = ContentHash::of(&blob);
            let payload = TracePayload::Bytes(blob);
            let id = kernel
                .record_trace(&home, TraceLabel::Request.kind(), payload)
                .expect("the entry is recorded");
            listing.taken();
            assert_eq!(
                refusal(kernel.rebuild_prompt(id)),
                TraceError::MalformedManifest(ManifestError::TooLong),
                "a blob that opens with {head:?}"
            );
            assert_eq!(
                listing.taken(),
                [(hash, bound, Read::Longer(longer as u64))],
                "one read within the bound, which returns no byte"
            );
        }

        let empty = listing
            .put(home.compartment, b"")
            .expect("the blob store takes the blob");
        let exact = Manifest::new(
            vec![EvidenceRef::Blob(empty); 31_773],
            (1..=29).collect(),
            0,
            ContentHash::of(b""),
        )
        .expect("rising breakpoints within the parts");
        let bytes = bytes_of(&exact);
        assert_eq!(bytes.len(), MAX_MANIFEST_LEN);
        let id = kernel
            .record_model_request(&home, &exact)
            .expect("a manifest at the bound is recorded");
        listing.taken();
        let prompt = kernel.rebuild_prompt(id).expect("the prompt rebuilds");
        assert_eq!(prompt.bytes(), b"");
        let reads = listing.taken();
        assert_eq!(
            reads.first(),
            Some(&(
                ContentHash::of(&bytes),
                bound,
                Read::Within(MAX_MANIFEST_LEN)
            )),
            "the manifest at the bound is returned whole"
        );
        assert_eq!(reads.len(), 1 + 31_773, "the manifest and each part once");
    }

    #[test]
    fn a_part_longer_than_what_is_left_is_counted_and_not_copied() {
        let (listing, memory, kernel) = listed();
        let home = context(1);
        let blob = |bytes: &[u8]| {
            listing
                .put(home.compartment, bytes)
                .expect("the blob store takes the blob")
        };
        let (a, b, c) = (blob(b"abc"), blob(b"bbbbb"), blob(b"cc"));
        let (d, empty, x) = (blob(b"dddd"), blob(b""), blob(b"xxxxx"));
        let e = output(&kernel, &home, b"eee");
        let e_hash = ContentHash::of(b"eee");
        let missing = ContentHash::of(b"never put");
        let rows = [
            (
                "a middle part passes the stated length",
                vec![
                    EvidenceRef::Blob(a),
                    EvidenceRef::Blob(b),
                    EvidenceRef::Blob(c),
                ],
                (6, ContentHash::of(b"abcbbb")),
                vec![
                    (a, 6, Read::Within(3)),
                    (b, 3, Read::Longer(5)),
                    (c, 0, Read::Longer(2)),
                ],
                TraceError::LengthMismatch {
                    stated: 6,
                    actual: 10,
                },
            ),
            (
                "the last part passes it behind a part that fills it",
                vec![EvidenceRef::Blob(d), EvidenceRef::Trace(e)],
                (4, ContentHash::of(b"dddd")),
                vec![(d, 4, Read::Within(4)), (e_hash, 0, Read::Longer(3))],
                TraceError::LengthMismatch {
                    stated: 4,
                    actual: 7,
                },
            ),
            (
                "the last part passes it behind an empty first part",
                vec![EvidenceRef::Blob(empty), EvidenceRef::Blob(x)],
                (3, ContentHash::of(b"xxx")),
                vec![(empty, 3, Read::Within(0)), (x, 3, Read::Longer(5))],
                TraceError::LengthMismatch {
                    stated: 3,
                    actual: 5,
                },
            ),
            (
                "a missing part behind a part that passes it",
                vec![
                    EvidenceRef::Blob(a),
                    EvidenceRef::Blob(b),
                    EvidenceRef::Blob(missing),
                ],
                (6, ContentHash::of(b"abcbbb")),
                vec![
                    (a, 6, Read::Within(3)),
                    (b, 3, Read::Longer(5)),
                    (missing, 0, Read::Absent),
                ],
                TraceError::MissingPart(2),
            ),
        ];
        for (row, parts, (stated, prompt_hash), reads, refused) in rows {
            let manifest =
                Manifest::new(parts, vec![], stated, prompt_hash).expect("no breakpoints");
            let bytes = bytes_of(&manifest);
            let commits = memory.record_store().commits();
            listing.taken();
            assert_eq!(
                refusal(kernel.record_model_request(&home, &manifest)),
                refused,
                "{row}: the recording"
            );
            assert_eq!(listing.taken(), reads, "{row}: the recording's reads");
            assert_eq!(
                (
                    memory.record_store().commits(),
                    listing
                        .inner
                        .get(home.compartment, &ContentHash::of(&bytes))
                ),
                (commits, Ok(None)),
                "{row}: the refused recording writes no entry and no manifest"
            );

            let payload = TracePayload::Bytes(bytes.clone());
            let id = kernel
                .record_trace(&home, TraceLabel::Request.kind(), payload)
                .expect("the entry is recorded");
            listing.taken();
            assert_eq!(
                refusal(kernel.rebuild_prompt(id)),
                refused,
                "{row}: the rebuild"
            );
            let manifest_read = (
                ContentHash::of(&bytes),
                MAX_MANIFEST_LEN as u64,
                Read::Within(bytes.len()),
            );
            assert_eq!(
                listing.taken(),
                [vec![manifest_read], reads].concat(),
                "{row}: the rebuild's reads"
            );
        }
    }

    #[test]
    fn a_part_longer_than_what_is_left_is_counted_ahead_of_its_hash_check() {
        let faulty = Arc::new(Faulty::default());
        let memory = InMemoryPorts::new(3);
        let ports = Ports {
            blob_store: faulty.clone(),
            ..memory.ports()
        };
        let kernel = kernel(ports);
        let home = context(1);
        let head = faulty
            .put(home.compartment, b"head")
            .expect("the blob store takes the blob");
        let part = output(&kernel, &home, b"part");
        faulty.tamper(ContentHash::of(b"part"));
        let parts = vec![EvidenceRef::Blob(head), EvidenceRef::Trace(part)];
        for (stated, refused) in [
            (8, TraceError::PartMismatch(1)),
            (
                6,
                TraceError::LengthMismatch {
                    stated: 6,
                    actual: 8,
                },
            ),
        ] {
            let manifest =
                Manifest::new(parts.clone(), vec![], stated, ContentHash::of(b"headpart"))
                    .expect("no breakpoints");
            assert_eq!(
                refusal(kernel.record_model_request(&home, &manifest)),
                refused,
                "the recording, stated {stated}"
            );
            let payload = TracePayload::Bytes(bytes_of(&manifest));
            let id = kernel
                .record_trace(&home, TraceLabel::Request.kind(), payload)
                .expect("the entry is recorded");
            assert_eq!(
                refusal(kernel.rebuild_prompt(id)),
                refused,
                "the rebuild, stated {stated}"
            );
        }
    }

    struct Understating {
        inner: InMemoryBlobStore,
        understated: ContentHash,
        reported: Option<u64>,
    }

    impl BlobStore for Understating {
        fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
            self.inner.put(compartment, bytes)
        }

        fn get(
            &self,
            compartment: CompartmentId,
            hash: &ContentHash,
        ) -> Result<Option<Vec<u8>>, PortError> {
            self.inner.get(compartment, hash)
        }

        fn get_within(
            &self,
            compartment: CompartmentId,
            hash: &ContentHash,
            bound: u64,
        ) -> Result<BoundedBlob, PortError> {
            if *hash == self.understated {
                return Ok(BoundedBlob::Longer(self.reported.unwrap_or(bound)));
            }
            self.inner.get_within(compartment, hash, bound)
        }
    }

    fn understating(
        understated: ContentHash,
        reported: Option<u64>,
    ) -> (Arc<Understating>, InMemoryPorts, Kernel) {
        let store = Arc::new(Understating {
            inner: InMemoryBlobStore::new(),
            understated,
            reported,
        });
        let memory = InMemoryPorts::new(3);
        let ports = Ports {
            blob_store: store.clone(),
            ..memory.ports()
        };
        let home = context(1).compartment;
        for bytes in [&b"abc"[..], b"xy"] {
            store
                .put(home, bytes)
                .expect("the blob store takes the blob");
        }
        (store, memory, kernel(ports))
    }

    #[test]
    fn a_longer_answer_within_the_bound_is_refused_and_counts_no_part() {
        let (abc, xy) = (ContentHash::of(b"abc"), ContentHash::of(b"xy"));
        let home = context(1);
        let manifest = |parts: [ContentHash; 2], stated: u64, prompt: &[u8]| {
            let parts = parts.map(EvidenceRef::Blob).to_vec();
            Manifest::new(parts, vec![], stated, ContentHash::of(prompt)).expect("no breakpoints")
        };
        let refused = TraceError::Port(PortError::new(
            PortErrorKind::OutcomeUnknown,
            "the blob store answered a length within the bound as longer",
        ));
        for (row, manifest, reported) in [
            ("the bound 2", manifest([abc, xy], 5, b"abcxy"), None),
            ("the bound 0", manifest([abc, xy], 3, b"abc"), None),
            (
                "0 below the bound 3",
                manifest([xy, abc], 3, b"abc"),
                Some(0),
            ),
        ] {
            let (store, memory, kernel) = understating(xy, reported);
            let bytes = bytes_of(&manifest);
            let commits = memory.record_store().commits();
            assert_eq!(
                refusal(kernel.record_model_request(&home, &manifest)),
                refused,
                "{row}: the recording"
            );
            assert_eq!(
                (
                    memory.record_store().commits(),
                    store.inner.get(home.compartment, &ContentHash::of(&bytes))
                ),
                (commits, Ok(None)),
                "{row}: the refused recording writes no entry and no manifest"
            );
            let payload = TracePayload::Bytes(bytes);
            let id = kernel
                .record_trace(&home, TraceLabel::Request.kind(), payload)
                .expect("the entry is recorded");
            assert_eq!(
                refusal(kernel.rebuild_prompt(id)),
                refused,
                "{row}: the rebuild"
            );
        }

        let bytes = bytes_of(&manifest([abc, xy], 5, b"abcxy"));
        let (_store, _memory, kernel) = understating(ContentHash::of(&bytes), None);
        let payload = TracePayload::Bytes(bytes);
        let id = kernel
            .record_trace(&home, TraceLabel::Request.kind(), payload)
            .expect("the entry is recorded");
        assert_eq!(
            refusal(kernel.rebuild_prompt(id)),
            refused,
            "a stored manifest answered by a length within its bound"
        );
    }

    #[test]
    fn what_is_left_is_the_stated_length_less_the_sum_and_0_past_it() {
        let stated = |total_len| {
            Manifest::new(vec![], vec![], total_len, ContentHash::of(b"")).expect("no breakpoints")
        };
        let ten = stated(10);
        assert_eq!(
            [0, 3, 10, 11].map(|sum| super::left(&ten, sum)),
            [10, 7, 0, 0]
        );
        assert_eq!(
            super::left(&stated(u64::MAX), (1 << 64) + 5),
            0,
            "a sum past u64::MAX leaves 0"
        );
    }
}
