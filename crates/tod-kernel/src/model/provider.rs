use tod_core::port_error::PortErrorKind;
use tod_core::ports::blob_store::BoundedBlob;
use tod_core::ports::model_access::{ModelAnswer, ModelError, ModelFault, ProviderRequest};
use tod_core::ports::record_store::Transaction;
use tod_core::records::{
    ContentHash, ContentHasher, CorrelationId, Cost, EvidenceRef, RunId, Task,
};
use tod_core::trace::{
    MAX_MANIFEST_LEN, Manifest, ManifestError, TraceError, TraceLabel, run_entry_id,
};
use tod_core::verbs::{Lease, ModelOutcome, ModelPolicy, ProviderPolicy};

use super::{ENDS, MAX_ANSWER_LEN, NOTHING, Turn, malformed};
use crate::trace::{check_parts, kind_only};
use crate::{Kernel, KernelError};

const PART_LEN: usize = 8_192;

/// A body's manifest reserves 47 bytes of `MAX_MANIFEST_LEN` for its frame and allows 33 bytes for each blob part.
const MOST_BODY_PARTS: usize = (MAX_MANIFEST_LEN - 47) / 33;

/// The `ModelFault` is `Some` where the call's `ModelError` became the `ModelOutcome`, and `None` for every other
/// outcome.
type Classed = (ModelOutcome, Option<ModelFault>);

pub(crate) struct Kept {
    next_request: u64,
    body: Vec<u8>,
    stored_parts: Vec<ContentHash>,
    hashed_parts: Option<(usize, ContentHasher)>,
}

impl Kept {
    pub(crate) const fn new() -> Self {
        Self {
            next_request: 0,
            body: Vec::new(),
            stored_parts: Vec::new(),
            hashed_parts: None,
        }
    }
}

impl Kernel {
    /// `provider_call` forwards `body` at most once per call, after reserving the quoted cost and successfully
    /// recording `body`.
    ///
    /// An answer longer than `MAX_ANSWER_LEN` becomes `ModelOutcome::Faulted` with `ModelRecovery::Retry`, and the
    /// charge equals the full hold. `MAX_ANSWER_LEN` is 1,048,577 bytes.
    ///
    /// `provider_call` commits a `TraceLabel::Request` entry. `model_call` returns `KernelError::Contended` when its
    /// selected position for the same `task` and `run` holds that `TraceLabel::Request` entry.
    ///
    /// Commit order and refusals:
    /// `docs/decisions/241-provider-call-is-a-second-caller-of-the-model-access-port.md`.
    ///
    /// `model_call`, `provider_call`, and `run_tool` return `KernelError::Paused` when a read of the store scope finds
    /// `paused_at` set: `docs/decisions/243-model-call-provider-call-and-run-tool-refuse-under-the-store.md`.
    pub fn provider_call(
        &self,
        lease: &Lease,
        run: RunId,
        policy: &ProviderPolicy,
        body: &[u8],
        limit: Cost,
    ) -> Result<ModelOutcome, KernelError> {
        let (outcome, _) =
            self.charged_provider_call(lease, run, policy, body, Some(limit), &mut Kept::new());
        outcome.map(|(outcome, _)| outcome)
    }

    /// `kept` belongs to `run` alone: the first call of a run passes `Kept::new()`.
    pub(crate) fn charged_provider_call(
        &self,
        lease: &Lease,
        run: RunId,
        policy: &ProviderPolicy,
        body: &[u8],
        limit: Option<Cost>,
        kept: &mut Kept,
    ) -> (Result<Classed, KernelError>, Cost) {
        let mut charged = NOTHING;
        let told = (&mut charged, kept);
        let outcome = self.provider_turn(lease, run, policy, body, limit, told);
        (outcome, charged)
    }

    fn provider_turn(
        &self,
        lease: &Lease,
        run: RunId,
        policy: &ProviderPolicy,
        body: &[u8],
        limit: Option<Cost>,
        (charged, kept): (&mut Cost, &mut Kept),
    ) -> Result<Classed, KernelError> {
        let (task, mut admission, store, _) = self.begun(lease, run)?;
        let position = self.request_position(&task, run, kept.next_request)?;
        kept.next_request = position;
        let model = &self.ports.model_access;
        let hold = model.quote(&policy.model, body.len() as u64, policy.max_output);
        if limit.is_none_or(|limit| hold > limit) {
            return Ok((ModelOutcome::OverLimit, None));
        }
        let correlation = self.mint(CorrelationId::mint)?;
        let placed = Some((task.scope, task.compartment));
        let scope = self.reserve_placed(lease, correlation, hold, placed)?;
        let turn = Turn {
            kernel: self,
            lease,
            task: &task,
            run,
            policy: &ModelPolicy::new(
                policy.model.clone(),
                policy.instructions.clone(),
                Vec::new(),
                policy.max_output,
            ),
            position,
            store,
            correlation,
            scope,
            hold,
        };
        let recorded = turn.record_body(&mut admission, body, kept);
        let sent = recorded.map(|()| {
            kept.next_request = position.saturating_add(1);
            let request = ProviderRequest {
                body,
                model: &policy.model,
                max_output: policy.max_output,
            };
            model.forward(correlation, &request).and_then(bounded)
        });
        let class = match &sent {
            Ok(Err(error)) => Some(error.fault()),
            _ => None,
        };
        Ok((turn.close(sent, &admission, charged)?, class))
    }

    fn request_position(
        &self,
        task: &Task,
        run: RunId,
        mut position: u64,
    ) -> Result<u64, KernelError> {
        let stands = |label, position| {
            self.run_entry(run_entry_id(run, label, position), task, run, label)
                .map(|entry| entry.is_some())
        };
        while stands(TraceLabel::Request, position)? {
            position = position.checked_add(1).ok_or(KernelError::OutOfRange)?;
        }
        for label in ENDS {
            if stands(label, position)? {
                return Err(KernelError::Contended);
            }
        }
        Ok(position)
    }
}

impl Turn<'_> {
    /// A matching hash in `kept` skips the batch write for that index; `check_parts` still reads every part.
    /// `record_body` updates `kept` after `check_parts` succeeds, even if the subsequent listing hash check fails.
    fn record_body(
        &self,
        admission: &mut Transaction,
        body: &[u8],
        kept: &mut Kept,
    ) -> Result<(), KernelError> {
        let (kernel, home) = (self.kernel, self.task.compartment);
        manifest_fits(body.len()).map_err(malformed)?;
        let parts: Vec<&[u8]> = body.chunks(PART_LEN).collect();
        let hashes = parts
            .iter()
            .zip(kept.body.chunks(PART_LEN).zip(&kept.stored_parts));
        let same = hashes.take_while(|(part, (last, _))| *part == last);
        let mut hashes: Vec<_> = same.map(|(_, (_, hash))| *hash).collect();
        let shared = hashes.len();
        hashes.extend(parts[shared..].iter().map(|part| ContentHash::of(part)));
        let listed = |index: usize| kept.stored_parts.get(index) == Some(&hashes[index]);
        let hashed = kept.hashed_parts.as_ref();
        let hashed = hashed.filter(|(count, _)| *count <= shared).cloned();
        let (count, mut hasher) = hashed.unwrap_or_default();
        let last = count.max(parts.len().saturating_sub(1));
        parts[count..last]
            .iter()
            .for_each(|part| hasher.update(part));
        let hashed = (last, hasher.clone());
        parts[last..].iter().for_each(|part| hasher.update(part));
        let hash = hasher.finish();
        let refs = hashes.iter().copied().map(EvidenceRef::Blob).collect();
        let manifest =
            Manifest::new(refs, Vec::new(), body.len() as u64, hash).map_err(malformed)?;
        let listing = manifest.to_bytes().map_err(malformed)?;
        let fresh = (0..parts.len()).filter(|&index| !listed(index));
        let fresh = fresh.map(|index| parts[index]).chain([&listing[..]]);
        let blobs = &kernel.ports.blob_store;
        let stored = blobs.put_batch(home, &fresh.collect::<Vec<_>>());
        let stored = stored.map_err(|error| kind_only(error.into()))?;
        let read = |index: usize, bound| match kernel.read_within(home, &hashes[index], bound)? {
            BoundedBlob::Absent => Err(TraceError::MissingPart(index)),
            BoundedBlob::Within(bytes) if bytes == parts[index] => Ok(bytes.len() as u64),
            BoundedBlob::Within(_) => Err(TraceError::PartMismatch(index)),
            BoundedBlob::Longer(len) => Ok(len),
        };
        let mended = |index: usize, _: &EvidenceRef, bound| {
            let found = read(index, bound);
            if !listed(index) || !is_unstored(&found, parts[index].len() as u64) {
                return found;
            }
            blobs.put(home, parts[index])?;
            read(index, bound)
        };
        check_parts(&manifest, mended).map_err(kind_only)?;
        (kept.stored_parts, kept.hashed_parts) = (hashes, Some(hashed));
        kept.body.clear();
        kept.body.extend_from_slice(body);
        let expected = ContentHash::of(&listing);
        if stored.last() != Some(&expected) {
            return Err(KernelError::Contended);
        }
        let context = self.context(NOTHING);
        let absent = ENDS.map(|label| self.id(label));
        self.admit(admission, TraceLabel::Request, &context, expected, &absent)
    }
}

/// A `Refused` read triggers the same repair attempt for a listed part as `MissingPart` or `PartMismatch`.
fn is_unstored(found: &Result<u64, TraceError>, len: u64) -> bool {
    match found {
        Ok(found) => *found != len,
        Err(TraceError::MissingPart(_) | TraceError::PartMismatch(_)) => true,
        Err(TraceError::Port(error)) => error.kind() == PortErrorKind::Refused,
        Err(_) => false,
    }
}

fn manifest_fits(len: usize) -> Result<(), ManifestError> {
    if len.div_ceil(PART_LEN) > MOST_BODY_PARTS {
        return Err(ManifestError::TooLong);
    }
    Ok(())
}

fn bounded(answer: ModelAnswer) -> Result<ModelAnswer, ModelError> {
    if answer.output.len() <= MAX_ANSWER_LEN {
        Ok(answer)
    } else {
        Err(ModelError::new(ModelFault::Unknown, ""))
    }
}

#[cfg(test)]
mod tests {
    use tod_core::records::{ContentHash, EvidenceRef};
    use tod_core::trace::{MAX_MANIFEST_LEN, Manifest, ManifestError};

    use super::{MOST_BODY_PARTS, manifest_fits};

    #[test]
    fn the_most_body_parts_fill_the_manifest_bound_at_every_length() {
        let encoded = |parts: usize, len: u64| {
            let blank = ContentHash::of(b"");
            let parts = vec![EvidenceRef::Blob(blank); parts];
            let manifest = Manifest::new(parts, Vec::new(), len, blank).unwrap();
            manifest.to_bytes().map(|bytes| bytes.len())
        };
        assert_eq!(MOST_BODY_PARTS, 31_773);
        assert_eq!(
            encoded(MOST_BODY_PARTS, u64::MAX),
            Ok(MAX_MANIFEST_LEN - 20),
            "the most parts at the widest length leave less than one part's 33 bytes"
        );
        assert_eq!(
            encoded(MOST_BODY_PARTS + 1, 0),
            Err(ManifestError::TooLong),
            "one part more passes the bound at the narrowest length"
        );
    }

    #[test]
    fn a_body_of_the_most_parts_fits_the_manifest() {
        let most = 31_773 * 8_192;
        for len in [0, 1, most - 8_192, most] {
            assert_eq!(manifest_fits(len), Ok(()), "{len} bytes");
        }
        for len in [most + 1, most + 8_192] {
            assert_eq!(
                manifest_fits(len),
                Err(ManifestError::TooLong),
                "{len} bytes"
            );
        }
    }
}
