use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::record_store::{CommitError, Expect, Record, Transaction, Versioned};
use tod_core::records::{
    CompartmentId, ContentHash, EvidenceRef, Key, PayloadRef, TraceEntry, TraceId, TraceKind,
};
use tod_core::trace::{Manifest, Prompt, TraceContext, TraceError, TraceLabel, TracePayload};

use crate::{Kernel, KernelError};

impl Kernel {
    pub fn record_trace(
        &self,
        context: &TraceContext,
        kind: TraceKind,
        payload: TracePayload,
    ) -> Result<TraceId, KernelError> {
        Ok(self.write_entry(context, kind, payload)?)
    }

    pub fn record_model_request(
        &self,
        context: &TraceContext,
        manifest: &Manifest,
    ) -> Result<TraceId, KernelError> {
        Ok(self.write_request(context, manifest)?)
    }

    pub fn rebuild_prompt(&self, trace: TraceId) -> Result<Prompt, KernelError> {
        Ok(self.rebuild(trace)?)
    }

    fn write_request(
        &self,
        context: &TraceContext,
        manifest: &Manifest,
    ) -> Result<TraceId, TraceError> {
        let mut actual: u64 = 0;
        for (index, part) in manifest.parts().iter().enumerate() {
            actual += self.read_part(context.compartment, index, part)?.len() as u64;
        }
        manifest.check_len(actual)?;
        let payload = TracePayload::Bytes(manifest.to_bytes());
        self.write_entry(context, TraceLabel::Request.kind(), payload)
    }

    fn rebuild(&self, trace: TraceId) -> Result<Prompt, TraceError> {
        let Some(Record::TraceEntry(entry)) = self
            .ports
            .record_store
            .get(&Key::TraceEntry(trace))?
            .map(Versioned::into_record)
        else {
            return Err(TraceError::UnknownTrace);
        };
        let (Some(TraceLabel::Request), PayloadRef::Stored(hash)) =
            (TraceLabel::of(&entry.kind), &entry.payload_ref)
        else {
            return Err(TraceError::NotARequest);
        };
        let bytes = self
            .ports
            .blob_store
            .get(entry.compartment, hash)?
            .ok_or(TraceError::MissingManifest)?;
        let manifest = Manifest::from_blob(&bytes, hash).map_err(TraceError::MalformedManifest)?;
        manifest.rebuild(|index, part| self.read_part(entry.compartment, index, part))
    }

    fn read_part(
        &self,
        compartment: CompartmentId,
        index: usize,
        part: &EvidenceRef,
    ) -> Result<Vec<u8>, TraceError> {
        let hash = match *part {
            EvidenceRef::Blob(hash) => hash,
            EvidenceRef::Event(id) => match self.part_record(&Key::Event(id), index)? {
                Record::Event(event) if event.compartment == compartment => event.payload_hash,
                _ => return Err(TraceError::ForeignPart(index)),
            },
            EvidenceRef::Trace(id) => match self.part_record(&Key::TraceEntry(id), index)? {
                Record::TraceEntry(entry) if entry.compartment == compartment => {
                    match entry.payload_ref {
                        PayloadRef::Stored(hash) => hash,
                        PayloadRef::Fetchable { .. } => {
                            return Err(TraceError::PointerPart(index));
                        }
                    }
                }
                _ => return Err(TraceError::ForeignPart(index)),
            },
        };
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
        let payload_ref = match payload {
            TracePayload::Bytes(bytes) => {
                PayloadRef::Stored(self.ports.blob_store.put(context.compartment, &bytes)?)
            }
            TracePayload::Pointer { locator, hash } => PayloadRef::Fetchable { locator, hash },
        };
        let id = TraceId::mint(self.ports.clock.now(), self.ports.entropy.next_u128())
            .ok_or(TraceError::IdUnavailable)?;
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
        entry.model_version.clone_from(&context.model_version);
        entry
            .instruction_version
            .clone_from(&context.instruction_version);
        let put = Transaction::new().put(Record::TraceEntry(entry), Expect::Absent);
        self.ports
            .record_store
            .commit(put)
            .map_err(commit_refusal)?;
        Ok(id)
    }
}

fn commit_refusal(error: CommitError) -> TraceError {
    let kind = match error {
        CommitError::Unavailable => PortErrorKind::Unavailable,
        _ => PortErrorKind::Refused,
    };
    TraceError::Port(PortError::new(kind, &error.to_string()))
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
    use tod_core::ports::blob_store::{BlobStore, InMemoryBlobStore};
    use tod_core::ports::entropy::Entropy;
    use tod_core::ports::record_store::{Expect, Record, Transaction};
    use tod_core::ports::wiring::{InMemoryPorts, Ports};
    use tod_core::records::{
        CompartmentId, ContentHash, Cost, EvidenceRef, InstructionVersion, Key, ModelVersion,
        PayloadRef, RunId, ScopeId, TaskId, Timestamp, TraceEntry, TraceId, WorkerId,
    };
    use tod_core::trace::{
        MANIFEST_FORMAT, Manifest, ManifestError, TraceContext, TraceError, TraceLabel,
        TracePayload,
    };

    use crate::{Kernel, KernelError};

    fn at(millis: u64) -> Timestamp {
        Timestamp::from_millis(millis)
    }

    fn context(draw: u128) -> TraceContext {
        let scope = ScopeId::mint(at(1), draw).expect("time 1 has ids");
        TraceContext {
            task: TaskId::mint(at(1), draw + 10).expect("time 1 has ids"),
            run: RunId::mint(at(1), draw + 20).expect("time 1 has ids"),
            cost: Cost::from_billionths(42),
            scope,
            compartment: CompartmentId::of(scope),
            model_version: Some(ModelVersion::new("model-7").expect("a version")),
            instruction_version: Some(InstructionVersion::new("rules-3").expect("a version")),
        }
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

    fn output(kernel: &Kernel, context: &TraceContext, bytes: &[u8]) -> TraceId {
        let payload = TracePayload::Bytes(bytes.to_vec());
        kernel
            .record_trace(context, TraceLabel::Output.kind(), payload)
            .expect("the output is recorded")
    }

    fn entry(ports: &Ports, id: TraceId) -> TraceEntry {
        match ports
            .record_store
            .get(&Key::TraceEntry(id))
            .expect("the store reads")
        {
            Some(row) => match row.into_record() {
                Record::TraceEntry(entry) => entry,
                other => panic!("a trace entry was expected, got {other:?}"),
            },
            None => panic!("the entry is stored"),
        }
    }

    /// An entropy port that gives one draw every time, so two entries minted at one time share an id.
    struct Constant;

    impl Entropy for Constant {
        fn next_u128(&self) -> u128 {
            7
        }
    }

    /// A blob port whose `get` returns the bytes of one hash with their last byte flipped.
    #[derive(Default)]
    struct Tampered {
        inner: InMemoryBlobStore,
        hash: Mutex<Option<ContentHash>>,
    }

    impl Tampered {
        fn tamper(&self, hash: ContentHash) {
            *self.hash.lock().unwrap_or_else(PoisonError::into_inner) = Some(hash);
        }
    }

    impl BlobStore for Tampered {
        fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
            self.inner.put(compartment, bytes)
        }

        fn get(
            &self,
            compartment: CompartmentId,
            hash: &ContentHash,
        ) -> Result<Option<Vec<u8>>, PortError> {
            let mut bytes = self.inner.get(compartment, hash)?;
            if *self.hash.lock().unwrap_or_else(PoisonError::into_inner) == Some(*hash)
                && let Some(last) = bytes.as_mut().and_then(|bytes| bytes.last_mut())
            {
                *last ^= 1;
            }
            Ok(bytes)
        }
    }

    #[test]
    fn an_entry_holds_its_context_and_the_store_time() {
        let memory = InMemoryPorts::new(3);
        memory.record_store().set(at(5_000));
        memory.clock().set(at(9_000));
        let ports = memory.ports();
        let home = context(1);
        let id = output(&kernel(ports.clone()), &home, b"model output");
        let stored = entry(&ports, id);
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
                PortErrorKind::Unavailable,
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
        let kernel = kernel(constant);
        let id = output(&kernel, &home, b"once");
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
        let whole = [b"answer".as_slice(), &first.to_bytes()].concat();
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
    fn the_rebuild_checks_the_manifest_and_each_part_against_its_hash() {
        let tampered = Arc::new(Tampered::default());
        let ports = Ports {
            blob_store: tampered.clone(),
            ..InMemoryPorts::new(3).ports()
        };
        let kernel = kernel(ports.clone());
        let home = context(1);
        let part = output(&kernel, &home, b"part");
        let parts = vec![EvidenceRef::Trace(part)];
        let manifest =
            Manifest::new(parts, vec![], 4, ContentHash::of(b"part")).expect("no breakpoints");
        let request = kernel
            .record_model_request(&home, &manifest)
            .expect("the request is recorded");
        tampered.tamper(ContentHash::of(&manifest.to_bytes()));
        assert_eq!(
            refusal(kernel.rebuild_prompt(request)),
            TraceError::MalformedManifest(ManifestError::NotItsHash)
        );
        tampered.tamper(ContentHash::of(b"part"));
        assert_eq!(
            refusal(kernel.rebuild_prompt(request)),
            TraceError::PartMismatch(0)
        );

        let newer = [&[0x02][..], &manifest.to_bytes()[1..]].concat();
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
}
