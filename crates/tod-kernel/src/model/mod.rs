//! `model_call` is the kernel's one caller of `ModelAccess::call`. It reserves the quoted cost before it sends,
//! sends the bytes the trace rebuilds from the run's stored entries, and settles the hold after the send.

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::model_access::{ModelAnswer, ModelError, ModelRequest};
use tod_core::ports::record_store::{CommitError, TRANSACTION_BOUND};
use tod_core::records::{
    ContentHash, ContentHasher, CorrelationId, Cost, EvidenceRef, Key, RunId, ScopeId, Task,
    TraceEntry, TraceId,
};
use tod_core::trace::{Manifest, TraceContext, TraceError, TraceLabel, run_entry_id};
use tod_core::verbs::{Lease, ModelOutcome, ModelPolicy};

use crate::gate::{chain_reads, expect_of};
use crate::leases::guarded;
use crate::trace::{Written, kind_only};
use crate::{DenialKind, Kernel, KernelError, commit_error};

const NOTHING: Cost = Cost::from_billionths(0);

struct History {
    position: u64,
    parts: Vec<EvidenceRef>,
    absent: Vec<TraceId>,
}

fn grown(len: u64, more: usize) -> Result<u64, KernelError> {
    u64::try_from(more)
        .ok()
        .and_then(|more| len.checked_add(more))
        .ok_or(KernelError::OutOfRange)
}

impl Kernel {
    fn model_grant(&self, task: &Task) -> Result<Vec<(Key, Option<u64>)>, KernelError> {
        let mut rows = Vec::new();
        let chain = self.scope_chain(task.scope, &mut rows)?;
        if chain.is_some_and(|chain| chain_reads(&chain, task.compartment)) {
            if rows.len() > TRANSACTION_BOUND - 2 {
                return Err(KernelError::TooLarge);
            }
            Ok(rows)
        } else {
            Err(KernelError::Denied(DenialKind::Read))
        }
    }

    pub(crate) fn run_entry(
        &self,
        id: TraceId,
        task: &Task,
        run: RunId,
        label: TraceLabel,
    ) -> Result<bool, KernelError> {
        match self.load::<TraceEntry>(&Key::TraceEntry(id))? {
            None => Ok(false),
            Some((entry, _))
                if entry.task == task.id && entry.run == run && entry.kind == label.kind() =>
            {
                Ok(true)
            }
            Some(_) => Err(KernelError::WrongTask),
        }
    }

    fn history(
        &self,
        task: &Task,
        run: RunId,
        checkpoint: TraceId,
    ) -> Result<History, KernelError> {
        let mut history = History {
            position: 0,
            parts: vec![EvidenceRef::Trace(checkpoint)],
            absent: Vec::new(),
        };
        loop {
            let position = history.position;
            let input = run_entry_id(run, TraceLabel::Input, position);
            if !self.run_entry(input, task, run, TraceLabel::Input)? {
                return Ok(history);
            }
            history.parts.push(EvidenceRef::Trace(input));
            // An output write requires its successor input to be absent.
            if let Some(&previous) = history.absent.first()
                && self.run_entry(previous, task, run, TraceLabel::Output)?
            {
                return Err(KernelError::Contended);
            }
            history.absent.clear();
            let output = run_entry_id(run, TraceLabel::Output, position);
            if self.run_entry(output, task, run, TraceLabel::Output)? {
                history.parts.push(EvidenceRef::Trace(output));
            } else {
                history.absent.push(output);
            }
            history.position = position.checked_add(1).ok_or(KernelError::OutOfRange)?;
        }
    }

    /// If the quote exceeds `limit`, `model_call` returns `ModelOutcome::OverLimit` before it reserves.
    /// Setting `limit` to the largest `Cost` admits every quote.
    ///
    /// Sending the prompt and releasing the answer each require a store transaction that checks the task
    /// version, lease token and effective read grant. The external handoff follows admission. If reply
    /// admission fails, the caller receives the error after the host records the outcome and attempts settlement.
    pub fn model_call(
        &self,
        lease: &Lease,
        run: RunId,
        policy: &ModelPolicy,
        append: &[u8],
        limit: Cost,
    ) -> Result<ModelOutcome, KernelError> {
        let mut charged = NOTHING;
        self.turn(lease, run, policy, append, Some(limit), &mut charged)
    }

    pub(crate) fn charged_model_call(
        &self,
        lease: &Lease,
        run: RunId,
        policy: &ModelPolicy,
        append: &[u8],
        limit: Option<Cost>,
    ) -> (Result<ModelOutcome, KernelError>, Cost) {
        let mut charged = NOTHING;
        let outcome = self.turn(lease, run, policy, append, limit, &mut charged);
        (outcome, charged)
    }

    fn turn(
        &self,
        lease: &Lease,
        run: RunId,
        policy: &ModelPolicy,
        append: &[u8],
        limit: Option<Cost>,
        charged: &mut Cost,
    ) -> Result<ModelOutcome, KernelError> {
        let (task, task_version) = self.running(lease)?;
        let chain_rows = self.model_grant(&task)?;
        let checkpoint = run_entry_id(run, TraceLabel::Checkpoint, 0);
        if !self.run_entry(checkpoint, &task, run, TraceLabel::Checkpoint)? {
            return Err(KernelError::NotFound(Key::TraceEntry(checkpoint)));
        }
        let history = self.history(&task, run, checkpoint)?;
        let mut hasher = ContentHasher::default();
        hasher.update(&policy.instruction_text);
        let mut len = policy.instruction_text.len() as u64;
        for (index, part) in history.parts.iter().enumerate() {
            // The instruction text is part 0 of the manifest, so a refusal names part `index + 1`.
            let bytes = self.read_part(task.compartment, index + 1, part);
            let bytes = bytes.map_err(kind_only)?;
            hasher.update(&bytes);
            len = grown(len, bytes.len())?;
        }
        hasher.update(append);
        let len = grown(len, append.len())?;
        let model = &self.ports.model_access;
        let hold = model.quote(&policy.model, len, policy.max_output);
        if limit.is_none_or(|limit| hold > limit) {
            return Ok(ModelOutcome::OverLimit);
        }
        let hash = hasher.finish();
        let correlation = self.mint(CorrelationId::mint)?;
        let placed = Some((task.scope, task.compartment));
        let scope = self.reserve_placed(lease, correlation, hold, placed)?;
        let turn = Turn {
            kernel: self,
            task: &task,
            lease,
            task_version,
            run,
            policy,
            position: history.position,
            correlation,
            scope,
            hold,
            chain: &chain_rows,
        };
        match turn.send(history, append, len, hash) {
            Ok(sent) => turn.settle(sent, charged),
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
    lease: &'a Lease,
    task_version: u64,
    run: RunId,
    policy: &'a ModelPolicy,
    position: u64,
    correlation: CorrelationId,
    scope: ScopeId,
    hold: Cost,
    chain: &'a [(Key, Option<u64>)],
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

    fn conflict(&self) -> KernelError {
        self.kernel
            .running(self.lease)
            .err()
            .unwrap_or(KernelError::Contended)
    }

    /// A successful guard transaction admits the handoff. The external I/O follows that decision.
    fn admitted(&self, chain: &[(Key, Option<u64>)]) -> Result<bool, KernelError> {
        let tx = chain.iter().fold(
            guarded(self.lease, self.task_version),
            |tx, (key, version)| tx.check(key.clone(), expect_of(*version)),
        );
        match self.kernel.ports.record_store.commit(tx) {
            Ok(()) => Ok(true),
            Err(CommitError::Conflict(Key::Scope(_))) => Ok(false),
            Err(CommitError::Conflict(Key::Task(_)) | CommitError::Fenced(_)) => {
                Err(self.conflict())
            }
            Err(error) => Err(commit_error(error)),
        }
    }

    fn admit_reply(&self) -> Result<(), KernelError> {
        if !self.admitted(self.chain)? {
            let grant = self.kernel.model_grant(self.task)?;
            if !self.admitted(&grant)? {
                return Err(KernelError::Contended);
            }
        }
        Ok(())
    }

    fn record_before_send(
        &self,
        context: &TraceContext,
        label: TraceLabel,
        bytes: &[u8],
        absent: &[TraceId],
    ) -> Result<TraceId, KernelError> {
        let id = self.id(label);
        let wrote = self.kernel.write_guarded_entry(
            id,
            context,
            label.kind(),
            bytes,
            guarded(self.lease, self.task_version),
            absent,
        );
        match wrote.map_err(kind_only)? {
            Written::New => Ok(id),
            Written::Taken => Err(KernelError::Contended),
            Written::Guarded => Err(self.conflict()),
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
        let context = self.context(NOTHING);
        let input =
            self.record_before_send(&context, TraceLabel::Input, append, &history.absent)?;
        let mut parts = history.parts;
        parts.insert(0, EvidenceRef::Blob(instructions));
        parts.push(EvidenceRef::Trace(input));
        let count = parts.len() as u64;
        let manifest = Manifest::new(parts, vec![1, count], len, hash)
            .map_err(|error| KernelError::Trace(TraceError::MalformedManifest(error)))?;
        let bytes = kernel
            .checked_manifest(&context, &manifest)
            .map_err(kind_only)?;
        let request = self.record_before_send(&context, TraceLabel::Request, &bytes, &[])?;
        let prompt = kernel.rebuild(request).map_err(kind_only)?;
        let cut = policy.instruction_text.len() as u64;
        let quoted = prompt.bytes().len() as u64 == len
            && prompt.breakpoint_offsets() == [cut, len]
            && ContentHash::of(prompt.bytes()) == hash;
        if !quoted || !self.admitted(self.chain)? {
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

    fn settle(&self, sent: Reply, charged: &mut Cost) -> Result<ModelOutcome, KernelError> {
        let kernel = self.kernel;
        let next = self.position.checked_add(1);
        let next: Vec<TraceId> = next
            .map(|next| run_entry_id(self.run, TraceLabel::Input, next))
            .into_iter()
            .collect();
        let (label, context, payload, absent) = match &sent {
            Ok(answer) => {
                let mut context = self.context(answer.cost);
                context.model_version = Some(answer.model.clone());
                let payload = answer.output.as_slice();
                (TraceLabel::Output, context, payload, next.as_slice())
            }
            Err(error) => {
                let fault = error.fault();
                let context = self.context(fault.charge(self.hold));
                (
                    TraceLabel::Fault,
                    context,
                    fault.as_str().as_bytes(),
                    &[][..],
                )
            }
        };
        let asked = context.cost;
        let wrote = kernel.write_entry_at(self.id(label), &context, label.kind(), payload, absent);
        // `settle` attempts to charge the hold for the outcome before returning a trace-write error.
        let settled = kernel.settle_spend(self.scope, self.correlation, asked);
        let charge = if settled.is_ok() { asked } else { self.hold };
        *charged = charge;
        match wrote.map_err(kind_only)? {
            Written::New => {}
            Written::Taken => return Err(KernelError::Contended),
            Written::Guarded => {
                let refused = PortError::new(PortErrorKind::Refused, "");
                return Err(KernelError::Trace(TraceError::Port(refused)));
            }
        }
        Ok(match sent {
            Ok(answer) => {
                self.admit_reply()?;
                ModelOutcome::Answered {
                    output: answer.output,
                    stop: answer.stop,
                    charge,
                }
            }
            Err(error) => ModelOutcome::Faulted {
                recovery: error.fault().recovery(),
                charge,
            },
        })
    }
}
