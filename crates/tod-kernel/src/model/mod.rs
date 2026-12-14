//! `model_call` is the kernel's one caller of `ModelAccess::call`. It reserves the quoted cost before it sends,
//! sends the bytes the trace rebuilds from the run's stored entries, and settles the hold after the send.

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::model_access::{ModelAnswer, ModelError, ModelRequest};
use tod_core::ports::record_store::{Expect, TRANSACTION_BOUND, Transaction};
use tod_core::records::{
    ContentHash, ContentHasher, CorrelationId, Cost, EvidenceRef, Key, PayloadRef, RunId, ScopeId,
    Task, TaskState, TraceEntry, TraceId,
};
use tod_core::trace::{Manifest, TraceContext, TraceError, TraceLabel, run_entry_id};
use tod_core::verbs::{Lease, ModelOutcome, ModelPolicy};

use crate::gate::chain_reads;
use crate::trace::{Written, kind_only, stored_hash};
use crate::{DenialKind, Kernel, KernelError};

const NOTHING: Cost = Cost::from_billionths(0);

/// The most entries an input commit adds to its admission: the absence checks of the previous position's
/// output and of the four siblings at its own position, and the put.
const INPUT_ROOM: usize = 6;

struct History {
    position: u64,
    parts: Vec<EvidenceRef>,
    payloads: Vec<ContentHash>,
    absent: Vec<TraceId>,
}

fn grown(len: u64, more: usize) -> Result<u64, KernelError> {
    u64::try_from(more)
        .ok()
        .and_then(|more| len.checked_add(more))
        .ok_or(KernelError::OutOfRange)
}

impl Kernel {
    /// The final scope read defines the snapshot. Each earlier row must still have its observed
    /// version after that read, so the task and grants held together at that instant.
    pub(crate) fn reads_own(&self, task: &Task, version: u64) -> Result<Transaction, KernelError> {
        let mut rows = vec![(Key::Task(task.id), Some(version))];
        let chain = self.scope_chain(task.scope, &mut rows)?;
        let chain = chain
            .filter(|chain| chain_reads(chain, task.compartment))
            .ok_or(KernelError::Denied(DenialKind::Read))?;
        rows.pop();
        if !self.unchanged(&rows)? {
            return Err(KernelError::Contended);
        }
        let guarded = Transaction::new()
            .fence(task.id, task.fencing_token)
            .check(Key::Task(task.id), Expect::Version(version));
        Ok(chain.into_iter().fold(guarded, |tx, (scope, version)| {
            tx.check(Key::Scope(scope.id), Expect::Version(version))
        }))
    }

    pub(crate) fn run_entry(
        &self,
        id: TraceId,
        task: &Task,
        run: RunId,
        label: TraceLabel,
    ) -> Result<Option<TraceEntry>, KernelError> {
        match self.load::<TraceEntry>(&Key::TraceEntry(id))? {
            None => Ok(None),
            Some((entry, _))
                if entry.task == task.id
                    && entry.run == run
                    && entry.kind.as_str() == label.as_str() =>
            {
                Ok(Some(entry))
            }
            Some(_) => Err(KernelError::WrongTask),
        }
    }

    fn history(
        &self,
        task: &Task,
        run: RunId,
        checkpoint: &TraceEntry,
    ) -> Result<History, KernelError> {
        let mut history = History {
            position: 0,
            parts: vec![EvidenceRef::Trace(checkpoint.id)],
            payloads: Vec::new(),
            absent: Vec::new(),
        };
        let compartment = task.compartment;
        let keep = |history: &mut History, entry: &TraceEntry| -> Result<(), KernelError> {
            let index = history.payloads.len() + 1;
            let hash = stored_hash(entry, compartment, index).map_err(kind_only)?;
            history.payloads.push(hash);
            Ok(())
        };
        keep(&mut history, checkpoint)?;
        let mut previous: Option<[TraceId; 2]> = None;
        loop {
            let position = history.position;
            let input = run_entry_id(run, TraceLabel::Input, position);
            let stands = self.run_entry(input, task, run, TraceLabel::Input)?;
            if let Some([output, fault]) = previous.take() {
                match self.run_entry(output, task, run, TraceLabel::Output)? {
                    Some(entry) => {
                        if self
                            .run_entry(fault, task, run, TraceLabel::Fault)?
                            .is_some()
                        {
                            return Err(KernelError::Contended);
                        }
                        history.parts.push(EvidenceRef::Trace(output));
                        keep(&mut history, &entry)?;
                    }
                    None if stands.is_none() => history.absent.push(output),
                    None => {}
                }
            }
            let Some(entry) = stands else {
                let siblings = [
                    TraceLabel::Request,
                    TraceLabel::Output,
                    TraceLabel::LateOutput,
                    TraceLabel::Fault,
                ];
                for label in siblings {
                    let sibling = run_entry_id(run, label, position);
                    if self.run_entry(sibling, task, run, label)?.is_some() {
                        return Err(KernelError::Contended);
                    }
                    history.absent.push(sibling);
                }
                return Ok(history);
            };
            history.parts.push(EvidenceRef::Trace(input));
            keep(&mut history, &entry)?;
            let ends = [TraceLabel::Output, TraceLabel::Fault];
            previous = Some(ends.map(|label| run_entry_id(run, label, position)));
            history.position = position.checked_add(1).ok_or(KernelError::OutOfRange)?;
        }
    }

    fn continues(
        &self,
        task: &Task,
        run: RunId,
        position: u64,
        text: &[u8],
    ) -> Result<bool, KernelError> {
        for earlier in (0..position).rev() {
            let id = run_entry_id(run, TraceLabel::Request, earlier);
            let Some(entry) = self.run_entry(id, task, run, TraceLabel::Request)? else {
                continue;
            };
            let hash = match entry.payload_ref {
                PayloadRef::Stored(hash) if entry.compartment == task.compartment => hash,
                _ => return Err(KernelError::Contended),
            };
            let blobs = &self.ports.blob_store;
            let bytes = blobs
                .get(task.compartment, &hash)
                .map_err(|error| kind_only(TraceError::Port(error)))?
                .ok_or(KernelError::Trace(TraceError::MissingManifest))?;
            let manifest = Manifest::from_blob(&bytes, &hash)
                .map_err(|error| KernelError::Trace(TraceError::MalformedManifest(error)))?;
            let instructions = EvidenceRef::Blob(ContentHash::of(text));
            return Ok(manifest.parts().first() == Some(&instructions));
        }
        Ok(true)
    }

    /// If the quote exceeds `limit`, `model_call` returns `ModelOutcome::OverLimit` before it reserves.
    /// Setting `limit` to the largest `Cost` admits every quote.
    pub fn model_call(
        &self,
        lease: &Lease,
        run: RunId,
        policy: &ModelPolicy,
        append: &[u8],
        limit: Cost,
    ) -> Result<ModelOutcome, KernelError> {
        let (task, version) = self.running(lease)?;
        let admission = self.reads_own(&task, version)?;
        if admission.len() + INPUT_ROOM > TRANSACTION_BOUND {
            return Err(KernelError::TooLarge);
        }
        let id = run_entry_id(run, TraceLabel::Checkpoint, 0);
        let Some(checkpoint) = self.run_entry(id, &task, run, TraceLabel::Checkpoint)? else {
            return Err(KernelError::NotFound(Key::TraceEntry(id)));
        };
        let history = self.history(&task, run, &checkpoint)?;
        if !self.continues(&task, run, history.position, &policy.instruction_text)? {
            return Err(KernelError::Contended);
        }
        let mut hasher = ContentHasher::default();
        hasher.update(&policy.instruction_text);
        let mut len = policy.instruction_text.len() as u64;
        for (index, &hash) in history.payloads.iter().enumerate() {
            // The instruction text is part 0 of the manifest, so a refusal names part `index + 1`.
            let bytes = self.verified_blob(task.compartment, index + 1, hash);
            let bytes = bytes.map_err(kind_only)?;
            hasher.update(&bytes);
            len = grown(len, bytes.len())?;
        }
        hasher.update(append);
        let len = grown(len, append.len())?;
        let model = &self.ports.model_access;
        let hold = model.quote(&policy.model, len, policy.max_output);
        if hold > limit {
            return Ok(ModelOutcome::OverLimit);
        }
        let hash = hasher.finish();
        let correlation = self.mint(CorrelationId::mint)?;
        let placed = Some((task.scope, task.compartment));
        let scope = self.reserve_placed(lease, correlation, hold, placed)?;
        let turn = Turn {
            kernel: self,
            task: &task,
            run,
            policy,
            position: history.position,
            correlation,
            scope,
            hold,
            admission,
        };
        match turn.send(history, append, len, hash) {
            Ok(sent) => turn.settle(sent),
            Err(error) => {
                let _ = self.settle_spend(scope, correlation, NOTHING);
                Err(error)
            }
        }
    }
}

type Reply = Result<ModelAnswer, ModelError>;

struct Turn<'a> {
    kernel: &'a Kernel,
    task: &'a Task,
    run: RunId,
    policy: &'a ModelPolicy,
    position: u64,
    correlation: CorrelationId,
    scope: ScopeId,
    hold: Cost,
    admission: Transaction,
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

    /// The answer for a write of the input or the request entry, which commits under the lease's fence.
    fn taken(&self, written: Result<Written, TraceError>) -> Result<(), KernelError> {
        match written.map_err(kind_only)? {
            Written::New => Ok(()),
            Written::Taken | Written::Guarded(_) => Err(KernelError::Contended),
            Written::Fenced => Err(self.lost()),
        }
    }

    /// `renew`'s answer for a lease the fence refused: `TaskCancelled` where a fresh read finds the task
    /// cancelled, and `LeaseLost` otherwise.
    fn lost(&self) -> KernelError {
        let held = self.kernel.fetch::<Task>(Key::Task(self.task.id));
        if held.is_ok_and(|(task, _)| task.state == TaskState::Cancelled) {
            KernelError::TaskCancelled
        } else {
            KernelError::LeaseLost
        }
    }

    fn send(
        &self,
        history: History,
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
        let kind = TraceLabel::Input.kind();
        let guarded = history
            .absent
            .into_iter()
            .fold(self.admission.clone(), |tx, id| {
                tx.check(Key::TraceEntry(id), Expect::Absent)
            });
        self.taken(kernel.write_guarded_entry(input, &context, kind, append, &guarded))?;
        let mut parts = history.parts;
        parts.insert(0, EvidenceRef::Blob(instructions));
        parts.push(EvidenceRef::Trace(input));
        let count = parts.len() as u64;
        let manifest = Manifest::new(parts, vec![1, count], len, hash)
            .map_err(|error| KernelError::Trace(TraceError::MalformedManifest(error)))?;
        let request = self.id(TraceLabel::Request);
        let (written, stored) = kernel
            .record_request_at(request, &context, &manifest, &self.admission)
            .map_err(kind_only)?;
        self.taken(Ok(written))?;
        let entry = kernel.trace_entry(request).map_err(kind_only)?;
        let task = self.task;
        let own = entry.task == task.id
            && entry.run == self.run
            && entry.compartment == task.compartment
            && entry.payload_ref == PayloadRef::Stored(stored);
        if !own {
            return Err(KernelError::Contended);
        }
        let prompt = kernel.rebuild_entry(&entry).map_err(kind_only)?;
        let cut = policy.instruction_text.len() as u64;
        let quoted = prompt.bytes().len() as u64 == len
            && prompt.breakpoint_offsets() == [cut, len]
            && ContentHash::of(prompt.bytes()) == hash;
        if !quoted {
            return Err(KernelError::Contended);
        }
        let sent = ModelRequest {
            prompt: prompt.bytes(),
            breakpoints: prompt.breakpoint_offsets(),
            model: &policy.model,
            instructions: &policy.instructions,
            max_output: policy.max_output,
        };
        Ok(kernel.ports.model_access.call(self.correlation, &sent))
    }

    fn settle(&self, sent: Reply) -> Result<ModelOutcome, KernelError> {
        let kernel = self.kernel;
        let ends = [
            TraceLabel::Output,
            TraceLabel::Fault,
            TraceLabel::LateOutput,
        ];
        let [output, fault, late] = ends.map(|label| self.id(label));
        let next = self.position.checked_add(1);
        let next = next.map(|next| run_entry_id(self.run, TraceLabel::Input, next));
        let (label, context, payload) = match &sent {
            Ok(answer) => {
                let mut context = self.context(answer.cost);
                context.model_version = Some(answer.model.clone());
                (TraceLabel::Output, context, answer.output.as_slice())
            }
            Err(error) => {
                let fault = error.fault();
                let context = self.context(fault.charge(self.hold));
                (TraceLabel::Fault, context, fault.as_str().as_bytes())
            }
        };
        let asked = context.cost;
        let write = |label: TraceLabel, absent: &[TraceId]| {
            kernel.write_entry_at(self.id(label), &context, label.kind(), payload, absent)
        };
        // Each terminal write checks the position's other two terminal ids absent, so the turn writes one
        // terminal entry at most. The next input alone, standing first, sends an answer to the late id.
        let wrote = if label == TraceLabel::Output {
            let absent: Vec<TraceId> = next.into_iter().chain([fault, late]).collect();
            match write(label, &absent) {
                Ok(Written::Guarded(Key::TraceEntry(met))) if Some(met) == next => {
                    write(TraceLabel::LateOutput, &[output, fault])
                }
                result => result,
            }
        } else {
            write(label, &[output, late])
        };
        // `settle` attempts to charge the hold for the outcome before returning a trace-write error.
        let settled = kernel.settle_applied(self.scope, self.correlation, asked);
        match wrote.map_err(kind_only)? {
            Written::New => {}
            Written::Taken | Written::Guarded(_) | Written::Fenced => {
                let refused = PortError::new(PortErrorKind::Refused, "");
                return Err(KernelError::Trace(TraceError::Port(refused)));
            }
        }
        let charge = if matches!(settled, Ok(true)) {
            asked
        } else {
            self.hold
        };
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
