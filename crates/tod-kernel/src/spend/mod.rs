//! `reserve_spend` holds an amount against a scope's cap for a request in flight, and `settle_spend` replaces
//! that hold by the request's charge.

use tod_core::ports::model_access::ModelFault;
use tod_core::ports::record_store::{Expect, Record, Transaction};
use tod_core::records::{
    Admit, Alert, CompartmentId, CorrelationId, Cost, Hold, Key, Note, PayloadRef, RunId, Scope,
    ScopeId, Settle, Spend, Task, TaskId, TaskState, TraceEntry, TraceId,
};
use tod_core::trace::{TraceLabel, run_entry_id};
use tod_core::verbs::Lease;

use crate::gate::is_canonical_store;
use crate::model::ENDS;
use crate::{DenialKind, Kernel, KernelError, Plan, unavailable};

const DENIED: KernelError = KernelError::Denied(DenialKind::Budget);

pub(crate) enum Settlement<'a> {
    Correlation(CorrelationId),
    /// The text holds the figures of a call that was billed above its hold. Its settlement also pauses the scope.
    Reserved(&'a Hold, Option<&'a str>),
    Dead(&'a Hold, &'a Lease),
}

/// `Unended` holds the `TraceLabel::Request` entry of a call whose hold is at the bound and for which `dead_charge`
/// read no entry under any label in `ENDS`. The `TraceLabel::Request` entry and its owner task share the settled row's
/// `scope`, and the `TraceLabel::Request` entry has the owner task's `compartment`.
enum Judged {
    Charged(Cost),
    Unended(Box<TraceEntry>),
}

/// `version` is the store version of the `scope` row that the caller read.
pub(crate) fn budget_alert(scope: &Scope, version: u64) -> Alert {
    Alert::Budget {
        scope: scope.id,
        onset: scope.created_at,
        version,
    }
}

/// `dead_charge` treats a hold as having reached the bound when its age on the record store's clock is at least
/// `CALL_BOUND_MS`.
pub const CALL_BOUND_MS: u64 = 60_000;

impl Kernel {
    /// An admitted hold commits under the lease's fence and a check of the scope row at the version the plan
    /// read, so a lowered cap or a stale lease refuses the commit. The first over-cap denial for a scope
    /// version records the budget alert's note.
    ///
    /// # Errors
    ///
    /// `reserve_spend` returns `TaskCancelled` ahead of the lease's errors, and `IllegalTransition` for a task
    /// that is not `Running`. It returns `Unavailable` for a scope row that fails `Scope::is_well_formed`,
    /// `IllegalTransition` if a hold already uses `correlation`, and `Denied(Budget)` above the cap. An
    /// over-cap request returns `OutOfRange` if `alert.note(...)` returns `None`, propagates errors from the
    /// note lookup, and maps a blob put error through `unavailable`.
    ///
    /// A fitting reservation returns `OutOfRange` if its put and settlements would exceed the store's version ceiling.
    /// A compartment mismatch between an existing spend row and its scope returns `Unavailable`.
    pub fn reserve_spend(
        &self,
        lease: &Lease,
        correlation: CorrelationId,
        amount: Cost,
    ) -> Result<(), KernelError> {
        self.reserve_placed(lease, correlation, amount, None, None)
            .map(|_| ())
    }

    /// `reserve_spend`, with each plan's first read of the task also checked against `quoted`, the scope and
    /// the compartment the caller quoted from: a task found elsewhere is `Contended` before any write. It
    /// returns the scope whose spend row took the hold.
    pub(crate) fn reserve_placed(
        &self,
        lease: &Lease,
        correlation: CorrelationId,
        amount: Cost,
        quoted: Option<(ScopeId, CompartmentId)>,
        call: Option<(RunId, u64)>,
    ) -> Result<(ScopeId, Hold), KernelError> {
        self.attempt(|| {
            let task_key = Key::Task(lease.task);
            let held = self.fetch::<Task>(task_key.clone())?;
            let (vt, compartment) = (held.1, held.0.compartment);
            let scope_id = self.reservation_scope(lease, held)?;
            if quoted.is_some_and(|quoted| quoted != (scope_id, compartment)) {
                return Err(KernelError::Contended);
            }
            let scope_key = Key::Scope(scope_id);
            let (scope, vs) = self.fetch::<Scope>(scope_key.clone())?;
            let placed = match scope_id {
                ScopeId::STORE => is_canonical_store(&scope),
                _ => scope.is_well_formed(),
            };
            if !placed {
                return Err(KernelError::Unavailable);
            }
            let stored = self.load::<Spend>(&Key::Spend(scope_id))?;
            let now = self.now()?;
            let refuse = |reason| {
                let read = [(task_key.clone(), Some(vt)), (scope_key.clone(), Some(vs))];
                if self.unchanged(&read)? {
                    Err(reason)
                } else {
                    Ok(Plan::Retry)
                }
            };
            let (row, expect) = match stored {
                Some((row, _)) if row.compartment != scope.compartment => {
                    return refuse(KernelError::Unavailable);
                }
                Some((row, version)) => (row, Expect::Version(version)),
                None => (Spend::new(scope_id, scope.compartment, now), Expect::Absent),
            };
            let fenced = Transaction::new()
                .fence(lease.task, lease.token)
                .check(scope_key.clone(), Expect::Version(vs));
            // A task version change can leave the lease valid. The reservation may proceed if
            // the lease still passes fencing and the task is running in the original scope.
            let still_eligible = || -> Result<bool, KernelError> {
                let current = self.fetch::<Task>(task_key.clone())?;
                Ok(current.1 == vt || self.reservation_scope(lease, current)? == scope_id)
            };
            let hold = Hold {
                call,
                ..Hold::new(correlation, amount, now)
            };
            let refusal = match row.admit(scope.budget.cap(), hold.clone()) {
                Admit::Held => KernelError::IllegalTransition,
                Admit::Admitted(grown) => {
                    // The put takes one store version of the row, and each hold's settle takes one more.
                    let holds = u64::try_from(grown.holds.len()).ok();
                    let last = expect
                        .next()
                        .zip(holds)
                        .and_then(|(put, n)| put.checked_add(n));
                    if last.is_some_and(|v| v <= self.ports.record_store.max_version()) {
                        if !still_eligible()? {
                            return Ok(Plan::Retry);
                        }
                        let put = fenced.put(Record::Spend(grown), expect);
                        return Ok(Plan::Commit(put, Ok((scope_id, hold))));
                    }
                    KernelError::OutOfRange
                }
                Admit::OverCap => {
                    let alert = budget_alert(&scope, vs);
                    match alert.note(scope.scope, scope.compartment, now) {
                        None => KernelError::OutOfRange,
                        Some(note) if self.load::<Note>(&Key::Note(note.id))?.is_some() => DENIED,
                        Some(note) => {
                            if !still_eligible()? {
                                return Ok(Plan::Retry);
                            }
                            let text = alert.text().as_bytes();
                            match self.ports.blob_store.put(scope.compartment, text) {
                                Err(error) => unavailable(error),
                                Ok(_) => {
                                    let put = fenced.put(Record::Note(note), Expect::Absent);
                                    return Ok(Plan::Commit(put, Err(DENIED)));
                                }
                            }
                        }
                    }
                }
            };
            refuse(refusal)
        })?
    }

    fn reservation_scope(&self, lease: &Lease, held: (Task, u64)) -> Result<ScopeId, KernelError> {
        if held.0.state == TaskState::Cancelled {
            return Err(KernelError::TaskCancelled);
        }
        let (task, _) = self.fenced(lease, held)?;
        if task.state != TaskState::Running {
            return Err(KernelError::IllegalTransition);
        }
        Ok(task.scope)
    }

    /// If the spend row is missing, or `Spend::settle` finds no hold under `correlation`, `settle_spend` returns
    /// `Ok(())` and skips the commit.
    ///
    /// # Errors
    ///
    /// `settle_spend` returns `OutOfRange` when `Spend::settle` reports overflow.
    pub fn settle_spend(
        &self,
        scope: ScopeId,
        correlation: CorrelationId,
        charge: Cost,
    ) -> Result<(), KernelError> {
        self.settle_applied(scope, Settlement::Correlation(correlation), charge)
            .map(|_| ())
    }

    /// `settle_applied` returns `Ok(true)` when the spend update commits and `Ok(false)` when the spend row or
    /// matching hold is missing.
    pub(crate) fn settle_applied(
        &self,
        scope: ScopeId,
        target: Settlement<'_>,
        charge: Cost,
    ) -> Result<bool, KernelError> {
        self.attempt(|| {
            let settled = self.settled_row(scope, &target, charge)?;
            Ok(settled.map_or(Plan::Done(false), |put| Plan::Commit(put, true)))
        })
    }

    /// `settled_row` returns `Ok(None)` when the spend row or matching hold is missing. `settled_row` adds the
    /// lease's fence to the put for `Settlement::Dead` alone.
    pub(crate) fn settled_row(
        &self,
        scope: ScopeId,
        target: &Settlement<'_>,
        charge: Cost,
    ) -> Result<Option<Transaction>, KernelError> {
        let Some((row, version)) = self.load::<Spend>(&Key::Spend(scope))? else {
            return Ok(None);
        };
        let correlation = match target {
            Settlement::Correlation(id) => *id,
            Settlement::Reserved(hold, _) | Settlement::Dead(hold, _) => {
                let mut named = row
                    .holds
                    .iter()
                    .filter(|h| h.correlation == hold.correlation);
                if named.next() != Some(*hold)
                    || (matches!(target, Settlement::Dead(..)) && named.next().is_some())
                {
                    return Ok(None);
                }
                hold.correlation
            }
        };
        match row.settle(correlation, charge) {
            Settle::NoHold => Ok(None),
            Settle::Overflow => Err(KernelError::OutOfRange),
            Settle::Settled(next) => {
                let put = Transaction::new().put(Record::Spend(next), Expect::Version(version));
                Ok(Some(match target {
                    Settlement::Dead(_, lease) => put.fence(lease.task, lease.token),
                    Settlement::Reserved(_, over) => self.with_pause(scope, put, *over)?,
                    Settlement::Correlation(_) => put,
                }))
            }
        }
    }

    /// With `over`, `row` gains the pause of `scope` and its alert's note, whose text is the kind's with `over` behind it.
    /// A scope that is paused already keeps its time, and `row` gains a check of it. Where the blob store refuses the text,
    /// the pause has no note.
    pub(crate) fn with_pause(
        &self,
        scope: ScopeId,
        row: Transaction,
        over: Option<&str>,
    ) -> Result<Transaction, KernelError> {
        let Some(figures) = over else { return Ok(row) };
        let key = Key::Scope(scope);
        let (mut held, expected) = self.fetch::<Scope>(key.clone())?;
        let at = Expect::Version(expected);
        if held.paused_at.is_some() {
            return Ok(row.check(key, at));
        }
        let onset = self.now()?;
        held.paused_at = Some(onset);
        let alert = Alert::Pause {
            scope,
            onset,
            expected,
        };
        let (home, text) = (held.compartment, format!("{}\n{figures}", alert.text()));
        let paused = row.put(Record::Scope(held), at);
        let body = self.ports.blob_store.put(home, text.as_bytes()).ok();
        let note = alert.note(scope, home, onset).zip(body);
        let noted = |row: Transaction, (note, body)| {
            row.put(Record::Note(Note { body, ..note }), Expect::Absent)
        };
        Ok(note.into_iter().fold(paused, noted))
    }

    /// `run` is the run that starts under `lease`. A failed read or commit ends the pass, and each hold settled ahead
    /// of it stays settled. A hold for which `dead_charge` returns `NotFound(Key::Task(_))` or `WrongTask` stays
    /// reserved, and the pass goes on to the next hold. For the dead-hold settlement rules, see
    /// `docs/decisions/528-a-run-s-start-clears-the-holds-that-dead-runs-left.md`.
    pub(crate) fn clear_dead_holds(&self, lease: &Lease, run: RunId) -> Result<(), KernelError> {
        let (task, _) = self.running(lease)?;
        let Some((row, _)) = self.load::<Spend>(&Key::Spend(task.scope))? else {
            return Ok(());
        };
        for hold in row.holds {
            let judged = match self.dead_charge(task.scope, task.id, run, &hold) {
                Err(KernelError::NotFound(Key::Task(_)) | KernelError::WrongTask) => None,
                judged => judged?,
            };
            match judged {
                Some(Judged::Unended(request)) => {
                    self.settle_unended(task.scope, &hold, lease, &request)?;
                }
                Some(Judged::Charged(charge)) => {
                    self.settle_applied(task.scope, Settlement::Dead(&hold, lease), charge)?;
                }
                None => {}
            }
        }
        Ok(())
    }

    /// `settle_unended` commits the settlement of `hold` at `hold.amount` and the `ModelFault::Unknown` trace entry for
    /// `request` atomically. The entry's one input is `Key::TraceEntry(request.id)`. Where `settled_row` returns `None`,
    /// `settle_unended` returns `Ok(())` and skips the commit. See
    /// `docs/decisions/665-tod-status-prints-each-scope-s-spend-and-a-dead-call-s-charg.md`.
    fn settle_unended(
        &self,
        scope: ScopeId,
        hold: &Hold,
        lease: &Lease,
        request: &TraceEntry,
    ) -> Result<(), KernelError> {
        let dead = Settlement::Dead(hold, lease);
        self.attempt(|| {
            let Some(row) = self.settled_row(scope, &dead, hold.amount)? else {
                return Ok(Plan::Done(()));
            };
            let word = ModelFault::Unknown.as_str().as_bytes();
            let stored = self.ports.blob_store.put(request.compartment, word);
            let stored = stored.map_err(unavailable)?;
            let entry = TraceEntry {
                id: self.mint(TraceId::mint)?,
                kind: TraceLabel::Fault.kind(),
                payload_ref: PayloadRef::Stored(stored),
                cost: hold.amount,
                inputs: vec![Key::TraceEntry(request.id)],
                created_at: self.now()?,
                ..request.clone()
            };
            let put = row.put(Record::TraceEntry(entry), Expect::Absent);
            Ok(Plan::Commit(put, ()))
        })
    }

    /// `None` leaves the hold reserved. `Judged::Charged` holds the amount to settle.
    fn dead_charge(
        &self,
        scope: ScopeId,
        task: TaskId,
        starting: RunId,
        hold: &Hold,
    ) -> Result<Option<Judged>, KernelError> {
        let Some((run, position)) = hold.call.filter(|(run, _)| *run != starting) else {
            return Ok(None);
        };
        let age = self
            .now()?
            .as_millis()
            .saturating_sub(hold.reserved_at.as_millis());
        let at_bound = age >= CALL_BOUND_MS;
        let label = TraceLabel::Checkpoint;
        let checkpoint = Key::TraceEntry(run_entry_id(run, label, 0));
        let checkpoint = self.load::<TraceEntry>(&checkpoint)?;
        let Some((checkpoint, _)) = checkpoint
            .filter(|(entry, _)| entry.run == run && entry.kind.as_str() == label.as_str())
        else {
            return Ok(None);
        };
        let (owner, _) = self.fetch::<Task>(Key::Task(checkpoint.task))?;
        let ended = matches!(owner.state, TaskState::Done | TaskState::Cancelled);
        if owner.id != task && !(ended && at_bound) {
            return Ok(None);
        }
        let entry = |label| self.run_entry(run_entry_id(run, label, position), &owner, run, label);
        let Some(request) = entry(TraceLabel::Request)? else {
            return Ok(Some(Judged::Charged(Cost::from_billionths(0))));
        };
        for label in ENDS {
            if let Some(end) = entry(label)? {
                return Ok(Some(Judged::Charged(end.cost.min(hold.amount))));
            }
        }
        let placed = owner.scope == scope
            && request.scope == scope
            && request.compartment == owner.compartment;
        let unended = if placed {
            Judged::Unended(Box::new(request))
        } else {
            Judged::Charged(hold.amount)
        };
        Ok(at_bound.then_some(unended))
    }
}
