//! `model_call` is the kernel's one caller of `ModelAccess::call`. It reserves the quoted cost before it sends,
//! sends the bytes the trace rebuilds from the run's stored entries, and settles the hold after the send.

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::model_access::{ModelAnswer, ModelError, ModelRequest};
use tod_core::ports::record_store::{CommitError, Expect, TRANSACTION_BOUND, Transaction};
use tod_core::records::{
    ContentHash, ContentHasher, CorrelationId, Cost, EvidenceRef, Hold, Key, PayloadRef, RunId,
    ScopeId, Spend, Task, TaskState, TraceEntry, TraceId,
};
use tod_core::run::MAX_FRAME_BODY_LEN;
use tod_core::trace::{
    MAX_MANIFEST_LEN, Manifest, ManifestError, TraceContext, TraceError, TraceLabel, run_entry_id,
};
use tod_core::verbs::{Lease, ModelOutcome, ModelPolicy};

use crate::gate::chain_reads;
use crate::spend::Settlement;
use crate::trace::{Written, kind_only, stored_hash};
use crate::{ATTEMPTS, DenialKind, Kernel, KernelError, commit_error};

mod provider;

pub(crate) use provider::KeptRun;

const NOTHING: Cost = Cost::from_billionths(0);

/// `provider_call` checks `answer.output` against `MAX_ANSWER_LEN` before settlement.
/// At the frame limit, postcard uses one tag byte and a three-byte length for `RunReply::Model`.
pub(crate) const MAX_ANSWER_LEN: usize = MAX_FRAME_BODY_LEN - 4;
const _: () = assert!(MAX_ANSWER_LEN >= 1 << 14 && MAX_ANSWER_LEN < 1 << 21);

pub(crate) const ENDS: [TraceLabel; 3] = [
    TraceLabel::Output,
    TraceLabel::Fault,
    TraceLabel::LateOutput,
];

/// An input commit adds at most six entries (`INPUT_ROOM`) to its admission: five absence checks and one put.
const INPUT_ROOM: usize = 6;
const _: () = assert!(ENDS.len() + 2 <= INPUT_ROOM);

/// A turn's manifest reserves 84 bytes of `MAX_MANIFEST_LEN` for its frame and allows 17 bytes for each trace
/// part.
const MOST_PARTS: usize = (MAX_MANIFEST_LEN - 84) / 17;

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

fn malformed(error: ManifestError) -> KernelError {
    KernelError::Trace(TraceError::MalformedManifest(error))
}

/// The snapshot of a task and its chain, and whether a scope of that chain is paused.
type Admitted = (Transaction, bool);

impl Kernel {
    /// The final scope read defines the snapshot. Each earlier row must still have its observed
    /// version after that read, so the task and grants held together at that instant.
    /// `reads_own` returns `Contended` when a scope row moved and `None` when only the task row moved.
    fn reads_own(&self, task: &Task, version: u64) -> Result<Option<Admitted>, KernelError> {
        let mut rows = vec![(Key::Task(task.id), Some(version))];
        let chain = self.scope_chain(task.scope, &mut rows)?;
        let chain = chain
            .filter(|chain| chain_reads(chain, task.compartment))
            .ok_or(KernelError::Denied(DenialKind::Read))?;
        rows.pop();
        if !self.unchanged(&rows[1..])? {
            return Err(KernelError::Contended);
        }
        if !self.unchanged(&rows[..1])? {
            return Ok(None);
        }
        let guarded = Transaction::new()
            .fence(task.id, task.fencing_token)
            .check(Key::Task(task.id), Expect::Version(version));
        let paused = chain.iter().any(|(scope, _)| scope.paused_at.is_some());
        let checked = chain.into_iter().fold(guarded, |tx, (scope, version)| {
            tx.check(Key::Scope(scope.id), Expect::Version(version))
        });
        Ok(Some((checked, paused)))
    }

    /// `admitted` returns the task read by `running` and the snapshot transaction from `reads_own` for that task.
    /// `admitted` returns `Contended` if the fresh task's scope or compartment differs from the original task's.
    /// `admitted` returns `Contended` if all `ATTEMPTS` calls to `reads_own` return `None`.
    pub(crate) fn admitted(
        &self,
        lease: &Lease,
        mut held: (Task, u64),
    ) -> Result<(Task, Admitted), KernelError> {
        for attempt in 1..=ATTEMPTS {
            if let Some(admission) = self.reads_own(&held.0, held.1)? {
                return Ok((held.0, admission));
            }
            if attempt < ATTEMPTS {
                let placed = (held.0.scope, held.0.compartment);
                held = self.running(lease)?;
                if (held.0.scope, held.0.compartment) != placed {
                    return Err(KernelError::Contended);
                }
            }
        }
        Err(KernelError::Contended)
    }

    /// `turn_admission` returns `TooLarge` if the remaining transaction capacity is less than `INPUT_ROOM`.
    fn turn_admission(
        &self,
        lease: &Lease,
        held: (Task, u64),
    ) -> Result<(Task, Admitted), KernelError> {
        let (task, admission) = self.admitted(lease, held)?;
        if admission.0.len() + INPUT_ROOM > TRANSACTION_BOUND {
            return Err(KernelError::TooLarge);
        }
        Ok((task, admission))
    }

    /// With `by_chain` a pause of a scope of the task's chain refuses as the store's does.
    fn begun(
        &self,
        lease: &Lease,
        run: RunId,
        by_chain: bool,
    ) -> Result<(Task, Transaction, Expect, TraceEntry), KernelError> {
        let (task, (admission, paused)) = self.turn_admission(lease, self.running(lease)?)?;
        let store = self.unpaused_store()?;
        if paused && by_chain {
            return Err(KernelError::Paused);
        }
        let id = run_entry_id(run, TraceLabel::Checkpoint, 0);
        let checkpoint = self.run_entry(id, &task, run, TraceLabel::Checkpoint)?;
        let checkpoint = checkpoint.ok_or(KernelError::NotFound(Key::TraceEntry(id)))?;
        Ok((task, admission, store, checkpoint))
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
            if index >= MOST_PARTS {
                return Err(malformed(ManifestError::TooLong));
            }
            let hash = stored_hash(entry, compartment, index).map_err(kind_only)?;
            history.payloads.push(hash);
            Ok(())
        };
        keep(&mut history, checkpoint)?;
        let mut previous: Option<[TraceId; 3]> = None;
        loop {
            let position = history.position;
            let input = run_entry_id(run, TraceLabel::Input, position);
            let stands = self.run_entry(input, task, run, TraceLabel::Input)?;
            if let Some([output, fault, late]) = previous.take() {
                match self.run_entry(output, task, run, TraceLabel::Output)? {
                    Some(entry) => {
                        let beside = [(fault, TraceLabel::Fault), (late, TraceLabel::LateOutput)];
                        for (id, label) in beside {
                            if self.run_entry(id, task, run, label)?.is_some() {
                                return Err(KernelError::Contended);
                            }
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
            previous = Some(ENDS.map(|label| run_entry_id(run, label, position)));
            history.position = position.checked_add(1).ok_or(KernelError::OutOfRange)?;
        }
    }

    fn last_request(
        &self,
        task: &Task,
        run: RunId,
        position: u64,
        text: &[u8],
    ) -> Result<Option<Manifest>, KernelError> {
        for earlier in (0..position).rev() {
            let id = run_entry_id(run, TraceLabel::Request, earlier);
            let Some(entry) = self.run_entry(id, task, run, TraceLabel::Request)? else {
                continue;
            };
            let hash = match entry.payload_ref {
                PayloadRef::Stored(hash) if entry.compartment == task.compartment => hash,
                _ => return Err(KernelError::Contended),
            };
            let manifest = self
                .stored_manifest(task.compartment, &hash)
                .map_err(kind_only)?;
            let instructions = EvidenceRef::Blob(ContentHash::of(text));
            if manifest.parts().first() != Some(&instructions) {
                return Err(KernelError::Contended);
            }
            return Ok(Some(manifest));
        }
        Ok(None)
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
        let mut told = (NOTHING, false);
        self.turn(lease, run, policy, append, Some(limit), &mut told)
    }

    /// `charged_model_call` returns `OutcomeUnknown` in place of `Contended` or `Paused` once the turn has
    /// committed its input entry.
    pub(crate) fn charged_model_call(
        &self,
        lease: &Lease,
        run: RunId,
        policy: &ModelPolicy,
        append: &[u8],
        limit: Option<Cost>,
    ) -> (Result<ModelOutcome, KernelError>, Cost) {
        let mut told = (NOTHING, false);
        let outcome = match self.turn(lease, run, policy, append, limit, &mut told) {
            Err(KernelError::Contended | KernelError::Paused) if told.1 => {
                Err(KernelError::OutcomeUnknown)
            }
            outcome => outcome,
        };
        (outcome, told.0)
    }

    fn turn(
        &self,
        lease: &Lease,
        run: RunId,
        policy: &ModelPolicy,
        append: &[u8],
        limit: Option<Cost>,
        (charged, input): &mut (Cost, bool),
    ) -> Result<ModelOutcome, KernelError> {
        let (task, mut admission, store, checkpoint) = self.begun(lease, run, false)?;
        let history = self.history(&task, run, &checkpoint)?;
        let last = self.last_request(&task, run, history.position, &policy.instruction_text)?;
        let mut hasher = ContentHasher::default();
        hasher.update(&policy.instruction_text);
        let mut len = policy.instruction_text.len() as u64;
        let mut kept = last.is_none();
        for (index, &hash) in history.payloads.iter().enumerate() {
            // The instruction text is part 0 of the manifest, so a refusal names part `index + 1`.
            let bytes = self.verified_blob(task.compartment, index + 1, hash);
            let bytes = bytes.map_err(kind_only)?;
            hasher.update(&bytes);
            len = grown(len, bytes.len())?;
            if let Some(last) = &last
                && index + 2 == last.parts().len()
            {
                kept = (len, hasher.finish()) == (last.total_len(), last.prompt_hash());
            }
        }
        if !kept {
            return Err(KernelError::Contended);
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
        let (scope, hold) = self.reserve_placed(lease, correlation, hold, placed, None)?;
        let turn = Turn {
            kernel: self,
            lease,
            task: &task,
            run,
            policy,
            position: history.position,
            store,
            scope,
            hold,
            quoted_len: len,
        };
        let sent = turn.send(&mut admission, history, append, len, hash, input);
        turn.close(sent, &admission, charged)
    }
}

type Reply = Result<ModelAnswer, ModelError>;

/// `EndWrite` distinguishes an acknowledged commit from a read-back after `PortErrorKind::OutcomeUnknown` and from a
/// refusal.
enum EndWrite {
    /// `Settled` records an acknowledged joint commit of the entry and the spend row from `settled_row`.
    Settled,
    /// `Alone` records an acknowledged entry-only commit.
    Alone,
    ReadBack,
    /// `Written::Taken` yields `Refused(Some(Key::TraceEntry(id)))`, `Written::Guarded(key)` yields `Refused(Some(key))`
    /// and `Written::Fenced` yields `Refused(None)`.
    Refused(Option<Key>),
}

struct Turn<'a> {
    kernel: &'a Kernel,
    lease: &'a Lease,
    task: &'a Task,
    run: RunId,
    policy: &'a ModelPolicy,
    position: u64,
    store: Expect,
    scope: ScopeId,
    hold: Hold,
    quoted_len: u64,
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

    /// `admit` commits the turn's `label` entry under `admission` and an absence check for each id of `absent`.
    /// `admit` returns `Contended` if the fresh task's scope or compartment differs from the turn's task's.
    fn admit(
        &self,
        admission: &mut Transaction,
        label: TraceLabel,
        context: &TraceContext,
        stored: ContentHash,
        absent: &[TraceId],
    ) -> Result<(), KernelError> {
        let (kernel, task, id) = (self.kernel, self.task, self.id(label));
        for attempt in 1..=ATTEMPTS {
            let mut guarded = absent.iter().fold(admission.clone(), |tx, &id| {
                tx.check(Key::TraceEntry(id), Expect::Absent)
            });
            if label == TraceLabel::Request {
                guarded = guarded.check(Key::Scope(ScopeId::STORE), self.store);
            }
            let wrote = kernel.commit_entry(id, context, label.kind(), stored, &guarded);
            match wrote.map_err(kind_only)? {
                Written::New => return Ok(()),
                Written::Guarded(Key::Task(_)) if attempt < ATTEMPTS => {
                    let held = kernel.running(self.lease)?;
                    if (held.0.scope, held.0.compartment) != (task.scope, task.compartment) {
                        return Err(KernelError::Contended);
                    }
                    let fresh = kernel.turn_admission(self.lease, held)?.1.0;
                    if fresh.guards().get(2..) != admission.guards().get(2..) {
                        return Err(KernelError::Contended);
                    }
                    *admission = fresh;
                }
                Written::Guarded(Key::Scope(ScopeId::STORE)) => {
                    kernel.unpaused_store()?;
                    break;
                }
                Written::Taken | Written::Guarded(_) => break,
                Written::Fenced => return Err(self.lost()),
            }
        }
        Err(KernelError::Contended)
    }

    /// `lost` returns `TaskCancelled` when a fresh read finds the task cancelled, and `LeaseLost` otherwise.
    fn lost(&self) -> KernelError {
        let held = self.kernel.fetch::<Task>(Key::Task(self.task.id));
        if held.is_ok_and(|(task, _)| task.state == TaskState::Cancelled) {
            KernelError::TaskCancelled
        } else {
            KernelError::LeaseLost
        }
    }

    /// `holds` uses a check-only transaction to validate the lease fence, the task version, and each scope-row
    /// version in the chain. `holds` returns `false` on a version conflict.
    fn holds(&self, admission: &Transaction) -> Result<bool, KernelError> {
        match self.kernel.ports.record_store.commit(admission.clone()) {
            Ok(()) => Ok(true),
            Err(CommitError::Conflict(_)) => Ok(false),
            Err(CommitError::Fenced(_)) => Err(self.lost()),
            Err(error) => Err(commit_error(error)),
        }
    }

    /// `admit_reply` checks authority at reply release so that a grant revocation during the call blocks
    /// delivery.
    fn admit_reply(&self, admission: &Transaction) -> Result<(), KernelError> {
        if self.holds(admission)? {
            return Ok(());
        }
        let held = self.kernel.running(self.lease)?;
        if (held.0.scope, held.0.compartment) != (self.task.scope, self.task.compartment) {
            return Err(KernelError::OutcomeUnknown);
        }
        let fresh = match self.kernel.admitted(self.lease, held) {
            Ok((_, (fresh, _))) => fresh,
            Err(KernelError::Contended) => return Err(KernelError::OutcomeUnknown),
            Err(error) => return Err(error),
        };
        if fresh.len() > TRANSACTION_BOUND || !self.holds(&fresh)? {
            return Err(KernelError::OutcomeUnknown);
        }
        Ok(())
    }

    fn put(&self, bytes: &[u8]) -> Result<ContentHash, KernelError> {
        let stored = self
            .kernel
            .ports
            .blob_store
            .put(self.task.compartment, bytes);
        stored.map_err(|error| kind_only(TraceError::Port(error)))
    }

    /// `send` returns an outer `Err` only for a failure ahead of `ModelAccess::call`, and returns the answer or the
    /// fault of that call as `Ok(reply)`.
    fn send(
        &self,
        admission: &mut Transaction,
        history: History,
        append: &[u8],
        len: u64,
        hash: ContentHash,
        committed: &mut bool,
    ) -> Result<Reply, KernelError> {
        let (kernel, policy) = (self.kernel, self.policy);
        let instructions = self.put(&policy.instruction_text)?;
        let (input, context) = (self.id(TraceLabel::Input), self.context(NOTHING));
        let stored = self.put(append)?;
        self.admit(
            admission,
            TraceLabel::Input,
            &context,
            stored,
            &history.absent,
        )?;
        *committed = true;
        let mut parts = history.parts;
        parts.insert(0, EvidenceRef::Blob(instructions));
        parts.push(EvidenceRef::Trace(input));
        let count = parts.len() as u64;
        let manifest = Manifest::new(parts, vec![1, count], len, hash).map_err(malformed)?;
        let request = self.id(TraceLabel::Request);
        let (payload, stored) = kernel
            .request_blob(&context, &manifest)
            .map_err(kind_only)?;
        self.admit(admission, TraceLabel::Request, &context, payload, &[])?;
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
        Ok(kernel.ports.model_access.call(self.hold.correlation, &sent))
    }

    /// The caller passes an outer `Err` in `sent` only for a failure ahead of the model port's call. `close` then
    /// attempts to settle the hold at `NOTHING` and returns that error. The caller passes every port outcome, an
    /// answer or a fault, as `Ok(reply)`.
    fn close(
        &self,
        sent: Result<Reply, KernelError>,
        admission: &Transaction,
        charged: &mut Cost,
    ) -> Result<ModelOutcome, KernelError> {
        match sent {
            Ok(sent) => self.settle(sent, admission, charged),
            Err(error) => {
                let _ = self.kernel.settle_applied(
                    self.scope,
                    Settlement::Reserved(&self.hold, None),
                    NOTHING,
                );
                Err(error)
            }
        }
    }

    /// `end` commits the `label` entry in one transaction with the spend row from `settled_row`. `end` replans after a
    /// spend-row conflict and attempts the joint commit at most `ATTEMPTS` times. When `settled_row` yields no row, or
    /// all `ATTEMPTS` joint commits encounter spend-row conflicts, `end` returns the result of `alone()`.
    ///
    /// If `Err(failed)` reaches the `attempt == 1` check, `end` returns `Err(failed)` on the first attempt and calls
    /// `alone()` on later attempts.
    ///
    /// See `docs/decisions/563-a-call-s-end-entry-commits-with-the-settle-of-its-hold.md`. Each commit takes `over` through
    /// `Kernel::with_pause`, and a conflict on the scope's row replans too.
    fn end(
        &self,
        label: TraceLabel,
        context: &TraceContext,
        payload: &[u8],
        absent: &[TraceId],
        over: Option<&str>,
    ) -> Result<EndWrite, KernelError> {
        let (kernel, id) = (self.kernel, self.id(label));
        let stored = self.put(payload)?;
        let hold = Settlement::Reserved(&self.hold, over);
        let commit = |row: Transaction, applied: EndWrite| {
            let guarded = absent
                .iter()
                .fold(row, |tx, &id| tx.check(Key::TraceEntry(id), Expect::Absent));
            let wrote = kernel.commit_entry(id, context, label.kind(), stored, &guarded);
            Ok(match wrote.map_err(kind_only)? {
                Written::New => applied,
                Written::Taken => EndWrite::Refused(Some(Key::TraceEntry(id))),
                Written::Guarded(key) => EndWrite::Refused(Some(key)),
                Written::Fenced => EndWrite::Refused(None),
            })
        };
        let alone = || {
            let row = kernel.with_pause(self.scope, Transaction::new(), over)?;
            commit(row, EndWrite::Alone)
        };
        let released = || {
            let row = kernel.load::<Spend>(&Key::Spend(self.scope));
            matches!(row, Ok(Some((row, _))) if !row.holds.contains(&self.hold))
        };
        for attempt in 1..=ATTEMPTS {
            let Ok(Some(row)) = kernel.settled_row(self.scope, &hold, context.cost) else {
                break;
            };
            let failed = match commit(row, EndWrite::Settled) {
                Ok(EndWrite::Refused(Some(Key::Spend(_) | Key::Scope(_)))) => continue,
                Ok(wrote) => return Ok(wrote),
                Err(failed) => failed,
            };
            if matches!(&failed, KernelError::Trace(TraceError::Port(error))
                if error.kind() == PortErrorKind::OutcomeUnknown)
            {
                match kernel.run_entry(id, self.task, self.run, label) {
                    Ok(Some(entry))
                        if entry.cost == context.cost
                            && entry.payload_ref == PayloadRef::Stored(stored)
                            && released() =>
                    {
                        return Ok(EndWrite::ReadBack);
                    }
                    Ok(Some(_)) | Err(KernelError::WrongTask) => return Err(failed),
                    Ok(None) | Err(_) => {}
                }
            }
            if attempt == 1 {
                return Err(failed);
            }
            let ends = ENDS.map(|end| self.id(end));
            return match alone() {
                Ok(EndWrite::Alone) => Ok(EndWrite::Alone),
                Ok(EndWrite::Refused(Some(Key::TraceEntry(met)))) if !ends.contains(&met) => {
                    Ok(EndWrite::Refused(Some(Key::TraceEntry(met))))
                }
                _ => Err(failed),
            };
        }
        alone()
    }

    /// The figures of an answer whose counts price above the hold.
    fn over(&self, sent: &Reply) -> Option<String> {
        let usage = sent.as_ref().ok()?.usage;
        let price = self.kernel.ports.model_access.billed(usage)?;
        let (task, input, len) = (self.task.id, usage.input, self.quoted_len);
        let [price, quote] = [price, self.hold.amount].map(Cost::billionths);
        (price > quote).then(|| format!("task={task} input_tokens={input} body_bytes={len} price_billionths={price} quote_billionths={quote}"))
    }

    fn settle(
        &self,
        sent: Reply,
        admission: &Transaction,
        charged: &mut Cost,
    ) -> Result<ModelOutcome, KernelError> {
        let kernel = self.kernel;
        let [output, fault, late] = ENDS.map(|label| self.id(label));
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
                let context = self.context(fault.charge(self.hold.amount));
                (TraceLabel::Fault, context, fault.as_str().as_bytes())
            }
        };
        let asked = context.cost;
        let over = self.over(&sent);
        let over = over.as_deref();
        let write = |label, absent: &[TraceId]| self.end(label, &context, payload, absent, over);
        // The output write requires the fault id, the late-output id and the next input's id to be absent.
        // The fault write requires the output id and the late-output id to be absent.
        // A conflict on the next input's id triggers the late-output write.
        // The late-output write requires both the output and fault ids to be absent.
        let wrote = if label == TraceLabel::Output {
            let absent: Vec<TraceId> = next.into_iter().chain([fault, late]).collect();
            match write(label, &absent) {
                Ok(EndWrite::Refused(Some(Key::TraceEntry(met)))) if Some(met) == next => {
                    write(TraceLabel::LateOutput, &[output, fault])
                }
                result => result,
            }
        } else {
            write(label, &[output, late])
        };
        // `settle` attempts to charge the hold for the outcome before returning a trace-write error.
        let settled = match &wrote {
            Ok(EndWrite::Settled) => true,
            Ok(EndWrite::Alone | EndWrite::ReadBack) => false,
            Ok(EndWrite::Refused(_)) | Err(_) => {
                let hold = Settlement::Reserved(&self.hold, over);
                matches!(kernel.settle_applied(self.scope, hold, asked), Ok(true))
            }
        };
        let charge = if settled { asked } else { self.hold.amount };
        *charged = charge;
        if let EndWrite::Refused(_) = wrote? {
            let refused = PortError::new(PortErrorKind::Refused, "");
            return Err(KernelError::Trace(TraceError::Port(refused)));
        }
        Ok(match sent {
            Ok(answer) => {
                self.admit_reply(admission)?;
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

#[cfg(test)]
mod tests {
    use tod_core::records::{ContentHash, EvidenceRef, Timestamp, TraceId};
    use tod_core::trace::{MAX_MANIFEST_LEN, Manifest, ManifestError};

    use super::MOST_PARTS;

    #[test]
    fn an_earlier_request_past_the_manifest_bound_is_refused_by_its_length() {
        use tod_core::ports::wiring::InMemoryPorts;
        use tod_core::records::{
            CompartmentId, Cost, RunId, ScopeId, Serves, Task, TaskId, WorkerId,
        };
        use tod_core::trace::{TraceContext, TraceError, TraceLabel, run_entry_id};

        let at = Timestamp::from_millis(1);
        let memory = InMemoryPorts::new(3);
        let kernel = crate::Kernel::new(memory.ports(), WorkerId::mint(at, 1).unwrap());
        let scope = ScopeId::mint(at, 2).unwrap();
        let home = CompartmentId::of(scope);
        let id = TaskId::mint(at, 3).unwrap();
        let run = RunId::mint(at, 4).unwrap();
        let task = Task::new(id, Serves::Goal, scope, home, at);
        let context = TraceContext::new(id, run, Cost::from_billionths(0), scope, home);
        let request = run_entry_id(run, TraceLabel::Request, 0);
        kernel
            .write_entry_at(
                request,
                &context,
                TraceLabel::Request.kind(),
                &vec![2; MAX_MANIFEST_LEN + 1],
                &[],
            )
            .unwrap();
        assert_eq!(
            kernel.last_request(&task, run, 1, b"instructions"),
            Err(crate::KernelError::Trace(TraceError::MalformedManifest(
                ManifestError::TooLong
            )))
        );
    }

    /// The fixture models a turn's manifest.
    fn encoded(traces: usize, len: u64) -> Result<usize, ManifestError> {
        let hash = ContentHash::of(b"the instruction text");
        let id = TraceId::mint(Timestamp::from_millis(1), 1).expect("a time inside the id range");
        let mut parts = vec![EvidenceRef::Blob(hash)];
        parts.resize(traces + 1, EvidenceRef::Trace(id));
        let cuts = vec![1, parts.len() as u64];
        let manifest = Manifest::new(parts, cuts, len, hash).expect("rising cuts within the parts");
        manifest.to_bytes().map(|bytes| bytes.len())
    }

    #[test]
    fn the_most_trace_parts_fill_the_manifest_bound_at_every_length() {
        assert_eq!((MAX_MANIFEST_LEN, MOST_PARTS), (1 << 20, 61_676));
        assert_eq!(
            encoded(MOST_PARTS, u64::MAX),
            Ok(MAX_MANIFEST_LEN),
            "the most trace parts at the widest length fill the bound"
        );
        assert_eq!(
            encoded(MOST_PARTS, 0),
            Ok(MAX_MANIFEST_LEN - 9),
            "the narrowest length leaves less than one trace part's 17 bytes"
        );
        assert_eq!(
            encoded(MOST_PARTS + 1, 0),
            Err(ManifestError::TooLong),
            "one trace part more passes the bound at the narrowest length"
        );
    }
}
