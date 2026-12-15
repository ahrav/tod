use tod_core::machines;
use tod_core::ports::record_store::{Expect, Record, Transaction};
use tod_core::records::{Key, Task, TaskId, TaskState, Timestamp};
use tod_core::verbs::{LEASE_TERM_MS, Lease};

use crate::{Kernel, KernelError, Plan, commit_error};

/// A task version mismatch causes the lease's commit to conflict.
pub(crate) fn guarded(lease: &Lease, version: u64) -> Transaction {
    Transaction::new()
        .check(Key::Task(lease.task), Expect::Version(version))
        .fence(lease.task, lease.token)
}

/// `lease_expiry` requires `now + LEASE_TERM_MS < u64::MAX`, so the store's clock can pass the expiry, and
/// returns `OutOfRange` on equality or overflow.
fn lease_expiry(now: Timestamp) -> Result<Timestamp, KernelError> {
    now.as_millis()
        .checked_add(LEASE_TERM_MS)
        .filter(|&at| at < u64::MAX)
        .map(Timestamp::from_millis)
        .ok_or(KernelError::OutOfRange)
}

impl Kernel {
    /// A lease is live while the store's clock stands at or before its expiry; another worker's claim is
    /// granted once the clock passes it. Each grant raises the fencing token. If the raised token would reach
    /// `u64::MAX`, `claim` returns `OutOfRange`.
    /// `claim` returns `NotLeased` when exactly one of `lease_holder` and `lease_expires_at` is set.
    pub fn claim(&self, task: TaskId) -> Result<Lease, KernelError> {
        self.attempt(|| {
            let (mut held, version) = self.fetch::<Task>(Key::Task(task))?;
            let state = machines::task(held.state, TaskState::Running, false)?;
            if !held.is_well_formed() {
                return Err(KernelError::NotLeased);
            }
            let now = self.now()?;
            let live = held.lease_expires_at.is_some_and(|expiry| now <= expiry);
            if live
                && held
                    .lease_holder
                    .is_some_and(|holder| holder != self.worker)
            {
                return Err(KernelError::LeaseHeld);
            }
            let token = held
                .fencing_token
                .successor()
                .filter(|token| token.get() < u64::MAX)
                .ok_or(KernelError::OutOfRange)?;
            let expires_at = lease_expiry(now)?;
            held.state = state;
            held.lease_holder = Some(self.worker);
            held.lease_expires_at = Some(expires_at);
            held.fencing_token = token;
            let put = Transaction::new().put(Record::Task(held), Expect::Version(version));
            Ok(Plan::Commit(put, Lease::new(task, token, expires_at)))
        })
    }

    /// A renewal keeps the token and the holder field. A current token can renew an expired lease. After
    /// `LeaseLost`, `renew` returns `TaskCancelled` if a fresh read finds the task in `TaskState::Cancelled`.
    pub fn renew(&self, lease: &Lease) -> Result<Lease, KernelError> {
        let renewed = self.attempt(|| {
            let (mut task, version) = self.running(lease)?;
            let expires_at = lease_expiry(self.now()?)?;
            task.lease_expires_at = Some(expires_at);
            let put = Transaction::new()
                .fence(lease.task, lease.token)
                .put(Record::Task(task), Expect::Version(version));
            Ok(Plan::Commit(
                put,
                Lease::new(lease.task, lease.token, expires_at),
            ))
        });
        match renewed {
            Err(KernelError::LeaseLost | KernelError::Contended) if self.cancelled(lease.task) => {
                Err(KernelError::TaskCancelled)
            }
            other => other,
        }
    }

    pub(crate) fn cancelled(&self, task: TaskId) -> bool {
        self.fetch::<Task>(Key::Task(task))
            .is_ok_and(|(task, _)| task.state == TaskState::Cancelled)
    }

    /// The lease check of `renew`, in its order: `NotFound` for an absent task, `TaskCancelled` for a cancelled
    /// task whatever the token, then `fenced`. It returns the task with the store version of its one fetch.
    pub(crate) fn lease_held(&self, lease: &Lease) -> Result<(Task, u64), KernelError> {
        let held = self.fetch::<Task>(Key::Task(lease.task))?;
        if held.0.state == TaskState::Cancelled {
            return Err(KernelError::TaskCancelled);
        }
        self.fenced(lease, held)
    }

    /// `lease_held`, then `IllegalTransition` for a task that is not `Running`.
    ///
    /// The lease read of `renew`, in its order: an absent task is `NotFound`, a cancelled one `TaskCancelled`,
    /// a stale token `LeaseLost`, a token no claim granted `NotLeased`, and a task that is not `Running`
    /// `IllegalTransition`. It returns the task with its store version.
    pub(crate) fn running(&self, lease: &Lease) -> Result<(Task, u64), KernelError> {
        let (task, version) = self.lease_held(lease)?;
        if task.state != TaskState::Running {
            return Err(KernelError::IllegalTransition);
        }
        Ok((task, version))
    }

    /// `leased` returns the task with the store version from the same fetch, once the lease's token holds.
    pub(crate) fn leased(&self, lease: &Lease) -> Result<(Task, u64), KernelError> {
        let held = self.fetch::<Task>(Key::Task(lease.task))?;
        self.fenced(lease, held)
    }

    pub(crate) fn fenced(
        &self,
        lease: &Lease,
        held: (Task, u64),
    ) -> Result<(Task, u64), KernelError> {
        if held.0.fencing_token == lease.token {
            let granted = (1..u64::MAX).contains(&lease.token.get());
            if !granted || held.0.lease_holder.is_none() || !held.0.is_well_formed() {
                return Err(KernelError::NotLeased);
            }
            return Ok(held);
        }
        let fence = Transaction::new()
            .fence(lease.task, lease.token)
            .check(Key::Task(lease.task), Expect::Version(held.1));
        match self.ports.record_store.commit(fence) {
            Err(error) => Err(commit_error(error)),
            Ok(()) => Err(KernelError::Contended),
        }
    }
}
