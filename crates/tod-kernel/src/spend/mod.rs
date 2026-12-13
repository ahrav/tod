//! `reserve_spend` holds an amount against a scope's cap for a request in flight, and `settle_spend` replaces
//! that hold by the request's charge.

use tod_core::ports::record_store::{Expect, Record, Transaction};
use tod_core::records::{
    Admit, Alert, CorrelationId, Cost, Hold, Key, Note, Scope, ScopeId, Settle, Spend, Task,
    TaskState,
};
use tod_core::verbs::Lease;

use crate::{DenialKind, Kernel, KernelError, Plan, unavailable};

const DENIED: KernelError = KernelError::Denied(DenialKind::Budget);

impl Kernel {
    /// An admitted hold commits under the lease's fence and a check of the scope row at the version the plan
    /// read, so a lowered cap or a stale lease refuses the commit. The first over-cap denial for a scope
    /// version records the budget alert's note; a later denial for that version commits nothing.
    ///
    /// # Errors
    ///
    /// `reserve_spend` checks for task cancellation before validating the lease, then requires
    /// `TaskState::Running` before looking up the scope. `reserve_spend` returns `IllegalTransition` if a hold
    /// already uses `correlation`, and `Denied(Budget)` above the cap.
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
            let (task, _) = self.fenced(lease, held)?;
            if task.state != TaskState::Running {
                return Err(KernelError::IllegalTransition);
            }
            let scope_key = Key::Scope(task.scope);
            let (scope, vs) = self.fetch::<Scope>(scope_key.clone())?;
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
                .check(scope_key, Expect::Version(vs));
            match row.admit(scope.budget.cap(), Hold::new(correlation, amount, now)) {
                Admit::Held => Err(KernelError::IllegalTransition),
                Admit::Admitted(grown) => {
                    let put = fenced.put(Record::Spend(grown), expect);
                    Ok(Plan::Commit(put, Ok(())))
                }
                Admit::OverCap => {
                    let alert = Alert::Budget {
                        scope: scope.id,
                        onset: scope.created_at,
                        version: vs,
                    };
                    let note = alert.note(scope.scope, scope.compartment, now);
                    let note = note.ok_or(KernelError::OutOfRange)?;
                    if self.load::<Note>(&Key::Note(note.id))?.is_some() {
                        return Ok(Plan::Done(Err(DENIED)));
                    }
                    let text = alert.text().as_bytes();
                    let blob = self.ports.blob_store.put(scope.compartment, text);
                    blob.map_err(unavailable)?;
                    let put = fenced.put(Record::Note(note), Expect::Absent);
                    Ok(Plan::Commit(put, Err(DENIED)))
                }
            }
        })?
    }

    /// `scope` identifies the scope read by the reservation. Settlement can remove the hold after a lease
    /// takeover.
    ///
    /// # Errors
    ///
    /// `settle_spend` returns `OutOfRange` if `settled` plus `charge` exceeds the maximum `Cost`.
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
