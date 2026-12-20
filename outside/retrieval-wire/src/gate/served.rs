use tod_core::ports::record_store::{
    CommitError, Expect, IndexEntry, PageLimit, Record, RecordStore, Transaction,
};
use tod_core::records::{ClaimState, Key as RowKey, TaskId, TaskState};
use tod_core::verbs::LEASE_TERM_MS;
use tod_kernel::{DenialKind, Kernel, KernelError};

use super::counted::Phase;
use super::kernel::{Backed, PASSES, World, claim_id, text_of};
use super::{Change, Held, Served, State};
use crate::wire::Key;

const DENIED: KernelError = KernelError::Denied(DenialKind::Read);

fn key_of(held: &Held, row: &Record) -> Option<Key> {
    let Record::Claim(claim) = row else {
        return None;
    };
    let named = |key: &Key| claim_id(*key) == claim.id;
    held.claims.keys().copied().find(named)
}

fn state_of(state: ClaimState) -> State {
    match state {
        ClaimState::Verified => State::Verified,
        ClaimState::Claimed | ClaimState::Disputed => State::Disputed,
    }
}

impl Backed {
    pub fn walk(&self, held: &Held) -> Vec<Key> {
        let world = self.world();
        let entry = IndexEntry::ResultOf(world.subject);
        let (mut keys, mut after) = (Vec::new(), None::<RowKey>);
        loop {
            let page = world
                .store
                .records_with(&entry, after.as_ref(), PageLimit::MAX);
            let Ok(page) = page else {
                self.fail::<()>(KernelError::Unavailable);
                return keys;
            };
            keys.extend(page.iter().filter_map(|row| key_of(held, row.record())));
            after = page.last().map(|row| row.record().key());
            if page.len() < PageLimit::MAX.get() {
                return keys;
            }
        }
    }

    pub fn read(&self, principal: &'static str, key: Key, loose: bool) -> Option<Served> {
        let world = self.world();
        let task = *world.tasks.get(principal)?;
        let row = RowKey::Claim(claim_id(key));
        for _ in 0..PASSES {
            self.count_read();
            let claim = match world.kernel.read(task, &row) {
                Ok(Record::Claim(claim)) => claim,
                Ok(_) => return self.fail(KernelError::Unavailable),
                Err(DENIED) => return None,
                Err(error) => return self.fail(error),
            };
            let stored = match world.store.get(&row) {
                Ok(stored) => stored,
                Err(_) => return self.fail(KernelError::Unavailable),
            };
            let served = Record::Claim(claim.clone());
            let Some(stored) = stored.filter(|held| loose || *held.record() == served) else {
                continue;
            };
            return Some(Served {
                statement: claim.statement.as_str().to_owned(),
                version: stored.version(),
                state: state_of(claim.state),
            });
        }
        self.fail(KernelError::Contended)
    }

    pub fn standing(&self, principal: &'static str) -> (&'static str, bool) {
        self.during(Phase::Check, || {
            let world = self.world();
            let Some(task) = world.tasks.get(principal).copied() else {
                return ("", false);
            };
            self.count_read();
            match world.kernel.read(task, &RowKey::Task(task)) {
                Ok(Record::Task(row)) => (world.name_of(row.scope), true),
                Err(DENIED) => (self.named(&world, task), false),
                Ok(_) => (self.fail(KernelError::Unavailable).unwrap_or(""), false),
                Err(error) => (self.fail(error).unwrap_or(""), false),
            }
        })
    }

    fn named(&self, world: &World, task: TaskId) -> &'static str {
        match world.store.get(&RowKey::Task(task)) {
            Ok(Some(row)) => match row.record() {
                Record::Task(row) => world.name_of(row.scope),
                _ => "",
            },
            Ok(None) => "",
            Err(_) => self.fail(KernelError::Unavailable).unwrap_or(""),
        }
    }

    /// When `fresh` is true, `expose` rereads the task row once on `CommitError::Fenced` and reports `TaskCancelled` if the row shows `TaskState::Cancelled`; otherwise it reports `LeaseLost`.
    pub fn expose(&self, principal: &'static str, fresh: bool) {
        self.during(Phase::Expose, || {
            let world = self.world();
            let Some(lease) = world.leases.get(principal) else {
                return;
            };
            let key = RowKey::Task(lease.task);
            let lost = || {
                if !fresh {
                    return KernelError::LeaseLost;
                }
                let cancelled = |row: &Record| match row {
                    Record::Task(task) => task.state == TaskState::Cancelled,
                    _ => false,
                };
                let row = world.store.get(&key).ok().flatten();
                match row.is_some_and(|row| cancelled(row.record())) {
                    true => KernelError::TaskCancelled,
                    false => KernelError::LeaseLost,
                }
            };
            for _ in 0..PASSES {
                let row = match world.store.get(&key) {
                    Ok(Some(row)) => row,
                    Ok(None) => return self.fail(KernelError::NotFound(key)).unwrap_or(()),
                    Err(_) => return self.fail(KernelError::Unavailable).unwrap_or(()),
                };
                let version = row.version();
                let Record::Task(mut task) = row.into_record() else {
                    return self.fail(KernelError::Unavailable).unwrap_or(());
                };
                if task.exposed {
                    return;
                }
                task.exposed = true;
                let put = Transaction::new()
                    .fence(lease.task, lease.token)
                    .put(Record::Task(task), Expect::Version(version));
                let error = match world.store.commit(put) {
                    Ok(()) => return,
                    Err(CommitError::Conflict(_)) => continue,
                    Err(CommitError::Fenced(_)) => lost(),
                    Err(CommitError::Invalid) => KernelError::TooLarge,
                    Err(_) => KernelError::Unavailable,
                };
                return self.fail(error).unwrap_or(());
            }
            self.fail(KernelError::Contended).unwrap_or(())
        })
    }

    pub fn unlike(&self, held: &Held) -> u64 {
        let world = self.world();
        let mut unlike = 0;
        for (key, claim) in &held.claims {
            let stored = world.observer.get(&RowKey::Claim(claim_id(*key)));
            let same = stored.ok().flatten().is_some_and(|row| match row.record() {
                Record::Claim(stored) => {
                    stored.statement.as_str() == text_of(*key, &claim.statement)
                        && row.version() == claim.version
                        && state_of(stored.state) == claim.state
                }
                _ => false,
            });
            unlike += u64::from(!same);
            for (principal, scope) in &world.scopes {
                let stored = world.observer.get(&RowKey::Scope(*scope));
                let reads = match stored.ok().flatten().map(|row| row.into_record()) {
                    Some(Record::Scope(scope)) => scope.authority.can_read(world.room(held, *key)),
                    _ => false,
                };
                unlike += u64::from(reads != claim.readers.contains(principal));
            }
        }
        unlike
    }
}

fn fence_error(error: CommitError) -> KernelError {
    match error {
        CommitError::Fenced(_) => KernelError::LeaseLost,
        CommitError::Conflict(_) => KernelError::Contended,
        CommitError::Invalid => KernelError::TooLarge,
        _ => KernelError::Unavailable,
    }
}

impl Backed {
    /// `leased` reads the task row through the store port and answers `false` with the error that the kernel's `renew` gives for that row: `NotFound`, `TaskCancelled`, `LeaseLost` behind a refused fence, `NotLeased`, `IllegalTransition`.
    pub fn leased(&self, principal: &'static str) -> bool {
        self.during(Phase::Lease, || {
            let world = self.world();
            let Some(lease) = world.leases.get(principal) else {
                return true;
            };
            let key = RowKey::Task(lease.task);
            let row = match world.store.get(&key) {
                Ok(Some(row)) => row,
                Ok(None) => return self.fail(KernelError::NotFound(key)).unwrap_or(false),
                Err(_) => return self.fail(KernelError::Unavailable).unwrap_or(false),
            };
            let version = row.version();
            let Record::Task(task) = row.into_record() else {
                return self.fail(KernelError::Unavailable).unwrap_or(false);
            };
            if task.state == TaskState::Cancelled {
                return self.fail(KernelError::TaskCancelled).unwrap_or(false);
            }
            if task.fencing_token != lease.token {
                let fence = Transaction::new()
                    .fence(lease.task, lease.token)
                    .check(key, Expect::Version(version));
                let error = match world.store.commit(fence) {
                    Err(error) => fence_error(error),
                    Ok(()) => KernelError::Contended,
                };
                return self.fail(error).unwrap_or(false);
            }
            let granted = (1..u64::MAX).contains(&lease.token.get());
            if !granted || task.lease_holder.is_none() || !task.is_well_formed() {
                return self.fail(KernelError::NotLeased).unwrap_or(false);
            }
            if task.state != TaskState::Running {
                return self.fail(KernelError::IllegalTransition).unwrap_or(false);
            }
            true
        })
    }

    /// `act` runs a lease change through a kernel handle of its own on the same store and answers whether the kernel applied it.
    pub fn act(&self, principal: &'static str, change: Change) -> bool {
        let world = self.world();
        let Some(lease) = world.leases.get(principal) else {
            return false;
        };
        match change {
            Change::Renew => {
                let holder = Kernel::new(world.shelf.ports(), world.kernel_worker());
                holder.renew(lease).is_ok()
            }
            Change::Take => {
                world.shelf.advance(LEASE_TERM_MS + 1);
                let peer = Kernel::new(world.shelf.ports(), world.peer_worker());
                peer.claim(lease.task).is_ok()
            }
            Change::Cancel => {
                let host = Kernel::new(world.shelf.ports(), world.peer_worker());
                host.cancel_task(lease.task).is_ok()
            }
            _ => true,
        }
    }
}
