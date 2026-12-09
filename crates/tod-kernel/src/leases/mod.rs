use tod_core::machines;
use tod_core::ports::record_store::{Expect, Record, Transaction};
use tod_core::records::{Key, Task, TaskId, TaskState, Timestamp};
use tod_core::verbs::{LEASE_TERM_MS, Lease};

use crate::{Kernel, KernelError, Plan, commit_error};

impl Kernel {
    /// A lease is live while the store's clock stands at or before its expiry; another worker's claim is
    /// granted once the clock passes it. Each grant raises the fencing token.
    pub fn claim(&self, task: TaskId) -> Result<Lease, KernelError> {
        self.attempt(|| {
            let (mut held, version) = self.fetch::<Task>(Key::Task(task))?;
            let state = machines::task(held.state, TaskState::Running, false)
                .map_err(|_| KernelError::IllegalTransition)?;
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
                .ok_or(KernelError::OutOfRange)?;
            let expires_at = Timestamp::from_millis(now.as_millis().saturating_add(LEASE_TERM_MS));
            held.state = state;
            held.lease_holder = Some(self.worker);
            held.lease_expires_at = Some(expires_at);
            held.fencing_token = token;
            let put = Transaction::new().put(Record::Task(held), Expect::Version(version));
            Ok(Plan::Commit(put, Lease::new(task, token, expires_at)))
        })
    }

    /// The leased task with its store version, for a verb whose commit carries the lease's fence.
    pub(crate) fn leased(&self, lease: &Lease) -> Result<(Task, u64), KernelError> {
        let held = self.fetch::<Task>(Key::Task(lease.task))?;
        self.fenced(lease, held)
    }

    /// Passes `held` on while its stored token is the lease's. Otherwise the store's fence judges the lease, so
    /// `LeaseLost` comes from its `Fenced` result.
    pub(crate) fn fenced(
        &self,
        lease: &Lease,
        held: (Task, u64),
    ) -> Result<(Task, u64), KernelError> {
        if held.0.fencing_token == lease.token {
            return Ok(held);
        }
        let fence = Transaction::new().fence(lease.task, lease.token);
        match self.ports.record_store.commit(fence) {
            Err(error) => Err(commit_error(error)),
            Ok(()) => Err(KernelError::Contended),
        }
    }
}
