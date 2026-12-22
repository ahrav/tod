//! `model_call` is the kernel's one caller of `ModelAccess::call`. It reserves the quoted cost before it sends,
//! sends the bytes the trace rebuilds from the run's stored entries, and settles the hold after the send.

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::model_access::{ModelAnswer, ModelError, ModelRequest};
use tod_core::ports::record_store::{CommitError, Expect, TRANSACTION_BOUND, Transaction};
use tod_core::records::{
    ContentHash, ContentHasher, CorrelationId, Cost, EvidenceRef, Key, PayloadRef, RunId, ScopeId,
    Spend, Task, TaskState, Timestamp, TraceEntry, TraceId,
};
use tod_core::trace::{
    MAX_MANIFEST_LEN, Manifest, ManifestError, TraceContext, TraceError, TraceLabel, run_entry_id,
};
use tod_core::verbs::{Lease, ModelOutcome, ModelPolicy};

use crate::gate::chain_reads;
use crate::trace::{Written, kind_only, stored_hash};
use crate::{ATTEMPTS, DenialKind, Kernel, KernelError, commit_error};

const NOTHING: Cost = Cost::from_billionths(0);

/// An input commit adds at most six entries (`INPUT_ROOM`) to its admission: five absence checks and one put.
const INPUT_ROOM: usize = 6;

/// A turn's manifest reserves 84 bytes of `MAX_MANIFEST_LEN` for its frame and allows 17 bytes for each trace
/// part.
const MOST_PARTS: usize = (MAX_MANIFEST_LEN - 84) / 17;

const OUTCOMES: [TraceLabel; 3] = [
    TraceLabel::Output,
    TraceLabel::Fault,
    TraceLabel::LateOutput,
];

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

/// `recast` keeps all 16 id bytes by using the first six as the minting timestamp.
fn recast<T>(bytes: [u8; 16], mint: fn(Timestamp, u128) -> Option<T>) -> T {
    let bits = u128::from_be_bytes(bytes);
    let at = Timestamp::from_millis((bits >> 80) as u64);
    mint(at, bits).expect("six bytes of time lie inside the id range")
}

fn behind(run: RunId, position: u64) -> TraceId {
    match position {
        0 => run_entry_id(run, TraceLabel::Checkpoint, 0),
        after => run_entry_id(run, TraceLabel::Input, after - 1),
    }
}

impl Kernel {
    /// The final scope read defines the snapshot. Each earlier row must still have its observed
    /// version after that read, so the task and grants held together at that instant.
    /// `reads_own` returns `Contended` when a scope row moved and `None` when only the task row moved.
    fn reads_own(&self, task: &Task, version: u64) -> Result<Option<Transaction>, KernelError> {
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
        let checked = chain.into_iter().fold(guarded, |tx, (scope, version)| {
            tx.check(Key::Scope(scope.id), Expect::Version(version))
        });
        Ok(Some(checked))
    }

    /// `admitted` returns the task read by `running` and the snapshot transaction from `reads_own` for that task.
    /// `admitted` returns `Contended` if the fresh task's scope or compartment differs from the original task's.
    /// `admitted` returns `Contended` if all `ATTEMPTS` calls to `reads_own` return `None`.
    pub(crate) fn admitted(
        &self,
        lease: &Lease,
        mut held: (Task, u64),
    ) -> Result<(Task, Transaction), KernelError> {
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
    ) -> Result<(Task, Transaction), KernelError> {
        let (task, admission) = self.admitted(lease, held)?;
        if admission.len() + INPUT_ROOM > TRANSACTION_BOUND {
            return Err(KernelError::TooLarge);
        }
        Ok((task, admission))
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
                let long = TraceError::MalformedManifest(ManifestError::TooLong);
                return Err(KernelError::Trace(long));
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
            previous = Some(OUTCOMES.map(|label| run_entry_id(run, label, position)));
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

    /// `charged_model_call` returns `OutcomeUnknown` in place of `Contended` once the turn has committed its
    /// input entry.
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
            Err(KernelError::Contended) if told.1 => Err(KernelError::OutcomeUnknown),
            outcome => outcome,
        };
        (outcome, told.0)
    }

    /// Settles each hold that an earlier turn of `task` left in the spend row of the task's scope, at the charge
    /// `left_charge` gives. The caller holds `lease` and has no turn of the task under way under the lease's
    /// token for the whole pass; the pass checks neither, and its fence orders it against turns under other
    /// tokens alone. The first failed read or settle ends the pass with its earlier settles standing. The callers
    /// drop that error: a hold that stays still counts against the cap.
    pub(crate) fn settle_left_holds(&self, lease: &Lease, task: &Task) -> Result<(), KernelError> {
        if lease.task != task.id {
            return Err(KernelError::WrongTask);
        }
        if task.lease_holder.is_none() || !task.is_well_formed() {
            return Err(KernelError::NotLeased);
        }
        let Some((row, _)) = self.load::<Spend>(&Key::Spend(task.scope))? else {
            return Ok(());
        };
        for hold in row.holds {
            let id = recast(hold.correlation.to_bytes(), TraceId::mint);
            let (run, positions) = match self.load::<TraceEntry>(&Key::TraceEntry(id))? {
                Some((entry, _)) if entry.task != task.id => continue,
                Some((entry, _)) if entry.kind.as_str() == TraceLabel::Checkpoint.as_str() => {
                    (entry.run, 0..=0)
                }
                Some((entry, _)) if entry.kind.as_str() == TraceLabel::Input.as_str() => {
                    (entry.run, 1..=MOST_PARTS as u64)
                }
                _ => continue,
            };
            // A derived id carries its run's six bytes of time, so this test bounds the search's cost and changes
            // no answer.
            if id.to_bytes()[..6] != run.to_bytes()[..6] {
                continue;
            }
            let Some(position) = positions.into_iter().find(|&at| behind(run, at) == id) else {
                continue;
            };
            let charge = self.left_charge(task, run, position, hold.amount)?;
            self.settle_applied(task.scope, hold.correlation, charge, Some(lease), None)?;
        }
        Ok(())
    }

    /// The charge of a hold by the entries its turn left at `position`, read in the order request, output, fault,
    /// late output, input:
    ///
    /// - no request entry and no outcome entry: nothing;
    /// - a request entry in the task's scope: the cost of the one outcome entry where its payload is stored, and
    ///   `hold` where its payload is a pointer or no outcome entry stands;
    /// - a request entry in another scope, beside an input entry of the same scope and compartment: nothing.
    ///
    /// # Errors
    ///
    /// `left_charge` returns `WrongTask` for a row of another task, run or label at one of the turn's ids. It
    /// returns `Contended` for an outcome entry with no request entry, for two outcome entries, for an outcome
    /// entry placed apart from its request entry, and for a request entry of another scope with no input entry
    /// placed beside it. With no request entry the first row met or failed read ends the reads; with one, a later
    /// `WrongTask` or failed read comes ahead of `Contended`.
    fn left_charge(
        &self,
        task: &Task,
        run: RunId,
        position: u64,
        hold: Cost,
    ) -> Result<Cost, KernelError> {
        let turn_entry =
            |label| self.run_entry(run_entry_id(run, label, position), task, run, label);
        let Some(request) = turn_entry(TraceLabel::Request)? else {
            for label in OUTCOMES {
                if turn_entry(label)?.is_some() {
                    return Err(KernelError::Contended);
                }
            }
            return Ok(NOTHING);
        };
        let placed = |entry: &TraceEntry| {
            (entry.scope, entry.compartment) == (request.scope, request.compartment)
        };
        let (mut outcome, mut conflict) = (None, false);
        for label in OUTCOMES {
            if let Some(entry) = turn_entry(label)? {
                conflict |= outcome.is_some() || !placed(&entry);
                let stored = matches!(entry.payload_ref, PayloadRef::Stored(_));
                outcome = Some(if stored { entry.cost } else { hold });
            }
        }
        if conflict {
            return Err(KernelError::Contended);
        }
        if request.scope != task.scope {
            return match turn_entry(TraceLabel::Input)? {
                Some(input) if placed(&input) => Ok(NOTHING),
                _ => Err(KernelError::Contended),
            };
        }
        Ok(outcome.unwrap_or(hold))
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
        let (task, mut admission) = self.turn_admission(lease, self.running(lease)?)?;
        let id = run_entry_id(run, TraceLabel::Checkpoint, 0);
        let Some(checkpoint) = self.run_entry(id, &task, run, TraceLabel::Checkpoint)? else {
            return Err(KernelError::NotFound(Key::TraceEntry(id)));
        };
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
        let placed = Some((task.scope, task.compartment));
        let own_input = Some(run_entry_id(run, TraceLabel::Input, history.position));
        let behind_turn = behind(run, history.position);
        let first = recast(behind_turn.to_bytes(), CorrelationId::mint);
        let reserve = |id| self.reserve_placed(lease, id, hold, placed, own_input);
        let (scope, reserved) = match reserve(first) {
            Err(KernelError::IllegalTransition) => reserve(self.mint(CorrelationId::mint)?)?,
            reserved => reserved?,
        };
        let correlation = reserved.correlation;
        let turn = Turn {
            kernel: self,
            lease,
            task: &task,
            run,
            policy,
            position: history.position,
            correlation,
            scope,
            hold,
        };
        match turn.send(&mut admission, history, append, len, hash, input) {
            Ok(sent) => turn.settle(sent, &admission, charged),
            Err(error) => {
                // A later turn at this position can hold under the same id.
                let own = Some(&reserved);
                let _ = self.settle_applied(scope, correlation, NOTHING, None, own);
                Err(error)
            }
        }
    }
}

type Reply = Result<ModelAnswer, ModelError>;

struct Turn<'a> {
    kernel: &'a Kernel,
    lease: &'a Lease,
    task: &'a Task,
    run: RunId,
    policy: &'a ModelPolicy,
    position: u64,
    correlation: CorrelationId,
    scope: ScopeId,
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
            let guarded = absent.iter().fold(admission.clone(), |tx, &id| {
                tx.check(Key::TraceEntry(id), Expect::Absent)
            });
            let wrote = kernel.commit_entry(id, context, label.kind(), stored, &guarded);
            match wrote.map_err(kind_only)? {
                Written::New => return Ok(()),
                Written::Guarded(Key::Task(_)) if attempt < ATTEMPTS => {
                    let held = kernel.running(self.lease)?;
                    if (held.0.scope, held.0.compartment) != (task.scope, task.compartment) {
                        return Err(KernelError::Contended);
                    }
                    let fresh = kernel.turn_admission(self.lease, held)?.1;
                    if fresh.guards().get(2..) != admission.guards().get(2..) {
                        return Err(KernelError::Contended);
                    }
                    *admission = fresh;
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
            Ok((_, fresh)) => fresh,
            Err(KernelError::Contended) => return Err(KernelError::OutcomeUnknown),
            Err(error) => return Err(error),
        };
        if fresh.len() > TRANSACTION_BOUND || !self.holds(&fresh)? {
            return Err(KernelError::OutcomeUnknown);
        }
        Ok(())
    }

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
        let put = |bytes: &[u8]| {
            let stored = kernel.ports.blob_store.put(self.task.compartment, bytes);
            stored.map_err(|error| kind_only(TraceError::Port(error)))
        };
        let instructions = put(&policy.instruction_text)?;
        let (input, context) = (self.id(TraceLabel::Input), self.context(NOTHING));
        let stored = put(append)?;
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
        let manifest = Manifest::new(parts, vec![1, count], len, hash)
            .map_err(|error| KernelError::Trace(TraceError::MalformedManifest(error)))?;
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
        Ok(kernel.ports.model_access.call(self.correlation, &sent))
    }

    fn settle(
        &self,
        sent: Reply,
        admission: &Transaction,
        charged: &mut Cost,
    ) -> Result<ModelOutcome, KernelError> {
        let kernel = self.kernel;
        let [output, fault, late] = OUTCOMES.map(|label| self.id(label));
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
        // The output write requires the fault id, the late-output id and the next input's id to be absent.
        // The fault write requires the output id and the late-output id to be absent.
        // A conflict on the next input's id triggers the late-output write.
        // The late-output write requires both the output and fault ids to be absent.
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
        let settled = kernel.settle_applied(self.scope, self.correlation, asked, None, None);
        let charge = if matches!(settled, Ok(true)) {
            asked
        } else {
            self.hold
        };
        *charged = charge;
        match wrote.map_err(kind_only)? {
            Written::New => {}
            Written::Taken | Written::Guarded(_) | Written::Fenced => {
                let refused = PortError::new(PortErrorKind::Refused, "");
                return Err(KernelError::Trace(TraceError::Port(refused)));
            }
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
    use std::sync::{Arc, Mutex};

    use tod_core::port_error::PortError;
    use tod_core::ports::record_store::{
        CommitError, DueIndex, Expect, IndexEntry, PageLimit, PendingSummary, Record, RecordKind,
        RecordStore, Transaction, Versioned,
    };
    use tod_core::records::{
        CompartmentId, ContentHash, CorrelationId, DeliveryId, EventId, EvidenceRef, FencingToken,
        Key, ScopeId, Serves, SourceId, Spend, Task, TaskId, Timestamp, TraceId, WorkerId,
    };
    use tod_core::trace::{MAX_MANIFEST_LEN, Manifest, ManifestError};
    use tod_core::verbs::Lease;

    use super::MOST_PARTS;

    #[test]
    fn an_earlier_request_past_the_manifest_bound_is_refused_by_its_length() {
        use tod_core::ports::wiring::InMemoryPorts;
        use tod_core::records::{Cost, RunId};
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

    fn leased_task() -> (Task, Lease) {
        let at = Timestamp::from_millis(1);
        let (scope, id) = (ScopeId::mint(at, 2).unwrap(), TaskId::mint(at, 3).unwrap());
        let token = FencingToken::new(1).unwrap();
        let task = Task {
            lease_holder: Some(WorkerId::mint(at, 4).unwrap()),
            lease_expires_at: Some(at),
            fencing_token: token,
            ..Task::new(id, Serves::Goal, scope, CompartmentId::of(scope), at)
        };
        (task, Lease::new(id, token, at))
    }

    fn spend_in(row: &Versioned) -> Spend {
        match row.clone().into_record() {
            Record::Spend(spend) => spend,
            other => panic!("{other:?} under a spend key"),
        }
    }

    /// The store holds `stored` and one spend row for `stored.scope`. The row's one hold uses the checkpoint ID
    /// from a run of `turn_of` as its correlation ID.
    fn with_left_hold(turn_of: TaskId, stored: &Task) -> crate::Kernel {
        use tod_core::ports::wiring::InMemoryPorts;
        use tod_core::records::{Admit, Cost, Hold, RunId};
        use tod_core::trace::{TraceContext, TraceLabel, run_entry_id};

        let at = Timestamp::from_millis(1);
        let memory = InMemoryPorts::new(3);
        let kernel = crate::Kernel::new(memory.ports(), WorkerId::mint(at, 1).unwrap());
        let (scope, home) = (stored.scope, stored.compartment);
        let run = RunId::mint(at, 5).unwrap();
        let anchor = run_entry_id(run, TraceLabel::Checkpoint, 0);
        let context = TraceContext::new(turn_of, run, Cost::from_billionths(0), scope, home);
        kernel
            .write_entry_at(anchor, &context, TraceLabel::Checkpoint.kind(), b"", &[])
            .unwrap();
        let correlation = super::recast(anchor.to_bytes(), CorrelationId::mint);
        let hold = Hold::new(correlation, Cost::from_billionths(7), at);
        let Admit::Admitted(row) =
            Spend::new(scope, home, at).admit(Cost::from_billionths(u64::MAX), hold)
        else {
            panic!("a hold under the cap");
        };
        let rows = Transaction::new()
            .put(Record::Spend(row), Expect::Absent)
            .put(Record::Task(stored.clone()), Expect::Absent);
        kernel.ports.record_store.commit(rows).unwrap();
        kernel
    }

    #[test]
    fn the_settling_pass_refuses_a_lease_of_another_task() {
        let at = Timestamp::from_millis(1);
        let scope = ScopeId::mint(at, 2).unwrap();
        let home = CompartmentId::of(scope);
        let (held, other) = (TaskId::mint(at, 3).unwrap(), TaskId::mint(at, 4).unwrap());
        let kernel = with_left_hold(other, &Task::new(held, Serves::Goal, scope, home, at));
        let spend = || kernel.ports.record_store.get(&Key::Spend(scope)).unwrap();
        let before = spend();
        let lease = Lease::new(held, FencingToken::new(0).unwrap(), at);
        let task = Task::new(other, Serves::Goal, scope, home, at);
        assert_eq!(
            kernel.settle_left_holds(&lease, &task),
            Err(crate::KernelError::WrongTask)
        );
        assert_eq!(spend(), before, "the other task's hold stands");
    }

    #[test]
    fn the_settling_pass_refuses_a_task_row_with_no_whole_lease() {
        let at = Timestamp::from_millis(1);
        let scope = ScopeId::mint(at, 2).unwrap();
        let home = CompartmentId::of(scope);
        let id = TaskId::mint(at, 3).unwrap();
        let holder = Some(WorkerId::mint(at, 4).unwrap());
        let token = FencingToken::new(1).unwrap();
        let not_leased = Err(crate::KernelError::NotLeased);
        let rows = [
            ("a holder and an expiry", holder, Some(at), Ok(())),
            ("no holder and no expiry", None, None, not_leased.clone()),
            ("a holder and no expiry", holder, None, not_leased.clone()),
            ("an expiry and no holder", None, Some(at), not_leased),
        ];
        for (name, lease_holder, lease_expires_at, want) in rows {
            let task = Task {
                lease_holder,
                lease_expires_at,
                fencing_token: token,
                ..Task::new(id, Serves::Goal, scope, home, at)
            };
            let kernel = with_left_hold(id, &task);
            let spend = || kernel.ports.record_store.get(&Key::Spend(scope)).unwrap();
            let before = spend();
            let answer = kernel.settle_left_holds(&Lease::new(id, token, at), &task);
            assert_eq!(answer, want, "{name}: the pass's answer");
            let rule = "the hold stands where the pass refuses the row, and only there";
            assert_eq!(spend() == before, want.is_err(), "{name}: {rule}");
        }
    }

    #[test]
    fn the_settling_pass_names_what_stands_at_an_outcome_id_with_no_request_entry() {
        use TraceLabel::{Fault, LateOutput, Output};
        use tod_core::records::{Cost, RunId};
        use tod_core::trace::{TraceContext, TraceLabel, run_entry_id};

        let (task, lease) = leased_task();
        let (at, scope, home, id) = (task.created_at, task.scope, task.compartment, task.id);
        let other = TaskId::mint(at, 6).unwrap();
        let (run, later) = (RunId::mint(at, 5).unwrap(), RunId::mint(at, 7).unwrap());
        let contended = Err(crate::KernelError::Contended);
        let wrong_task = Err(crate::KernelError::WrongTask);
        let rows = [
            ("no outcome entry", None, Ok(())),
            (
                "an output of this turn",
                Some((Output, Output, id, run)),
                contended.clone(),
            ),
            (
                "a fault of this turn",
                Some((Fault, Fault, id, run)),
                contended.clone(),
            ),
            (
                "a late output of this turn",
                Some((LateOutput, LateOutput, id, run)),
                contended,
            ),
            (
                "a row of another task",
                Some((Output, Output, other, run)),
                wrong_task.clone(),
            ),
            (
                "a row of another run",
                Some((Fault, Fault, id, later)),
                wrong_task.clone(),
            ),
            (
                "a row of another label",
                Some((LateOutput, Fault, id, run)),
                wrong_task,
            ),
        ];
        for (name, planted, want) in rows {
            let kernel = with_left_hold(id, &task);
            if let Some((slot, label, owner, of)) = planted {
                let context = TraceContext::new(owner, of, Cost::from_billionths(0), scope, home);
                let outcome = run_entry_id(run, slot, 0);
                kernel
                    .write_entry_at(outcome, &context, label.kind(), b"", &[])
                    .unwrap();
            }
            let spend = || kernel.ports.record_store.get(&Key::Spend(scope)).unwrap();
            let before = spend().expect("a spend row");
            let answer = kernel.settle_left_holds(&lease, &task);
            assert_eq!(answer, want, "{name}: the pass's answer");
            let stands = spend().expect("a spend row");
            if want.is_err() {
                let rule = "the versioned row stands where the pass refuses the position";
                assert_eq!(stands, before, "{name}: {rule}");
                continue;
            }
            let mut row = spend_in(&before);
            row.holds.remove(0);
            let released = (before.version() + 1, Record::Spend(row));
            let rule = "one put removes the one hold and leaves the settled amount";
            let stands = (stands.version(), stands.into_record());
            assert_eq!(stands, released, "{name}: {rule}");
        }
    }

    #[test]
    fn the_settling_pass_refuses_a_spend_row_with_two_holds_under_one_id() {
        use tod_core::records::{Cost, Hold};

        let (task, lease) = leased_task();
        let (at, scope) = (task.created_at, task.scope);
        let kernel = with_left_hold(task.id, &task);
        let store = &kernel.ports.record_store;
        let spend = || store.get(&Key::Spend(scope)).unwrap().expect("a spend row");
        let single = spend();
        let mut row = spend_in(&single);
        let copy = row.holds[0].clone();
        let between = CorrelationId::mint(at, 9).unwrap();
        row.holds
            .push(Hold::new(between, Cost::from_billionths(1), at));
        row.holds.push(copy.clone());
        let expect = Expect::Version(single.version());
        let doubled = Transaction::new().put(Record::Spend(row.clone()), expect);
        store.commit(doubled).unwrap();
        let before = spend();
        let answer = kernel.settle_left_holds(&lease, &task);
        assert_eq!(answer, Err(crate::KernelError::Contended));
        assert_eq!(spend(), before, "both holds stand");
        let charge = Cost::from_billionths(3);
        kernel
            .settle_spend(scope, copy.correlation, charge)
            .unwrap();
        row.holds.remove(0);
        row.settled = charge;
        let rule = "the unfenced settle replaces the first copy by its charge";
        assert_eq!(spend().into_record(), Record::Spend(row), "{rule}");
    }

    struct WriteAheadOfGet {
        inner: Arc<dyn RecordStore>,
        armed: Mutex<Option<(Key, Transaction)>>,
    }

    impl RecordStore for WriteAheadOfGet {
        fn max_version(&self) -> u64 {
            self.inner.max_version()
        }
        fn now(&self) -> Result<Timestamp, PortError> {
            self.inner.now()
        }
        fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
            let armed = self.armed.lock().unwrap().take_if(|(at, _)| at == key);
            if let Some((_, write)) = armed {
                self.inner.commit(write).expect("the armed write commits");
            }
            self.inner.get(key)
        }
        fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
            self.inner.scan(kind)
        }
        fn event_by_delivery(&self, delivery: &DeliveryId) -> Result<Option<Versioned>, PortError> {
            self.inner.event_by_delivery(delivery)
        }
        fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
            self.inner.pending_event_summary(source)
        }
        fn pending_events_by_correlation(
            &self,
            correlation: CorrelationId,
            after: Option<EventId>,
            limit: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            self.inner
                .pending_events_by_correlation(correlation, after, limit)
        }
        fn open_waits_of_task(
            &self,
            task: TaskId,
            after: Option<CorrelationId>,
            limit: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            self.inner.open_waits_of_task(task, after, limit)
        }
        fn records_with(
            &self,
            entry: &IndexEntry,
            after: Option<&Key>,
            limit: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            self.inner.records_with(entry, after, limit)
        }
        fn records_due(
            &self,
            index: DueIndex,
            through: Timestamp,
            after: Option<&(Timestamp, Key)>,
            limit: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            self.inner.records_due(index, through, after, limit)
        }
        fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
            self.inner.commit(transaction)
        }
    }

    #[test]
    fn the_settling_pass_refuses_another_id_doubled_behind_its_opening_read() {
        use tod_core::records::{Cost, Hold};

        let (task, lease) = leased_task();
        let (at, scope) = (task.created_at, task.scope);
        let stocked = with_left_hold(task.id, &task);
        let store = stocked.ports.record_store.clone();
        let spend = || store.get(&Key::Spend(scope)).unwrap().expect("a spend row");
        let put = |row: &Spend, version| {
            let expect = Expect::Version(version);
            Transaction::new().put(Record::Spend(row.clone()), expect)
        };
        let single = spend();
        let mut row = spend_in(&single);
        let left = row.holds[0].correlation;
        let other = CorrelationId::mint(at, 9).unwrap();
        let [first, second] = [1, 2].map(|n| Hold::new(other, Cost::from_billionths(n), at));
        row.holds.push(first);
        store.commit(put(&row, single.version())).unwrap();
        let opened = spend().version();
        row.holds.push(second);
        let anchor = Key::TraceEntry(super::recast(left.to_bytes(), TraceId::mint));
        let between = Arc::new(WriteAheadOfGet {
            inner: store.clone(),
            armed: Mutex::new(Some((anchor, put(&row, opened)))),
        });
        let mut ports = stocked.ports.clone();
        ports.record_store = between.clone();
        let kernel = crate::Kernel::new(ports, stocked.worker);
        let answer = kernel.settle_left_holds(&lease, &task);
        assert_eq!(answer, Err(crate::KernelError::Contended));
        let rule = "the other id was doubled behind the pass's opening read of the row";
        assert!(between.armed.lock().unwrap().is_none(), "{rule}");
        let stands = (spend().version(), spend().into_record());
        let rule = "the settle wrote nothing behind the write that doubled the other id";
        assert_eq!(stands, (opened + 1, Record::Spend(row.clone())), "{rule}");
        let charge = Cost::from_billionths(3);
        kernel.settle_spend(scope, other, charge).unwrap();
        row.holds.remove(1);
        row.settled = charge;
        let rule =
            "the unfenced settle replaces the first copy, of amount 1, and leaves the second";
        assert_eq!(spend().into_record(), Record::Spend(row.clone()), "{rule}");
        assert_eq!(kernel.settle_left_holds(&lease, &task), Ok(()));
        row.holds.remove(0);
        let rule = "with each id once in the row the pass releases the left hold at nothing";
        assert_eq!(spend().into_record(), Record::Spend(row), "{rule}");
    }

    #[test]
    fn the_settling_pass_searches_each_position_a_turn_can_hold() {
        use tod_core::records::{Cost, Hold, RunId};
        use tod_core::trace::{TraceContext, TraceLabel, run_entry_id};

        let (task, lease) = leased_task();
        let (at, scope, home, id) = (task.created_at, task.scope, task.compartment, task.id);
        let kernel = with_left_hold(id, &task);
        let store = &kernel.ports.record_store;
        let run = RunId::mint(at, 6).unwrap();
        let context = TraceContext::new(id, run, Cost::from_billionths(0), scope, home);
        let last = 61_676;
        let [reached, past] = [last - 1, last].map(|input| {
            let anchor = run_entry_id(run, TraceLabel::Input, input);
            kernel
                .write_entry_at(anchor, &context, TraceLabel::Input.kind(), b"", &[])
                .unwrap();
            let correlation = super::recast(anchor.to_bytes(), CorrelationId::mint);
            Hold::new(correlation, Cost::from_billionths(input), at)
        });
        let spend = || store.get(&Key::Spend(scope)).unwrap().expect("a spend row");
        let stored = spend();
        let mut row = spend_in(&stored);
        row.holds.extend([past.clone(), reached]);
        let grown = Transaction::new().put(
            Record::Spend(row.clone()),
            Expect::Version(stored.version()),
        );
        store.commit(grown).unwrap();
        let answer = kernel.settle_left_holds(&lease, &task);
        assert_eq!(answer, Ok(()));
        row.holds = vec![past];
        let rule = "the hold of the last position's turn is released, and the one past it stands";
        assert_eq!(spend().into_record(), Record::Spend(row), "{rule}");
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
