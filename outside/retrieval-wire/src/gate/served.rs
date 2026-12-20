use tod_core::ports::record_store::{
    CommitError, Expect, IndexEntry, PageLimit, Record, RecordStore, Transaction,
};
use tod_core::records::{ClaimState, Key as RowKey, TaskId};
use tod_kernel::{DenialKind, KernelError};

use super::counted::Phase;
use super::kernel::{Backed, PASSES, World, claim_id, text_of};
use super::{Held, Served, State};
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

    pub fn expose(&self, principal: &'static str) {
        self.during(Phase::Expose, || {
            let world = self.world();
            let Some(lease) = world.leases.get(principal) else {
                return;
            };
            let key = RowKey::Task(lease.task);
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
                    Err(CommitError::Fenced(_)) => KernelError::LeaseLost,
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
