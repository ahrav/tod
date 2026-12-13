//! `reserve_spend` holds an amount against a scope's cap for a request in flight, and `settle_spend` replaces
//! that hold by the request's charge.

use tod_core::ports::record_store::{Expect, Record, Transaction};
use tod_core::records::{
    Admit, Alert, CompartmentId, CorrelationId, Cost, Hold, Key, Note, Scope, ScopeId, Settle,
    Spend,
};
use tod_core::verbs::Lease;

use crate::{DenialKind, Kernel, KernelError, Plan, unavailable};

const DENIED: KernelError = KernelError::Denied(DenialKind::Budget);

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
    pub fn reserve_spend(
        &self,
        lease: &Lease,
        correlation: CorrelationId,
        amount: Cost,
    ) -> Result<(), KernelError> {
        self.reserve_placed(lease, correlation, amount, None)
            .map(|_| ())
    }

    /// `reserve_spend`, with each plan's read of the task also checked against `placed`, the scope and the
    /// compartment the caller quoted from: a task found elsewhere is `Contended` before any write. It returns
    /// the scope whose spend row took the hold.
    pub(crate) fn reserve_placed(
        &self,
        lease: &Lease,
        correlation: CorrelationId,
        amount: Cost,
        placed: Option<(ScopeId, CompartmentId)>,
    ) -> Result<ScopeId, KernelError> {
        self.attempt(|| {
            let (task, _) = self.running(lease)?;
            if placed.is_some_and(|placed| placed != (task.scope, task.compartment)) {
                return Err(KernelError::Contended);
            }
            let scope_key = Key::Scope(task.scope);
            let (scope, vs) = self.fetch::<Scope>(scope_key.clone())?;
            if !scope.is_well_formed() {
                return Err(KernelError::Unavailable);
            }
            let stored = self.load::<Spend>(&Key::Spend(task.scope))?;
            let now = self.now()?;
            let (row, expect) = match stored {
                Some((row, version)) => (row, Expect::Version(version)),
                None => (
                    Spend::new(task.scope, scope.compartment, now),
                    Expect::Absent,
                ),
            };
            let fenced = Transaction::new()
                .fence(lease.task, lease.token)
                .check(scope_key.clone(), Expect::Version(vs));
            match row.admit(scope.budget.cap(), Hold::new(correlation, amount, now)) {
                Admit::Held => Err(KernelError::IllegalTransition),
                Admit::Admitted(grown) => {
                    let put = fenced.put(Record::Spend(grown), expect);
                    Ok(Plan::Commit(put, Ok(task.scope)))
                }
                Admit::OverCap => {
                    let alert = Alert::Budget {
                        scope: scope.id,
                        onset: scope.created_at,
                        version: vs,
                    };
                    let refusal = match alert.note(scope.scope, scope.compartment, now) {
                        None => KernelError::OutOfRange,
                        Some(note) if self.load::<Note>(&Key::Note(note.id))?.is_some() => DENIED,
                        Some(note) => {
                            let text = alert.text().as_bytes();
                            let blob = self.ports.blob_store.put(scope.compartment, text);
                            blob.map_err(unavailable)?;
                            let put = fenced.put(Record::Note(note), Expect::Absent);
                            return Ok(Plan::Commit(put, Err(DENIED)));
                        }
                    };
                    if self.unchanged(&[(scope_key, Some(vs))])? {
                        Err(refusal)
                    } else {
                        Ok(Plan::Retry)
                    }
                }
            }
        })?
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
        self.settle_applied(scope, correlation, charge).map(|_| ())
    }

    /// `settle_applied` returns `Ok(true)` when the spend update commits and `Ok(false)` when the spend row or
    /// matching hold is missing.
    pub(crate) fn settle_applied(
        &self,
        scope: ScopeId,
        correlation: CorrelationId,
        charge: Cost,
    ) -> Result<bool, KernelError> {
        self.attempt(|| {
            let Some((row, version)) = self.load::<Spend>(&Key::Spend(scope))? else {
                return Ok(Plan::Done(false));
            };
            match row.settle(correlation, charge) {
                Settle::NoHold => Ok(Plan::Done(false)),
                Settle::Overflow => Err(KernelError::OutOfRange),
                Settle::Settled(next) => {
                    let put = Transaction::new().put(Record::Spend(next), Expect::Version(version));
                    Ok(Plan::Commit(put, true))
                }
            }
        })
    }
}
