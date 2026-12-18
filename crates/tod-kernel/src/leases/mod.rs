use tod_core::machines;
use tod_core::ports::record_store::{Expect, Record, Transaction};
use tod_core::records::{
    Alert, FencingToken, Key, Note, ScopeId, Task, TaskId, TaskState, Timestamp,
};
use tod_core::verbs::{LEASE_TERM_MS, Lease, RESTART_BOUND, rest_ms};

use crate::gate::expect_of;
use crate::{Kernel, KernelError, Plan, commit_error, unavailable};

/// A task version mismatch causes the lease's commit to conflict.
pub(crate) fn guarded(lease: &Lease, version: u64) -> Transaction {
    Transaction::new()
        .check(Key::Task(lease.task), Expect::Version(version))
        .fence(lease.task, lease.token)
}

/// `restart_alert` uses the token from the grant that brought `grants_since_step` to `RESTART_BOUND`. For a stand
/// at the bound, `claim` writes a single alert and `status` lists that same alert.
pub(crate) fn restart_alert(task: &Task) -> Alert {
    let excess = task.grants_since_step.saturating_sub(RESTART_BOUND);
    let token = task.fencing_token.get().checked_sub(u64::from(excess));
    Alert::RestartBound {
        task: task.id,
        onset: task.created_at,
        token: token
            .and_then(FencingToken::new)
            .unwrap_or(FencingToken::INITIAL),
    }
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

/// A task with `grants_since_step >= RESTART_BOUND` rests through the deadline
/// `lease_expires_at + rest_ms(grants_since_step)`. If `lease_expires_at` is `None` or the sum exceeds `u64::MAX`,
/// the task rests for every `now`.
fn resting(task: &Task, now: Timestamp) -> bool {
    let end = task.lease_expires_at.and_then(|expiry| {
        expiry
            .as_millis()
            .checked_add(rest_ms(task.grants_since_step))
    });
    task.grants_since_step >= RESTART_BOUND && end.is_none_or(|end| now.as_millis() <= end)
}

impl Kernel {
    /// `claim` returns `LeaseHeld` while another worker's lease is live by the store's clock, up to and at its
    /// expiry. Each grant raises the fencing token. If the raised token would reach `u64::MAX`, `claim` returns
    /// `OutOfRange`. `claim` returns `NotLeased` when exactly one of `lease_holder` and `lease_expires_at` is set.
    ///
    /// `claim` answers the first of these that holds: a failed read of the store's scope row, or a row out of the
    /// store's shape, `Unavailable`; a pause time on that row, `Paused`; an absent task, `NotFound`; a done or
    /// cancelled task, `IllegalTransition`; half a lease, `NotLeased`; a failed clock read, `Unavailable`; another
    /// worker's live lease, `LeaseHeld`; a `grants_since_step` at or above `RESTART_BOUND`, `RestartBound`; then
    /// the two `OutOfRange` checks of the token and the expiry. A grant stores the count plus one. Past a lease's
    /// expiry each of these answers still applies, so the expiry ends `LeaseHeld` alone.
    ///
    /// A stand is one task at one fencing token whose count is at or above `RESTART_BOUND`. A note's commit that answers
    /// `Unavailable` can have applied, and a later refusal of the stand then finds the note. A refusal that finds
    /// the stand's note answers from its reads and commits nothing, so a step, a renewal or a pause that commits
    /// between its read of the task and its read of the note leaves that answer `RestartBound`, and the next claim
    /// answers by the row that commit wrote.
    ///
    /// Each commit of `claim`, a grant's and a note's, checks the store's row at the version read, or as absent,
    /// so a pause that commits inside the call fails the commit and the next attempt answers `Paused`; a call
    /// whose last attempt fails so answers `Contended`. A row that changed and holds no pause commits on the next
    /// attempt. `renew` and `commit_step` read no pause.
    pub fn claim(&self, task: TaskId) -> Result<Lease, KernelError> {
        self.attempt(|| {
            let store = self.load_store_scope()?;
            if store
                .as_ref()
                .is_some_and(|(scope, _)| scope.paused_at.is_some())
            {
                return Err(KernelError::Paused);
            }
            let unpaused = Transaction::new().check(
                Key::Scope(ScopeId::STORE),
                expect_of(store.map(|row| row.1)),
            );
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
            if resting(&held, now) {
                return self.refuse_at_restart_bound(unpaused, &held, version, now);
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
            held.grants_since_step = held.grants_since_step.saturating_add(1);
            let put = unpaused.put(Record::Task(held), Expect::Version(version));
            Ok(Plan::Commit(put, Ok(Lease::new(task, token, expires_at))))
        })?
    }

    /// The refusal of `held` at the bound, whose commit starts from `unpaused`, the check of the store's row.
    /// For a stand (one task at one fencing token), a refusal that finds the note absent puts the restart alert's
    /// text into the task's compartment and commits the alert's note, expected absent, under a check of the
    /// task's version, so a step that commits inside the call conflicts the note's commit and the next attempt
    /// reads the count the step set. Finding an existing note ends the refusal before commit. A failed blob put
    /// or note lookup is
    /// `Unavailable`, and an id past the id range `OutOfRange`.
    fn refuse_at_restart_bound(
        &self,
        unpaused: Transaction,
        held: &Task,
        version: u64,
        now: Timestamp,
    ) -> Result<Plan<Result<Lease, KernelError>>, KernelError> {
        let alert = restart_alert(held);
        let note = alert
            .note(held.scope, held.compartment, now)
            .ok_or(KernelError::OutOfRange)?;
        if self.load::<Note>(&Key::Note(note.id))?.is_some() {
            return Err(KernelError::RestartBound);
        }
        let text = alert.text().as_bytes();
        self.ports
            .blob_store
            .put(held.compartment, text)
            .map_err(unavailable)?;
        let put = unpaused
            .check(Key::Task(held.id), Expect::Version(version))
            .put(Record::Note(note), Expect::Absent);
        Ok(Plan::Commit(put, Err(KernelError::RestartBound)))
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
