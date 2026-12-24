use tod_core::ports::model_access::{ModelAnswer, ModelError, ModelFault, ProviderRequest};
use tod_core::ports::record_store::Transaction;
use tod_core::records::{ContentHash, CorrelationId, Cost, EvidenceRef, Key, RunId, Task};
use tod_core::trace::{Manifest, TraceError, TraceLabel, run_entry_id};
use tod_core::verbs::{Lease, ModelOutcome, ModelPolicy, ProviderPolicy};

use super::{MAX_ANSWER_LEN, NOTHING, Turn};
use crate::trace::kind_only;
use crate::{Kernel, KernelError};

const PART_LEN: usize = 8_192;

impl Kernel {
    /// `provider_call` forwards `body` at most once per call, after reserving the quoted cost and successfully
    /// recording `body`.
    pub fn provider_call(
        &self,
        lease: &Lease,
        run: RunId,
        policy: &ProviderPolicy,
        body: &[u8],
        limit: Cost,
    ) -> Result<ModelOutcome, KernelError> {
        let (task, mut admission) = self.turn_admission(lease, self.running(lease)?)?;
        let checkpoint = run_entry_id(run, TraceLabel::Checkpoint, 0);
        let begun = self.run_entry(checkpoint, &task, run, TraceLabel::Checkpoint)?;
        if begun.is_none() {
            return Err(KernelError::NotFound(Key::TraceEntry(checkpoint)));
        }
        let position = self.request_position(&task, run)?;
        let model = &self.ports.model_access;
        let hold = model.quote(&policy.model, body.len() as u64, policy.max_output);
        if hold > limit {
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
        if let Err(error) = turn.record_body(&mut admission, body) {
            let _ = self.settle_spend(scope, correlation, NOTHING);
            return Err(error);
        }
        let request = ProviderRequest {
            body,
            model: &policy.model,
            max_output: policy.max_output,
        };
        let sent = model.forward(correlation, &request).and_then(bounded);
        let mut charged = NOTHING;
        turn.settle(sent, &admission, &mut charged)
    }

    fn request_position(&self, task: &Task, run: RunId) -> Result<u64, KernelError> {
        let stands = |label, position| {
            let entry = self.run_entry(run_entry_id(run, label, position), task, run, label)?;
            Ok::<bool, KernelError>(entry.is_some())
        };
        let mut position = 0;
        while stands(TraceLabel::Request, position)? {
            position = position.checked_add(1).ok_or(KernelError::OutOfRange)?;
        }
        if stands(TraceLabel::Output, position)? || stands(TraceLabel::Fault, position)? {
            return Err(KernelError::Contended);
        }
        Ok(position)
    }
}

impl Turn<'_> {
    fn record_body(&self, admission: &mut Transaction, body: &[u8]) -> Result<(), KernelError> {
        let kernel = self.kernel;
        let mut parts = Vec::with_capacity(body.len().div_ceil(PART_LEN));
        for part in body.chunks(PART_LEN) {
            let put = kernel.ports.blob_store.put(self.task.compartment, part);
            put.map_err(|error| kind_only(TraceError::Port(error)))?;
            parts.push(EvidenceRef::Blob(ContentHash::of(part)));
        }
        let hash = ContentHash::of(body);
        let manifest = Manifest::new(parts, Vec::new(), body.len() as u64, hash)
            .map_err(|error| KernelError::Trace(TraceError::MalformedManifest(error)))?;
        let context = self.context(NOTHING);
        let (stored, payload) = kernel
            .request_blob(&context, &manifest)
            .map_err(kind_only)?;
        if stored != payload {
            return Err(KernelError::Contended);
        }
        let absent = [TraceLabel::Output, TraceLabel::Fault].map(|label| self.id(label));
        self.admit(admission, TraceLabel::Request, &context, payload, &absent)
    }
}

fn bounded(answer: ModelAnswer) -> Result<ModelAnswer, ModelError> {
    if answer.output.len() <= MAX_ANSWER_LEN {
        Ok(answer)
    } else {
        Err(ModelError::new(ModelFault::Unknown, ""))
    }
}
