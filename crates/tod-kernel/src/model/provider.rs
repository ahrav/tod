use tod_core::ports::model_access::{ModelAnswer, ModelError, ModelFault, ProviderRequest};
use tod_core::ports::record_store::Transaction;
use tod_core::records::{ContentHash, CorrelationId, Cost, EvidenceRef, RunId, Task};
use tod_core::trace::{MAX_MANIFEST_LEN, Manifest, ManifestError, TraceLabel, run_entry_id};
use tod_core::verbs::{Lease, ModelOutcome, ModelPolicy, ProviderPolicy};

use super::{ENDS, MAX_ANSWER_LEN, NOTHING, Turn, malformed};
use crate::trace::kind_only;
use crate::{Kernel, KernelError};

const PART_LEN: usize = 8_192;

/// A body's manifest reserves 47 bytes of `MAX_MANIFEST_LEN` for its frame and allows 33 bytes for each blob part.
const MOST_BODY_PARTS: usize = (MAX_MANIFEST_LEN - 47) / 33;

/// The `ModelFault` is `Some` where the call's `ModelError` became the `ModelOutcome`, and `None` for every other
/// outcome.
type Classed = (ModelOutcome, Option<ModelFault>);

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
    ///
    /// After `ModelAccess::forward` runs, `provider_call` returns `KernelError::OutcomeUnknown` where `Turn::close`
    /// returns `KernelError::Contended`:
    /// `docs/decisions/547-a-provider-call-that-contends-behind-its-send-answers-outcom.md`.
    pub fn provider_call(
        &self,
        lease: &Lease,
        run: RunId,
        policy: &ProviderPolicy,
        body: &[u8],
        limit: Cost,
    ) -> Result<ModelOutcome, KernelError> {
        let (outcome, _) = self.charged_provider_call(lease, run, policy, body, Some(limit));
        outcome.map(|(outcome, _)| outcome)
    }

    pub(crate) fn charged_provider_call(
        &self,
        lease: &Lease,
        run: RunId,
        policy: &ProviderPolicy,
        body: &[u8],
        limit: Option<Cost>,
    ) -> (Result<Classed, KernelError>, Cost) {
        let mut charged = NOTHING;
        let outcome = self.provider_turn(lease, run, policy, body, limit, &mut charged);
        (outcome, charged)
    }

    fn provider_turn(
        &self,
        lease: &Lease,
        run: RunId,
        policy: &ProviderPolicy,
        body: &[u8],
        limit: Option<Cost>,
        charged: &mut Cost,
    ) -> Result<Classed, KernelError> {
        let (task, mut admission, store, _) = self.begun(lease, run)?;
        let position = self.request_position(&task, run)?;
        let model = &self.ports.model_access;
        let hold = model.quote(&policy.model, body.len() as u64, policy.max_output);
        if limit.is_none_or(|limit| hold > limit) {
            return Ok((ModelOutcome::OverLimit, None));
        }
        let correlation = self.mint(CorrelationId::mint)?;
        let placed = Some((task.scope, task.compartment));
        let call = Some((run, position));
        let (scope, hold) = self.reserve_placed(lease, correlation, hold, placed, call)?;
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
            scope,
            hold,
        };
        let sent = turn.record_body(&mut admission, body).map(|()| {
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
        let forwarded = sent.is_ok();
        match turn.close(sent, &admission, charged) {
            Err(KernelError::Contended) if forwarded => Err(KernelError::OutcomeUnknown),
            closed => closed.map(|outcome| (outcome, class)),
        }
    }

    fn request_position(&self, task: &Task, run: RunId) -> Result<u64, KernelError> {
        let stands = |label, position| {
            self.run_entry(run_entry_id(run, label, position), task, run, label)
                .map(|entry| entry.is_some())
        };
        let mut position = 0;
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
    fn record_body(&self, admission: &mut Transaction, body: &[u8]) -> Result<(), KernelError> {
        let kernel = self.kernel;
        manifest_fits(body.len()).map_err(malformed)?;
        let mut parts = Vec::with_capacity(body.len().div_ceil(PART_LEN));
        for part in body.chunks(PART_LEN) {
            self.put(part)?;
            parts.push(EvidenceRef::Blob(ContentHash::of(part)));
        }
        let hash = ContentHash::of(body);
        let manifest =
            Manifest::new(parts, Vec::new(), body.len() as u64, hash).map_err(malformed)?;
        let context = self.context(NOTHING);
        let (stored, expected) = kernel
            .request_blob(&context, &manifest)
            .map_err(kind_only)?;
        if stored != expected {
            return Err(KernelError::Contended);
        }
        let absent = ENDS.map(|label| self.id(label));
        self.admit(admission, TraceLabel::Request, &context, expected, &absent)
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
