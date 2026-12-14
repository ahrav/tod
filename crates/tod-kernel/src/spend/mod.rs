//! `reserve_spend` holds an amount against a scope's cap for a request in flight, and `settle_spend` replaces
//! that hold by the request's charge.

use tod_core::ports::record_store::{Expect, Record, Transaction};
use tod_core::records::{
    Admit, Alert, CorrelationId, Cost, Hold, Key, Note, Scope, ScopeId, Settle, Spend, Task,
    TaskState,
};
use tod_core::verbs::Lease;

use crate::gate::is_canonical_store;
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
    ///
    /// An admitted request returns `OutOfRange` if its put would leave the spend row fewer store versions, up to
    /// `u64::MAX`, than its holds need to settle, one version for each hold.
    pub fn reserve_spend(
        &self,
        lease: &Lease,
        correlation: CorrelationId,
        amount: Cost,
    ) -> Result<(), KernelError> {
        self.attempt(|| {
            let held = self.fetch::<Task>(Key::Task(lease.task))?;
            if held.0.state == TaskState::Cancelled {
                return Err(KernelError::TaskCancelled);
            }
            let (task, vt) = self.fenced(lease, held)?;
            if task.state != TaskState::Running {
                return Err(KernelError::IllegalTransition);
            }
            let scope_key = Key::Scope(task.scope);
            let (scope, vs) = self.fetch::<Scope>(scope_key.clone())?;
            let placed = match task.scope {
                ScopeId::STORE => is_canonical_store(&scope),
                _ => scope.is_well_formed(),
            };
            if !placed {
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
            let read = [
                (Key::Task(lease.task), Some(vt)),
                (scope_key.clone(), Some(vs)),
            ];
            let refusal = match row.admit(scope.budget.cap(), Hold::new(correlation, amount, now)) {
                Admit::Held => KernelError::IllegalTransition,
                Admit::Admitted(grown) => {
                    // The put takes one store version of the row, and each hold's settle takes one more.
                    let holds = u64::try_from(grown.holds.len()).ok();
                    let last = expect
                        .next()
                        .zip(holds)
                        .and_then(|(put, n)| put.checked_add(n));
                    if last.is_some() {
                        let put = fenced.put(Record::Spend(grown), expect);
                        return Ok(Plan::Commit(put, Ok(())));
                    }
                    KernelError::OutOfRange
                }
                Admit::OverCap => {
                    let alert = Alert::Budget {
                        scope: scope.id,
                        onset: scope.created_at,
                        version: vs,
                    };
                    match alert.note(scope.scope, scope.compartment, now) {
                        None => KernelError::OutOfRange,
                        Some(note) if self.load::<Note>(&Key::Note(note.id))?.is_some() => DENIED,
                        Some(note) => {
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
            if self.unchanged(&read)? {
                Err(refusal)
            } else {
                Ok(Plan::Retry)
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
        self.attempt(|| {
            let Some((row, version)) = self.load::<Spend>(&Key::Spend(scope))? else {
                return Ok(Plan::Done(()));
            };
            match row.settle(correlation, charge) {
                Settle::NoHold => Ok(Plan::Done(())),
                Settle::Overflow => Err(KernelError::OutOfRange),
                Settle::Settled(next) => {
                    let put = Transaction::new().put(Record::Spend(next), Expect::Version(version));
                    Ok(Plan::Commit(put, ()))
                }
            }
        })
    }
}
