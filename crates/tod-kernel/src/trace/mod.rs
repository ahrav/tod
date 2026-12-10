use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::record_store::{CommitError, Expect, Record, Transaction};
use tod_core::records::{
    CompartmentId, ContentHash, EvidenceRef, Key, PayloadRef, TraceEntry, TraceId, TraceKind,
};
use tod_core::trace::{
    Manifest, ManifestError, Prompt, TraceContext, TraceError, TraceLabel, TracePayload,
};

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
        let mut actual: u64 = 0;
        for (index, part) in manifest.parts().iter().enumerate() {
            actual += self.read_part(context.compartment, index, part)?.len() as u64;
        }
        if actual != manifest.total_len() {
            return Err(TraceError::LengthMismatch {
                stated: manifest.total_len(),
                actual,
            }
            .into());
        }
        let payload = TracePayload::Bytes(manifest.to_bytes());
        Ok(self.write_entry(context, TraceLabel::Request.kind(), payload)?)
    }

    pub fn rebuild_prompt(&self, trace: TraceId) -> Result<Prompt, KernelError> {
        let store = &self.ports.record_store;
        let Some(Record::TraceEntry(entry)) = store
            .get(&Key::TraceEntry(trace))
            .map_err(TraceError::Port)?
            .map(|versioned| versioned.into_record())
        else {
            return Err(TraceError::UnknownTrace.into());
        };
        let PayloadRef::Stored(hash) = entry.payload_ref else {
            return Err(TraceError::NotARequest.into());
        };
        if TraceLabel::of(&entry.kind) != Some(TraceLabel::Request) {
            return Err(TraceError::NotARequest.into());
        }
        let bytes = self
            .ports
            .blob_store
            .get(entry.compartment, &hash)
            .map_err(TraceError::Port)?
            .ok_or(TraceError::MissingManifest)?;
        if ContentHash::of(&bytes) != hash {
            return Err(TraceError::MalformedManifest(ManifestError::NotItsHash).into());
        }
        let manifest = Manifest::from_bytes(&bytes).map_err(TraceError::MalformedManifest)?;
        Ok(manifest.rebuild(|index, part| self.read_part(entry.compartment, index, part))?)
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
            .map(|versioned| versioned.into_record())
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
        match self.ports.record_store.commit(put) {
            Ok(()) => Ok(id),
            Err(error) => {
                let kind = match error {
                    CommitError::Unavailable => PortErrorKind::Unavailable,
                    _ => PortErrorKind::Refused,
                };
                Err(TraceError::Port(PortError::new(kind, &error.to_string())))
            }
        }
    }
}

impl From<TraceError> for KernelError {
    fn from(error: TraceError) -> Self {
        Self::Trace(error)
    }
}
