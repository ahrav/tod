//! `World` claims one task per principal and gives the kernel and observer separate handles to the same record store.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tod_core::ports::record_store::{Expect, Record, RecordStore, TRANSACTION_BOUND, Transaction};
use tod_core::records::{
    Authority, Budget, Claim, ClaimId, ClaimState, CompartmentId, Cost as Spent, DestinationId,
    FencingToken, Key as RowKey, RunId, Scope, ScopeId, Serves, Statement, SubjectId, Task, TaskId,
    Timestamp, WorkerId,
};
use tod_core::verbs::Lease;
use tod_kernel::{Kernel, KernelError};

use super::counted::{Cost, Counted, Phase};
use super::shelf::{Shelf, Store};
use super::{Held, State};
use crate::wire::Key;

pub const PASSES: usize = 8;
pub const LEASES: &str = "leases.tsv";
pub const START: u64 = 1_000_000;

pub fn at() -> Timestamp {
    Timestamp::from_millis(START)
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn draw_of(key: Key) -> u128 {
    let mut bytes = [0_u8; 16];
    for (at, byte) in key.0.bytes().take(10).enumerate() {
        bytes[6 + at] = byte;
    }
    u128::from_be_bytes(bytes)
}

fn scope_at(draw: u128) -> ScopeId {
    ScopeId::mint(at(), draw).expect("the start lies inside the id range")
}

pub fn tracker() -> DestinationId {
    DestinationId::new("tracker").expect("a destination name inside its bound")
}

pub fn claim_id(key: Key) -> ClaimId {
    ClaimId::mint(at(), draw_of(key)).expect("the start lies inside the id range")
}

pub fn text_of(key: Key, statement: &str) -> String {
    match statement.is_empty() {
        true => format!("claim {}", key.0),
        false => statement.to_owned(),
    }
}

pub struct World {
    pub store: Arc<Counted>,
    pub observer: Arc<dyn RecordStore>,
    pub kernel: Kernel,
    pub subject: SubjectId,
    pub scopes: BTreeMap<&'static str, ScopeId>,
    pub tasks: BTreeMap<&'static str, TaskId>,
    pub leases: BTreeMap<&'static str, Lease>,
    pub shelf: Shelf,
}

impl World {
    fn build(
        held: &Held,
        principals: &[&'static str],
        cost: Arc<Mutex<Cost>>,
        on: &Store,
    ) -> World {
        let mut shelf = Shelf::of(on, at());
        let observer = shelf.handle();
        let store = Arc::new(Counted::over(shelf.open(), cost));
        let ports = shelf.ports_over(store.clone());
        let worker = WorkerId::mint(at(), 0x300).expect("the start lies inside the id range");
        let mut world = World {
            store,
            observer,
            kernel: Kernel::new(ports, worker),
            subject: SubjectId::mint(at(), 0x400).expect("the start lies inside the id range"),
            scopes: BTreeMap::new(),
            tasks: BTreeMap::new(),
            leases: BTreeMap::new(),
            shelf,
        };
        for (n, principal) in principals.iter().enumerate() {
            let scope = scope_at(0x100 + n as u128);
            let task = TaskId::mint(at(), 0x200 + n as u128);
            world.scopes.insert(principal, scope);
            world
                .tasks
                .insert(principal, task.expect("the start lies inside the id range"));
        }
        world.follow(held);
        let kept = world.shelf.dir().filter(|_| on.is_kept());
        let kept = kept.map(|dir| dir.join(LEASES));
        if let Some(file) = kept.as_ref().filter(|_| world.shelf.adopted()) {
            world.leases = world.kept_leases(file);
            return world;
        }
        for (principal, task) in world.tasks.clone() {
            let (scope, home) = (world.scopes[principal], world.home(principal));
            let mut row = Task::new(task, Serves::Goal, scope, home, at());
            (row.exposed, row.read_private) = (held.exposed, held.read_private);
            world.put(Record::Task(row));
            let lease = world.kernel.claim(task).expect("a new task is claimable");
            world.leases.insert(principal, lease);
        }
        if let Some(file) = kept {
            let line = |(principal, lease): (&&str, &Lease)| {
                let (token, expiry) = (lease.token.get(), lease.expires_at.as_millis());
                format!("{principal}\t{token}\t{expiry}\n")
            };
            let lines: String = world.leases.iter().map(line).collect();
            std::fs::write(file, lines).expect("the kept directory takes the leases' file");
        }
        world
    }

    /// `kept_leases` reads one line for each principal: its name, the lease's token and its expiry in milliseconds.
    fn kept_leases(&self, file: &std::path::Path) -> BTreeMap<&'static str, Lease> {
        let text =
            std::fs::read_to_string(file).expect("the kept directory holds the leases' file");
        let mut leases = BTreeMap::new();
        for line in text.lines() {
            let mut cells = line.split('\t');
            let name = cells.next().unwrap_or_default();
            let mut number = || cells.next().and_then(|cell| cell.parse::<u64>().ok());
            let (token, expiry) = (number(), number());
            let token = token.and_then(FencingToken::new);
            let named = self.tasks.iter().find(|(principal, _)| **principal == name);
            if let (Some((principal, task)), Some(token), Some(expiry)) = (named, token, expiry) {
                let lease = Lease::new(*task, token, Timestamp::from_millis(expiry));
                leases.insert(*principal, lease);
            }
        }
        leases
    }

    pub fn peer_worker(&self) -> WorkerId {
        WorkerId::mint(at(), 0x301).expect("the start lies inside the id range")
    }

    pub fn kernel_worker(&self) -> WorkerId {
        WorkerId::mint(at(), 0x300).expect("the start lies inside the id range")
    }

    pub fn home(&self, principal: &str) -> CompartmentId {
        CompartmentId::of(self.scopes[principal])
    }

    pub fn room(&self, held: &Held, key: Key) -> CompartmentId {
        match held.homes.get(&key) {
            Some(owner) => self.home(owner),
            None => CompartmentId::of(scope_at(draw_of(key))),
        }
    }

    pub(super) fn name_of(&self, scope: ScopeId) -> &'static str {
        let named = self.scopes.iter().find(|(_, held)| **held == scope);
        named.map_or("", |(principal, _)| principal)
    }

    pub fn put(&self, record: Record) {
        let held = self.observer.get(&record.key()).expect("the store reads");
        if held.as_ref().map(|row| row.record()) == Some(&record) {
            return;
        }
        let expect = held.map_or(Expect::Absent, |row| Expect::Version(row.version()));
        let put = Transaction::new().put(record, expect);
        assert_eq!(
            self.observer.commit(put),
            Ok(()),
            "the observer's put applies"
        );
    }

    fn authority(&self, held: &Held, principal: &'static str) -> Authority {
        let narrowed = held.narrowed && held.acting == Some(principal);
        let granted = Authority::empty().with_publish(tracker());
        let mut authority = match narrowed {
            true => granted,
            false => granted.with_read(self.home(principal)),
        };
        for (key, claim) in &held.claims {
            if claim.readers.contains(principal) {
                authority = authority.with_read(self.room(held, *key));
            }
        }
        authority
    }

    fn claim(&self, held: &Held, key: Key) -> Claim {
        let claim = &held.claims[&key];
        let owner = held.homes.get(&key);
        let scope = owner.map_or(scope_at(draw_of(key)), |owner| self.scopes[owner]);
        let statement = Statement::new(&text_of(key, &claim.statement));
        let origin = RunId::mint(at(), 0x500).expect("the start lies inside the id range");
        let mut row = Claim::new(
            claim_id(key),
            self.subject,
            statement.expect("a statement inside its bound"),
            origin,
            held.flagged.contains(&key),
            scope,
            self.room(held, key),
            at(),
        );
        row.state = match claim.state {
            State::Verified => ClaimState::Verified,
            State::Disputed => ClaimState::Disputed,
        };
        row
    }

    /// `follow` preserves the contents of an adopted store.
    pub fn follow(&self, held: &Held) {
        if self.shelf.adopted() {
            return;
        }
        for (n, (principal, scope)) in self.scopes.iter().enumerate() {
            let above = scope_at(0x180 + n as u128);
            let budget = Budget::capped_at(Spent::from_billionths(1));
            let stored = self.observer.get(&RowKey::Scope(*scope));
            let mut row = match stored
                .expect("the store reads")
                .map(|row| row.into_record())
            {
                Some(Record::Scope(mut row)) => {
                    row.authority = self.authority(held, principal);
                    row
                }
                _ => {
                    let authority = self.authority(held, principal);
                    Scope::new(*scope, authority, budget, self.home(principal), at())
                }
            };
            row.parent = held.deep.then_some(above);
            if held.deep {
                let authority = row.authority.clone();
                let root = Scope::new(above, authority, budget, CompartmentId::of(above), at());
                self.put(Record::Scope(root));
            }
            self.put(Record::Scope(row));
        }
        for key in held.claims.keys() {
            self.put(Record::Claim(self.claim(held, *key)));
        }
        let moved = held.acting.zip(held.moved);
        let Some((acting, to)) = moved.filter(|(_, to)| self.scopes.contains_key(to)) else {
            return;
        };
        let stored = self.observer.get(&RowKey::Task(self.tasks[acting]));
        let stored = stored.expect("the store reads");
        if let Some(Record::Task(mut row)) = stored.map(|row| row.into_record()) {
            row.scope = self.scopes[to];
            self.put(Record::Task(row));
        }
    }

    pub fn task_row(&self, principal: &str) -> (Task, u64) {
        let row = self.observer.get(&RowKey::Task(self.tasks[principal]));
        let row = row.expect("the store reads").expect("the task stands");
        let version = row.version();
        match row.into_record() {
            Record::Task(task) => (task, version),
            other => panic!("a task key holds {other:?}"),
        }
    }
}

pub struct Backed {
    principals: Vec<&'static str>,
    on: Store,
    cost: Arc<Mutex<Cost>>,
    world: Mutex<World>,
    fault: Mutex<Option<KernelError>>,
}

impl Backed {
    pub fn of(held: &Held, principals: &[&'static str], on: &Store) -> Self {
        let cost = Arc::new(Mutex::new(Cost::default()));
        Backed {
            principals: principals.to_vec(),
            on: on.clone(),
            world: Mutex::new(World::build(held, principals, cost.clone(), on)),
            cost,
            fault: Mutex::new(None),
        }
    }

    pub fn on(&self) -> &Store {
        &self.on
    }

    pub fn world(&self) -> MutexGuard<'_, World> {
        locked(&self.world)
    }

    pub fn rebuild(&self, held: &Held) {
        let world = World::build(held, &self.principals, self.cost.clone(), &self.on);
        *self.world() = world;
        *locked(&self.fault) = None;
    }

    pub fn cost(&self) -> Cost {
        *locked(&self.cost)
    }

    pub fn enter(&self, phase: Phase) {
        locked(&self.cost).phase = phase;
    }

    pub(super) fn during<T>(&self, phase: Phase, act: impl FnOnce() -> T) -> T {
        let earlier = std::mem::replace(&mut locked(&self.cost).phase, phase);
        let done = act();
        locked(&self.cost).phase = earlier;
        done
    }

    pub(super) fn count_read(&self) {
        locked(&self.cost).at().gate_reads += 1;
    }

    pub fn failed(&self) -> Option<KernelError> {
        locked(&self.fault).clone()
    }

    pub fn clear(&self) {
        *locked(&self.fault) = None;
    }

    pub(super) fn fail<T>(&self, error: KernelError) -> Option<T> {
        locked(&self.fault).get_or_insert(error);
        None
    }
}

impl World {
    /// `fill` puts `count` claims of other subjects, eight to a subject, whose ids spread between the ids of the keys `c00` to `c61`.
    pub fn fill(&self, count: usize) {
        let origin = RunId::mint(at(), 0x500).expect("the start lies inside the id range");
        let mut rows = Vec::with_capacity(TRANSACTION_BOUND);
        for n in 0..count {
            let slot = (n % 62) as u128;
            let digits =
                ((u128::from(b'0') + slot / 10) << 64) | ((u128::from(b'0') + slot % 10) << 56);
            let tail = (n as u128 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15) & ((1 << 56) - 1);
            let draw = (u128::from(b'c') << 72) | digits | tail | 1;
            let subject = SubjectId::mint(at(), 0x1000 + (n / 8) as u128);
            let scope = scope_at(0x1_0000 + (n % 97) as u128);
            let text = format!(
                "filler claim {n}: the figure of subject {} moved by {} points in the period",
                n / 8,
                n % 13
            );
            let row = Claim::new(
                ClaimId::mint(at(), draw).expect("the start lies inside the id range"),
                subject.expect("the start lies inside the id range"),
                Statement::new(&text).expect("a statement inside its bound"),
                origin,
                false,
                scope,
                CompartmentId::of(scope),
                at(),
            );
            rows.push(Record::Claim(row));
            if rows.len() == TRANSACTION_BOUND || n + 1 == count {
                let mut put = Transaction::new();
                for row in rows.drain(..) {
                    put = put.put(row, Expect::Absent);
                }
                let done = self.observer.commit(put);
                assert_eq!(done, Ok(()), "the observer's puts apply");
            }
        }
    }

    /// `clear` puts the principal's task row with both facts false.
    pub fn clear(&self, principal: &str) {
        let (mut row, _) = self.task_row(principal);
        (row.exposed, row.read_private) = (false, false);
        self.put(Record::Task(row));
    }
}
