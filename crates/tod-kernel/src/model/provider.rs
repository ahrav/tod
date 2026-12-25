use tod_core::ports::model_access::{ModelAnswer, ModelError, ModelFault, ProviderRequest};
use tod_core::ports::record_store::Transaction;
use tod_core::records::{ContentHash, CorrelationId, Cost, EvidenceRef, RunId, Task};
use tod_core::trace::{Manifest, ManifestError, TraceError, TraceLabel, run_entry_id};
use tod_core::verbs::{Lease, ModelOutcome, ModelPolicy, ProviderPolicy};

use super::{ENDS, MAX_ANSWER_LEN, NOTHING, Turn};
use crate::trace::kind_only;
use crate::{Kernel, KernelError};

const PART_LEN: usize = 8_192;

impl Kernel {
    /// `provider_call` forwards `body` at most once per call, after reserving the quoted cost and successfully
    /// recording `body`.
    ///
    /// An answer longer than `MAX_ANSWER_LEN` becomes `ModelOutcome::Faulted` with `ModelRecovery::Retry`, and the
    /// charge equals the full hold. A committed `TraceLabel::Request` entry causes `model_call` to return
    /// `KernelError::Contended` when it checks the same `task`, `run`, and `position`.
    ///
    /// Commit order and refusals:
    /// `docs/decisions/241-provider-call-is-a-second-caller-of-the-model-access-port.md`.
    pub fn provider_call(
        &self,
        lease: &Lease,
        run: RunId,
        policy: &ProviderPolicy,
        body: &[u8],
        limit: Cost,
    ) -> Result<ModelOutcome, KernelError> {
        self.charged_provider_call(lease, run, policy, body, Some(limit))
            .0
    }

    pub(crate) fn charged_provider_call(
        &self,
        lease: &Lease,
        run: RunId,
        policy: &ProviderPolicy,
        body: &[u8],
        limit: Option<Cost>,
    ) -> (Result<ModelOutcome, KernelError>, Cost, Option<ModelFault>) {
        let mut told = (NOTHING, None);
        let outcome = self.provided(lease, run, policy, body, limit, &mut told);
        (outcome, told.0, told.1)
    }

    /// `provided` sets `class` to `Some(error.fault())` when `sent` is `Ok(Err(error))` and `turn.close` succeeds.
    fn provided(
        &self,
        lease: &Lease,
        run: RunId,
        policy: &ProviderPolicy,
        body: &[u8],
        limit: Option<Cost>,
        (charged, class): &mut (Cost, Option<ModelFault>),
    ) -> Result<ModelOutcome, KernelError> {
        let (task, mut admission, _) = self.begun(lease, run)?;
        let position = self.request_position(&task, run)?;
        let model = &self.ports.model_access;
        let hold = model.quote(&policy.model, body.len() as u64, policy.max_output);
        if limit.is_none_or(|limit| hold > limit) {
            return Ok(ModelOutcome::OverLimit);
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
            correlation,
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
        let fault = match &sent {
            Ok(Err(error)) => Some(error.fault()),
            _ => None,
        };
        let outcome = turn.close(sent, &admission, charged)?;
        *class = fault;
        Ok(outcome)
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
        let malformed = |error| KernelError::Trace(TraceError::MalformedManifest(error));
        manifest_fits(body.len()).map_err(malformed)?;
        let mut parts = Vec::with_capacity(body.len().div_ceil(PART_LEN));
        for part in body.chunks(PART_LEN) {
            let put = kernel.ports.blob_store.put(self.task.compartment, part);
            put.map_err(|error| kind_only(TraceError::Port(error)))?;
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
    let blank = ContentHash::of(b"");
    let parts = vec![EvidenceRef::Blob(blank); len.div_ceil(PART_LEN)];
    let sized = Manifest::new(parts, Vec::new(), len as u64, blank)?;
    sized.to_bytes().map(drop)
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
    use tod_core::trace::ManifestError;

    use super::manifest_fits;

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
