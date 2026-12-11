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

/// `expiry` requires `now + LEASE_TERM_MS < u64::MAX`, so the store's clock can pass the expiry, and returns
/// `OutOfRange` on equality or overflow.
fn expiry(now: Timestamp) -> Result<Timestamp, KernelError> {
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
    pub fn claim(&self, task: TaskId) -> Result<Lease, KernelError> {
        self.attempt(|| {
            let (mut held, version) = self.fetch::<Task>(Key::Task(task))?;
            let state = machines::task(held.state, TaskState::Running, false)?;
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
                .filter(|token| token.successor().is_some())
                .ok_or(KernelError::OutOfRange)?;
            let expires_at = expiry(now)?;
            held.state = state;
            held.lease_holder = Some(self.worker);
            held.lease_expires_at = Some(expires_at);
            held.fencing_token = token;
            let put = Transaction::new().put(Record::Task(held), Expect::Version(version));
            Ok(Plan::Commit(put, Lease::new(task, token, expires_at)))
        })
    }

    /// `renew` sets expiry to the store time at renewal plus `LEASE_TERM_MS`.
    pub fn renew(&self, lease: &Lease) -> Result<Lease, KernelError> {
        self.attempt(|| {
            let held = self.fetch::<Task>(Key::Task(lease.task))?;
            if held.0.state == TaskState::Cancelled {
                return Err(KernelError::TaskCancelled);
            }
            let (mut task, version) = self.fenced(lease, held)?;
            if task.state != TaskState::Running {
                return Err(KernelError::IllegalTransition);
            }
            let expires_at = expiry(self.now()?)?;
            task.lease_expires_at = Some(expires_at);
            let put = Transaction::new()
                .fence(lease.task, lease.token)
                .put(Record::Task(task), Expect::Version(version));
            Ok(Plan::Commit(
                put,
                Lease::new(lease.task, lease.token, expires_at),
            ))
        })
    }

    /// `leased` returns the task with the store version from the same fetch, once the lease's token holds.
    pub(crate) fn leased(&self, lease: &Lease) -> Result<(Task, u64), KernelError> {
        let held = self.fetch::<Task>(Key::Task(lease.task))?;
        self.fenced(lease, held)
    }

    /// Passes `held` on while its stored token is the lease's and a claim set its holder and expiry, and
    /// refuses a task with no holder, or with one lease field set alone, with `NotLeased`. Otherwise the
    /// store's fence judges the lease, so `LeaseLost` comes from its `Fenced` result.
    pub(crate) fn fenced(
        &self,
        lease: &Lease,
        held: (Task, u64),
    ) -> Result<(Task, u64), KernelError> {
        if held.0.fencing_token == lease.token {
            if held.0.lease_holder.is_none() || !held.0.is_well_formed() {
                return Err(KernelError::NotLeased);
            }
            return Ok(held);
        }
        let fence = Transaction::new().fence(lease.task, lease.token);
        match self.ports.record_store.commit(fence) {
            Err(error) => Err(commit_error(error)),
            Ok(()) => Err(KernelError::Contended),
        }
    }
}
