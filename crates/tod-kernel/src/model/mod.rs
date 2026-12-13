//! `model_call` is the kernel's one caller of `ModelAccess::call`. It reserves the quoted cost before it sends,
//! sends the bytes the trace rebuilds from the run's stored entries, and settles the hold after the send.

use tod_core::ports::model_access::{ModelAnswer, ModelError, ModelRequest};
use tod_core::records::{
    ContentHash, CorrelationId, Cost, EvidenceRef, Key, RunId, Task, TraceEntry, TraceId,
};
use tod_core::trace::{Manifest, TraceContext, TraceError, TraceLabel, TracePayload, run_entry_id};
use tod_core::verbs::{Lease, ModelOutcome, ModelPolicy};

use crate::trace::{Written, kind_only};
use crate::{Kernel, KernelError};

const NOTHING: Cost = Cost::from_billionths(0);

impl Kernel {
    /// One model turn of `run` under the host's `policy`, with `append` as the run's bytes for this turn; a
    /// caller with no limit passes the largest `Cost`. The lease read of `renew` comes first, in its order, and
    /// a run with no checkpoint is `NotFound` of the checkpoint's key. The turn takes the first position with no
    /// input entry, found by key reads. Its request is the instruction text, the checkpoint, each earlier turn's
    /// input and output in order, then `append`. A quote of the policy's model, the request's length and the
    /// output limit above `limit` returns `OverLimit` with nothing written.
    ///
    /// `reserve_spend` then holds the quote under a correlation id minted for the turn, and its refusal is
    /// returned as given. The input entry, the request entry and the rebuild of that entry's prompt follow, and
    /// `call` sends the rebuilt bytes. The output entry holds the answer's cost and the model that served; a
    /// fault entry holds the class's fixed name and its charge. Each return after the reservation settles the
    /// hold once: at nothing where `call` did not run, by the outcome where it did. A turn whose input id
    /// another turn took returns `Contended`, and a failed settle returns the outcome with the hold's amount as
    /// its charge. A port failure of a write or a read keeps its kind alone, with an empty detail, and a failed
    /// key read is `Unavailable`. The verb decides from typed values and stored rows: `append`, an output and a
    /// stored part are bytes it hashes, measures, stores and sends.
    pub fn model_call(
        &self,
        lease: &Lease,
        run: RunId,
        policy: &ModelPolicy,
        append: &[u8],
        limit: Cost,
    ) -> Result<ModelOutcome, KernelError> {
        let (task, _) = self.running(lease)?;
        let checkpoint = run_entry_id(run, TraceLabel::Checkpoint, 0);
        if !self.entry_stands(checkpoint)? {
            return Err(KernelError::NotFound(Key::TraceEntry(checkpoint)));
        }
        let (position, stored) = self.history(run, checkpoint)?;
        let mut prompt = policy.instruction_text.clone();
        for (index, part) in stored.iter().enumerate() {
            // The instruction text is part 0 of the manifest `Turn::send` builds, so a refusal names part
            // `index + 1`, as a rebuild of that manifest names it.
            let bytes = self.read_part(task.compartment, index + 1, part);
            prompt.extend(bytes.map_err(kind_only)?);
        }
        prompt.extend_from_slice(append);
        let len = prompt.len() as u64;
        let model = &self.ports.model_access;
        let hold = model.quote(&policy.model, len, policy.max_output);
        if hold > limit {
            return Ok(ModelOutcome::OverLimit);
        }
        let hash = ContentHash::of(&prompt);
        drop(prompt);
        let correlation = self.mint(CorrelationId::mint)?;
        self.reserve_spend(lease, correlation, hold)?;
        let turn = Turn {
            kernel: self,
            task: &task,
            run,
            policy,
            position,
            correlation,
            hold,
        };
        match turn.send(stored, append, len, hash) {
            Ok(sent) => turn.settle(sent),
            Err(error) => {
                let _ = self.settle_spend(task.scope, correlation, NOTHING);
                Err(error)
            }
        }
    }

    /// The turn's position, the first with no input entry, and the stored parts of a request at it: the
    /// checkpoint, then each earlier turn's input and, where it stands, its output.
    fn history(
        &self,
        run: RunId,
        checkpoint: TraceId,
    ) -> Result<(u64, Vec<EvidenceRef>), KernelError> {
        let mut parts = vec![EvidenceRef::Trace(checkpoint)];
        let mut position = 0;
        loop {
            let input = run_entry_id(run, TraceLabel::Input, position);
            if !self.entry_stands(input)? {
                return Ok((position, parts));
            }
            parts.push(EvidenceRef::Trace(input));
            let output = run_entry_id(run, TraceLabel::Output, position);
            if self.entry_stands(output)? {
                parts.push(EvidenceRef::Trace(output));
            }
            position = position.checked_add(1).ok_or(KernelError::OutOfRange)?;
        }
    }

    /// Whether a trace entry stands at `id`, by a key read; a failed read is `Unavailable`.
    pub(crate) fn entry_stands(&self, id: TraceId) -> Result<bool, KernelError> {
        Ok(self.load::<TraceEntry>(&Key::TraceEntry(id))?.is_some())
    }
}

/// The one send's result: the call ran, and this is its answer or its fault.
type Reply = Result<ModelAnswer, ModelError>;

/// A turn whose hold stands under `correlation`, with what its entries and its settle need.
struct Turn<'a> {
    kernel: &'a Kernel,
    task: &'a Task,
    run: RunId,
    policy: &'a ModelPolicy,
    position: u64,
    correlation: CorrelationId,
    hold: Cost,
}

impl Turn<'_> {
    fn context(&self, cost: Cost) -> TraceContext {
        let task = self.task;
        let mut context = TraceContext::new(task.id, self.run, cost, task.scope, task.compartment);
        context.model_version = Some(self.policy.model.clone());
        context.instruction_version = Some(self.policy.instructions.clone());
        context
    }

    fn id(&self, label: TraceLabel) -> TraceId {
        run_entry_id(self.run, label, self.position)
    }

    /// Puts the instruction text, writes the input entry and the request entry, rebuilds the request entry's
    /// prompt and sends those bytes.
    fn send(
        &self,
        mut parts: Vec<EvidenceRef>,
        append: &[u8],
        len: u64,
        hash: ContentHash,
    ) -> Result<Reply, KernelError> {
        let (kernel, policy) = (self.kernel, self.policy);
        let instructions = kernel
            .ports
            .blob_store
            .put(self.task.compartment, &policy.instruction_text)
            .map_err(|error| kind_only(TraceError::Port(error)))?;
        let (input, context) = (self.id(TraceLabel::Input), self.context(NOTHING));
        let payload = TracePayload::Bytes(append.to_vec());
        taken(kernel.write_entry_at(input, &context, TraceLabel::Input.kind(), payload))?;
        parts.insert(0, EvidenceRef::Blob(instructions));
        parts.push(EvidenceRef::Trace(input));
        let count = parts.len() as u64;
        let manifest = Manifest::new(parts, vec![1, count], len, hash)
            .map_err(|error| KernelError::Trace(TraceError::MalformedManifest(error)))?;
        let request = self.id(TraceLabel::Request);
        taken(kernel.record_request_at(request, &context, &manifest))?;
        let prompt = kernel.rebuild(request).map_err(kind_only)?;
        let sent = ModelRequest {
            prompt: prompt.bytes(),
            breakpoints: prompt.breakpoint_offsets(),
            model: &policy.model,
            instructions: &policy.instructions,
            max_output: policy.max_output,
        };
        Ok(kernel.ports.model_access.call(self.correlation, &sent))
    }

    /// Records the output or the fault entry, settles the hold by the outcome, and returns the outcome.
    fn settle(&self, sent: Reply) -> Result<ModelOutcome, KernelError> {
        let (label, context, payload) = match &sent {
            Ok(answer) => {
                let mut context = self.context(answer.cost);
                context.model_version = Some(answer.model.clone());
                (TraceLabel::Output, context, answer.output.clone())
            }
            Err(error) => {
                let fault = error.fault();
                let name = fault.as_str().as_bytes().to_vec();
                (
                    TraceLabel::Fault,
                    self.context(fault.charge(self.hold)),
                    name,
                )
            }
        };
        let (kernel, asked) = (self.kernel, context.cost);
        let payload = TracePayload::Bytes(payload);
        let wrote = kernel.write_entry_at(self.id(label), &context, label.kind(), payload);
        // The hold settles by the outcome whatever the write did, and only then does a failed write return.
        let settled = kernel.settle_spend(self.task.scope, self.correlation, asked);
        taken(wrote)?;
        let charge = if settled.is_ok() { asked } else { self.hold };
        Ok(match sent {
            Ok(answer) => ModelOutcome::Answered {
                output: answer.output,
                stop: answer.stop,
                charge,
            },
            Err(error) => ModelOutcome::Faulted {
                recovery: error.fault().recovery(),
                charge,
            },
        })
    }
}

/// A write at a derived id that another turn took first is `Contended`; a port failure keeps its kind alone.
fn taken(written: Result<Written, TraceError>) -> Result<(), KernelError> {
    match written.map_err(kind_only)? {
        Written::New => Ok(()),
        Written::Taken => Err(KernelError::Contended),
    }
}
