//! After a denied publish, `publish_denial` names the rule that denies the send and, for the publish rule,
//! the first scope that lacks the grant and the destinations the whole chain allows.
//!
//! The case seeds its choice stream with `TOD_SEED` and its label. Each row uses a fresh rig backed by
//! `Hooked`.
//! Each read uses a kernel that forwards only the record store's two point reads to that read's `Hooked` store.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use tod_core::port_error::PortErrorKind;
use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction, Versioned};
use tod_core::records::{
    Authority, Budget, CompartmentId, Cost, DestinationId, EffectKind, Key, OperationId,
    OperationState, Scope, ScopeId, Serves, Task, TaskId, TaskState, Timestamp, WorkerId,
};
use tod_core::verbs::{Denial, EffectRequest, Lease};
use tod_kernel::{DenialKind, Kernel, KernelError};

mod support;
#[path = "support/uncalled.rs"]
mod uncalled;

use support::*;

const PUBLISH: KernelError = KernelError::Denied(DenialKind::Publish);
const LABEL: &str = "denial_names_the_rule_and_what_is_allowed";
const GETS_ALONE: &str =
    "the denial read calls no port but the record store's two point reads (N2)";
const MOVES: usize = 64;
/// Row 5's chain holds 16 to 18 scopes, twice `NOTE_CHAIN_DEPTH` and more: a well-formed chain resolves at
/// that depth.
const DEEPER: usize = 12;

fn destination(name: &str) -> DestinationId {
    DestinationId::new(name).unwrap()
}

/// A kernel on which a denial read fails its row under `GETS_ALONE` at any call but `store`'s `get` and `task_row`.
fn reader_over(rig: &Rig, store: Arc<Hooked>) -> Kernel {
    let ports = uncalled::ports(GETS_ALONE, uncalled::GetOnly::over(GETS_ALONE, store));
    Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap())
}

/// `chain` lists scope ids from the task's own scope at index 0 to the root. `puts` lists peer-committed
/// records in commit order. `reader` runs each stable read over `store`.
struct Row {
    name: &'static str,
    seed: u64,
    rig: Rig,
    store: Arc<Hooked>,
    reader: Kernel,
    chain: Vec<ScopeId>,
    puts: Arc<Mutex<Vec<Record>>>,
}

impl Row {
    fn new(name: &'static str, seed: u64, stream: &mut Stream) -> Self {
        Self::deeper(name, seed, stream, 0)
    }

    /// A row whose chain holds `more` scopes beyond the four to six of `new`.
    fn deeper(name: &'static str, seed: u64, stream: &mut Stream, more: usize) -> Self {
        let (rig, store) = Rig::over(Hooked::over);
        let len = 4 + stream.index(3) + more;
        let mut chain: Vec<ScopeId> = (0..len)
            .map(|_| ScopeId::mint(rig.at(), rig.draw()).unwrap())
            .collect();
        stream.shuffle(&mut chain);
        let reader = reader_over(&rig, store.clone());
        let row = Self {
            name,
            seed,
            rig,
            store,
            reader,
            chain,
            puts: Arc::default(),
        };
        eprintln!("{}", row.at());
        row
    }

    fn at(&self) -> String {
        let (name, seed, chain) = (self.name, self.seed, &self.chain);
        format!("row {name}, seed {seed}, chain {chain:?}")
    }

    /// The scope at chain `index` under its parent, reading its own compartment and publishing to `grants`.
    fn scope(&self, index: usize, grants: &[DestinationId]) -> Scope {
        let id = self.chain[index];
        let compartment = CompartmentId::of(id);
        let authority = grants.iter().fold(
            Authority::empty().with_read(compartment),
            |authority, to| authority.with_publish(to.clone()),
        );
        let budget = Budget::capped_at(Cost::from_billionths(1));
        let mut scope = Scope::new(id, authority, budget, compartment, self.rig.at());
        scope.parent = self.chain.get(index + 1).copied();
        scope
    }

    fn put_scope(&self, index: usize, grants: &[DestinationId]) {
        self.rig.put(Record::Scope(self.scope(index, grants)));
    }

    /// If the observer finds `ScopeId::STORE` missing, `change_scope` uses `Scope::store(self.rig.at())` as the
    /// initial scope.
    fn change_scope(&self, id: ScopeId, change: impl FnOnce(&mut Scope)) {
        let row = self.rig.observer().get(&Key::Scope(id)).unwrap();
        let mut scope = match row.map(Versioned::into_record) {
            Some(Record::Scope(scope)) => scope,
            None if id == ScopeId::STORE => Scope::store(self.rig.at()),
            other => panic!("{}: {other:?} under the key of scope {id:?}", self.at()),
        };
        change(&mut scope);
        self.rig.put(Record::Scope(scope));
    }

    /// A peer's one transaction that puts each of `records` under its stored version, through a handle of its
    /// own.
    fn peer(&self, records: Vec<Record>) -> Hook {
        let (store, puts, at) = (self.rig.worker_store(), self.puts.clone(), self.at());
        Box::new(move || {
            let mut put = Transaction::new();
            for record in &records {
                let expect = match store.get(&record.key()).unwrap() {
                    Some(row) => Expect::Version(row.version()),
                    None => Expect::Absent,
                };
                put = put.put(record.clone(), expect);
            }
            let committed = store.commit(put);
            assert_eq!(committed, Ok(()), "{at}: the peer's commit lands");
            locked(&puts).extend(records);
        })
    }

    /// The observer atomically restores publish authority for `to` at the chain indices `lacking`, counted from
    /// the task's own scope.
    fn grant(&self, lacking: &[usize], to: &DestinationId) {
        let mut put = Transaction::new();
        for &index in lacking {
            let row = self.rig.row(&Key::Scope(self.chain[index]));
            let expect = Expect::Version(row.version());
            let Record::Scope(mut scope) = row.into_record() else {
                panic!("{}: a scope key holds another record", self.at());
            };
            scope.authority = scope.authority.with_publish(to.clone());
            put = put.put(Record::Scope(scope), expect);
        }
        let committed = self.rig.observer().commit(put);
        let rule = "the restoring commit lands on the versions read";
        assert_eq!(committed, Ok(()), "{}: {rule}: {lacking:?}", self.at());
    }

    fn mint_task(&self) -> TaskId {
        TaskId::mint(self.rig.at(), self.rig.draw()).unwrap()
    }

    /// Stores an unclaimed task `id` of the chain's first scope with `facts`.
    fn store_task(&self, id: TaskId, facts: (bool, bool)) {
        let (own, at) = (self.chain[0], self.rig.at());
        let mut task = Task::new(id, Serves::Goal, own, CompartmentId::of(own), at);
        (task.exposed, task.read_private) = facts;
        self.rig.put(Record::Task(task));
    }

    /// `plant` leaves the task unclaimed.
    fn plant(&self, facts: (bool, bool)) -> TaskId {
        let id = self.mint_task();
        self.store_task(id, facts);
        id
    }

    fn claim(&self, id: TaskId) -> Lease {
        let lease = self.rig.kernel.claim(id);
        let lease = lease.unwrap_or_else(|error| {
            panic!(
                "{}: a planted task is claimable: the claim of {id:?} answered {error:?}",
                self.at()
            )
        });
        let named = lease.task;
        assert_eq!(
            named,
            id,
            "{}: a claim leases the planted task: the lease of {id:?} names {named:?}",
            self.at()
        );
        lease
    }

    fn task(&self, facts: (bool, bool)) -> Lease {
        self.claim(self.plant(facts))
    }

    fn intend(&self, lease: &Lease, to: &DestinationId) -> OperationId {
        let payload = format!("to {} {}", to.as_str(), self.rig.draw()).into_bytes();
        let kind = EffectKind::new("send").unwrap();
        let compartment = CompartmentId::of(self.chain[0]);
        let want = OperationId::derive(compartment, lease.task, Serves::Goal, &kind, to);
        let effect = EffectRequest::new(kind, to.clone(), payload);
        let got = self.rig.kernel.request_effect(lease, effect);
        let at = self.at();
        let rule = "the operation id derives from the task and the destination";
        assert_eq!(
            got,
            Ok(want),
            "{at}: {rule}: the intent to {to:?} answered {got:?}"
        );
        want
    }

    fn assert_read(&self, rule: &str, task: TaskId, to: &DestinationId, want: Option<Denial>) {
        self.assert_answer(rule, task, to, Ok(want));
    }

    /// `store` counts chain scope gets on both hits and misses.
    fn scope_gets(&self, store: &Hooked) -> Vec<usize> {
        let gets = |id: &ScopeId| store.reads(&Key::Scope(*id));
        self.chain.iter().map(gets).collect()
    }

    /// If the stored row of `task` has both `exposed` and `read_private` set, `held_gets` captures the chain
    /// scope get counts of `store` as the baseline for a read.
    fn held_gets(&self, store: &Hooked, task: TaskId) -> Option<Vec<usize>> {
        let row = self.rig.observer().get(&Key::Task(task)).unwrap()?;
        let Record::Task(stored) = row.into_record() else {
            panic!("{}: a task key holds another record", self.at());
        };
        (stored.exposed && stored.read_private).then(|| self.scope_gets(store))
    }

    /// `before` is the baseline `held_gets` captured through the reading handle `store` ahead of a read. When
    /// the task row has both `exposed` and `read_private` set, the read preserves the get count of `store` for
    /// every chain scope key.
    fn assert_hold_gets(
        &self,
        rule: &str,
        to: &DestinationId,
        store: &Hooked,
        before: Option<Vec<usize>>,
    ) {
        let Some(before) = before else {
            return;
        };
        let (after, at) = (self.scope_gets(store), self.at());
        let held = "a task that holds both facts is answered ahead of every scope get";
        assert_eq!(
            after, before,
            "{at}: {rule}: {held}: the read for {to:?} took the reading handle's gets of the chain's scope \
             keys from {before:?} to {after:?}"
        );
    }

    /// The read returns `want`, including when `want` is an error, and preserves the reading handle's commit
    /// count and commit attempts, the destination log and the versioned store snapshot. For a task row that
    /// has both `exposed` and `read_private` set as the read starts, the reading handle's get count of each
    /// chain scope key is equal before and after the read.
    fn assert_answer(&self, rule: &str, task: TaskId, to: &DestinationId, want: Answer) {
        let (observer, caller, at) = (self.rig.observer(), self.store.records(), self.at());
        let state = || {
            let (log, attempts) = (self.rig.destination.log(), self.store.commit_attempts());
            (caller.commits(), attempts, log, snapshot(observer))
        };
        let (before, gets) = (state(), self.held_gets(&self.store, task));
        let got = self.reader.publish_denial(task, to);
        assert_eq!(
            got, want,
            "{at}: {rule}: the read for {to:?} answered {got:?}"
        );
        self.assert_hold_gets(rule, to, &self.store, gets);
        let rule = format!("{at}: {rule}: the read for {to:?} writes and sends nothing");
        assert_eq!(state(), before, "{rule}");
    }

    /// A `reader_over` kernel performs one read against the `Hooked` store. When a `get` of a key in
    /// `moves` triggers a queued hook, the hook runs after `Hooked` samples the row and before the kernel
    /// receives the row. The read
    /// answers `want`, commits nothing through its handle, reaches no destination and makes no indexed read:
    /// `GetOnly` panics on the first indexed read.
    /// The reading handle's commit-attempt count stays constant across the read. The store's versioned rows
    /// after the read equal the rows before it with the peers' puts applied in commit order. For a task row
    /// that has both `exposed` and `read_private` set as the read starts, the handle's get count of each chain
    /// scope key is equal before and after the read.
    fn assert_read_across(
        &self,
        rule: &str,
        moves: Vec<(Key, Hook)>,
        task: TaskId,
        to: &DestinationId,
        want: Answer,
    ) -> Arc<Hooked> {
        let store = Hooked::over(self.rig.worker_store());
        let kernel = reader_over(&self.rig, store.clone());
        for (key, hook) in moves {
            store.after_get(key, hook);
        }
        store.fail_next_read(PortErrorKind::Unavailable);
        let observer = self.rig.observer();
        let state = || {
            let (log, attempts) = (self.rig.destination.log(), store.commit_attempts());
            (store.records().commits(), attempts, log)
        };
        let (before, rows) = (state(), snapshot(observer));
        let gets = self.held_gets(&store, task);
        locked(&self.puts).clear();
        let got = kernel.publish_denial(task, to);
        let (at, ran) = (self.at(), store.ran().after_get);
        assert_eq!(
            got, want,
            "{at}: {rule}: the read for {to:?} answered {got:?} across {ran} hooks"
        );
        assert!(ran > 0, "{at}: {rule}: no hook ran inside the read");
        self.assert_hold_gets(rule, to, &store, gets);
        let indexed = store.ran().read_faults;
        assert_eq!(
            indexed, 0,
            "{at}: {rule}: the read for {to:?} made an indexed read"
        );
        let puts = std::mem::take(&mut *locked(&self.puts));
        let (stored, expected) = (by_key(snapshot(observer)), with_puts(rows, puts));
        let held = format!(
            "{at}: {rule}: the rows after the read for {to:?} are the rows before it and the peers' puts"
        );
        assert_eq!(stored, expected, "{held}");
        let rule = format!(
            "{at}: {rule}: the read for {to:?} commits nothing, attempts no commit and sends nothing"
        );
        assert_eq!(state(), before, "{rule}");
        store
    }

    fn assert_denied(&self, lease: &Lease, id: OperationId) {
        let (observer, caller) = (self.rig.observer(), self.store.records());
        let call = || self.rig.kernel.dispatch(lease, id);
        assert_refused(observer, caller, &self.rig.destination, PUBLISH, call);
    }

    fn assert_sent(&self, rule: &str, lease: &Lease, id: OperationId, to: &DestinationId) {
        let at = self.at();
        let sent = self.rig.kernel.dispatch(lease, id);
        let want = Ok(OperationState::Confirmed);
        assert_eq!(sent, want, "{at}: {rule}: the send of {id:?} to {to:?}");
        let writes = self.rig.ports.destination().writes(to);
        let held = writes
            .iter()
            .filter(|write| write.operation_id() == id)
            .count();
        assert_eq!(
            held, 1,
            "{at}: {rule}: {to:?} holds the write of {id:?} {held} times"
        );
        let log = self.rig.destination.log();
        let delivered = log
            .iter()
            .filter(|call| call.verb == "deliver" && call.operation == id)
            .count();
        assert_eq!(
            delivered, 1,
            "{at}: {rule}: the destination took {delivered} deliver calls for {id:?}"
        );
    }

    fn ancestor(&self, stream: &mut Stream) -> usize {
        1 + stream.index(self.chain.len() - 1)
    }
}

type Answer = Result<Option<Denial>, KernelError>;

fn by_key(rows: Vec<Versioned>) -> BTreeMap<Key, Versioned> {
    rows.into_iter()
        .map(|row| (row.record().key(), row))
        .collect()
}

fn with_puts(rows: Vec<Versioned>, puts: Vec<Record>) -> BTreeMap<Key, Versioned> {
    let mut rows = by_key(rows);
    for record in puts {
        let key = record.key();
        let version = rows.get(&key).map_or(1, |row| row.version() + 1);
        rows.insert(key, Versioned::new(record, version));
    }
    rows
}

/// `never` represents a destination outside every scope's grant set.
struct Names {
    asked: DestinationId,
    listed: [DestinationId; 2],
    never: DestinationId,
}

impl Names {
    fn draw(stream: &mut Stream) -> Self {
        let tag = stream.between(0, 999);
        let first = stream.between(0, 999);
        let second = first + stream.between(1, 999);
        Self {
            asked: destination(&format!("asked-{tag}")),
            listed: [
                destination(&format!("common-{first}")),
                destination(&format!("listed-{second}")),
            ],
            never: destination(&format!("never-{tag}")),
        }
    }
}

/// Rows 1 and 2: every scope except `index` grants `extra(index)`, so the chain's set is the two listed
/// destinations. Intersecting grants over a subchain retains `extra(index)` for each omitted scope. The listed
/// names sort one before and one after every `extra` name. The scopes at `lacking` withhold `asked`, and the
/// read names the scope at `named`. Each scope at `lacking` grants two names near `asked`, a prefix of it and
/// an extension of it, so a grant is the asked id byte for byte.
fn publish_row(row: &Row, stream: &mut Stream, lacking: &[usize], named: usize) {
    let Names { asked, listed, .. } = Names::draw(stream);
    let extra = |index: usize| destination(&format!("extra-{index}"));
    let near = [
        destination("asked"),
        destination(&format!("{}0", asked.as_str())),
    ];
    let len = row.chain.len();
    for index in 0..len {
        let mut grants = listed.to_vec();
        grants.extend((0..len).filter(|&other| other != index).map(extra));
        if lacking.contains(&index) {
            grants.extend(near.iter().cloned());
        } else {
            grants.push(asked.clone());
        }
        row.put_scope(index, &grants);
    }
    let mut allowed = listed.to_vec();
    allowed.sort();
    let lease = row.task((false, false));
    let open = &listed[stream.index(2)];
    row.assert_read("a listed destination", lease.task, open, None);
    let first = row.intend(&lease, open);
    row.assert_sent("a listed destination", &lease, first, open);
    let id = row.intend(&lease, &asked);
    row.assert_denied(&lease, id);
    let scope = row.chain[named];
    let want = Denial::Publish { scope, allowed };
    let rule = "the first lacking scope and the whole chain's publish set";
    row.assert_read(rule, lease.task, &asked, Some(want));
    row.grant(lacking, &asked);
    row.assert_read("the restored grant", lease.task, &asked, None);
    row.assert_sent("the restored grant", &lease, id, &asked);
}

/// Row 3: a missing ancestor yields `Denial::Chain` for both `asked` and `never`, whatever the stored scopes
/// grant, and `Denial::Hold` for a task that holds both facts. On the repaired chain an ill-formed scope and a
/// parent that names a scope at or below its child each yield `Denial::Chain`.
/// A peer's commit stores the missing ancestor.
fn chain_row(row: &Row, stream: &mut Stream) {
    let Names { asked, never, .. } = Names::draw(stream);
    let absent = row.ancestor(stream);
    for index in (0..row.chain.len()).filter(|&index| index != absent) {
        row.put_scope(index, std::slice::from_ref(&asked));
    }
    let lease = row.task((false, false));
    let id = row.intend(&lease, &asked);
    row.assert_denied(&lease, id);
    let rule = "an absent scope breaks the chain";
    row.assert_read(rule, lease.task, &asked, Some(Denial::Chain));
    row.assert_read(rule, lease.task, &never, Some(Denial::Chain));
    let held = row.plant((true, true));
    let rule = "both facts hold every send, ahead of a broken chain";
    row.assert_read(rule, held, &asked, Some(Denial::Hold));
    let stored = Record::Scope(row.scope(absent, std::slice::from_ref(&asked)));
    let moves = vec![(Key::Scope(row.chain[absent]), row.peer(vec![stored]))];
    let rule = "the absent scope stored behind the read's sample of it";
    row.assert_read_across(rule, moves, lease.task, &asked, Ok(None));
    row.assert_read("the repaired chain", lease.task, &asked, None);
    row.assert_sent("the repaired chain", &lease, id, &asked);
    row.put_scope(0, std::slice::from_ref(&never));
    let want = Denial::Publish {
        scope: row.chain[0],
        allowed: vec![],
    };
    let rule = "disjoint publish sets leave an empty list";
    row.assert_read(rule, lease.task, &asked, Some(want));
    let at = row.ancestor(stream);
    let mut ill = row.scope(at, std::slice::from_ref(&asked));
    ill.scope = row.chain[0];
    row.rig.put(Record::Scope(ill));
    let rule = "an ill-formed scope breaks the chain";
    row.assert_read(rule, lease.task, &asked, Some(Denial::Chain));
    let mut ring = row.scope(at, std::slice::from_ref(&asked));
    ring.parent = Some(row.chain[stream.index(at + 1)]);
    row.rig.put(Record::Scope(ring));
    let rule = "a scope met twice breaks the chain";
    row.assert_read(rule, lease.task, &never, Some(Denial::Chain));
}

/// Row 4: with `exposed` and `read_private` both set, `Denial::Hold` takes precedence over a chain that grants.
fn hold_row(row: &Row, stream: &mut Stream) {
    let Names { asked, never, .. } = Names::draw(stream);
    for index in 0..row.chain.len() {
        row.put_scope(index, std::slice::from_ref(&asked));
    }
    let planted = row.plant((true, true));
    let rule = "both facts hold every send, ahead of the chain";
    row.assert_read(rule, planted, &asked, Some(Denial::Hold));
    let held = row.claim(planted);
    let id = row.intend(&held, &asked);
    row.assert_denied(&held, id);
    row.assert_read(rule, held.task, &asked, Some(Denial::Hold));
    row.assert_read(rule, held.task, &never, Some(Denial::Hold));
    let exposed = row.task((true, false));
    row.assert_read("exposed alone", exposed.task, &asked, None);
    let sent = row.intend(&exposed, &asked);
    row.assert_sent("exposed alone", &exposed, sent, &asked);
    let private = row.task((false, true));
    row.assert_read("read_private alone", private.task, &asked, None);
    let sent = row.intend(&private, &asked);
    row.assert_sent("read_private alone", &private, sent, &asked);
    for task in [held.task, exposed.task] {
        let cancelled = row.rig.kernel.cancel_task(task);
        assert_eq!(cancelled, Ok(()), "{}: the cancel of {task:?}", row.at());
        let state = row.rig.task(task).0.state;
        let at = row.at();
        assert_eq!(
            state,
            TaskState::Cancelled,
            "{at}: {task:?} after its cancel"
        );
    }
    let rule = "a cancelled task keeps its answers";
    row.assert_read(rule, held.task, &asked, Some(Denial::Hold));
    let want = Denial::Publish {
        scope: row.chain[0],
        allowed: vec![asked.clone()],
    };
    row.assert_read(rule, exposed.task, &never, Some(want));
}

/// Row 5: a task with no row is not found, and a peer's commit lands inside a pass of the read. Each answer
/// the rows of one such pass give is false at every instant of the store, so the read reaches the expected
/// answer by confirming the versions it read and running the pass again. A drawn scope `low` above the task's
/// own grants `asked` and the root, `high`, lacks it, until the peer moves the grant from `low` to the root.
/// The chain holds 16 to 18 scopes, so each answer but the first rests on a walk of that depth. Every scope
/// grants the same 17 to 32 destinations beside `asked`, and each expected list holds them all.
fn moved_row(row: &Row, stream: &mut Stream) {
    let Names { asked, listed, .. } = Names::draw(stream);
    let many = (0..15 + stream.index(16)).map(|n| destination(&format!("many-{n}")));
    let listed: Vec<DestinationId> = listed.into_iter().chain(many).collect();
    let len = row.chain.len();
    let low = 1 + stream.index(len - 2);
    let high = len - 1;
    let scope_with = |index: usize, granted: bool| {
        let mut grants = listed.clone();
        grants.extend(granted.then(|| asked.clone()));
        Record::Scope(row.scope(index, &grants))
    };
    for index in 0..len {
        row.rig.put(scope_with(index, index != high));
    }
    let mut allowed = listed.clone();
    allowed.sort();
    let task = row.mint_task();
    let key = Key::Task(task);
    let rule = "a task with no row is not found by its key";
    row.assert_answer(rule, task, &asked, Err(KernelError::NotFound(key.clone())));
    row.store_task(task, (false, false));
    let want = Denial::Publish {
        scope: row.chain[high],
        allowed: allowed.clone(),
    };
    row.assert_read("the stored task", task, &asked, Some(want));
    let lease = row.claim(task);
    let operation = row.intend(&lease, &asked);
    row.assert_denied(&lease, operation);

    let swap = row.peer(vec![scope_with(low, false), scope_with(high, true)]);
    let moves = vec![(Key::Scope(row.chain[low]), swap)];
    let scope = row.chain[low];
    let want = Denial::Publish {
        scope,
        allowed: allowed.clone(),
    };
    let rule = "a grant that moves toward the root inside a pass";
    row.assert_read_across(rule, moves, task, &asked, Ok(Some(want)));

    row.grant(&[low], &asked);
    row.assert_read("the moved grant is restored", task, &asked, None);
    row.assert_sent("the moved grant is restored", &lease, operation, &asked);
    row.rig.put(scope_with(low, false));

    let mut held = row.rig.task(task).0;
    (held.exposed, held.read_private) = (true, true);
    let both = row.peer(vec![Record::Task(held), scope_with(low, true)]);
    let rule = "both facts stored inside a pass, beside the missing grant";
    let moves = vec![(key, both)];
    row.assert_read_across(rule, moves, task, &asked, Ok(Some(Denial::Hold)));

    let starved = row.plant((false, false));
    let touch = |id: TaskId| row.peer(vec![Record::Task(row.rig.task(id).0)]);
    let moves = (0..MOVES).map(|_| (Key::Task(starved), touch(starved)));
    let rule = "a task row that moves inside every pass";
    let contended = Err(KernelError::Contended);
    row.assert_read_across(rule, moves.collect(), starved, &asked, contended);
    let plans = 8;
    let bound = format!("the kernel's {plans} plans, `ATTEMPTS` in crates/tod-kernel/src/lib.rs");
    let passes = |id: TaskId, count: usize| -> Vec<(Key, Hook)> {
        // A pass reads the task row to load it and again to confirm it. The commit lands behind the load and
        // the empty hook takes the confirming read, so each of the `count` commits moves the row in its own pass.
        let still: fn() -> Hook = || Box::new(|| {});
        let pass = |_| [(Key::Task(id), touch(id)), (Key::Task(id), still())];
        (0..count).flat_map(pass).collect()
    };
    let rule = format!("the task row moves in one pass fewer than {bound}");
    row.assert_read_across(&rule, passes(starved, plans - 1), starved, &asked, Ok(None));
    let rule = format!("the task row moves in each of {bound}");
    let contended = Err(KernelError::Contended);
    row.assert_read_across(&rule, passes(starved, plans), starved, &asked, contended);
    row.assert_read("the moves ended", starved, &asked, None);

    let hold = || Ok(Some(Denial::Hold));
    let rule = format!("the row of a task with both facts moves in one pass fewer than {bound}");
    row.assert_read_across(&rule, passes(task, plans - 1), task, &asked, hold());
    let rule = format!("the row of a task with both facts moves in each of {bound}");
    let contended = Err(KernelError::Contended);
    row.assert_read_across(&rule, passes(task, plans), task, &asked, contended);
    let rule = "the moves of the task with both facts ended";
    row.assert_read(rule, task, &asked, Some(Denial::Hold));

    // Every scope below the root grants `spare`. The racing read's first pass loads `low` ahead of the peer's
    // commit and the root after it, so the pass sees `spare` in every scope it reads. The chain's publish set
    // equals `allowed` both before and after the commit.
    let spare = destination("spare");
    let scope_and = |index: usize, more: &[&DestinationId]| {
        let grants = listed.iter().chain(more.iter().copied()).cloned();
        Record::Scope(row.scope(index, &grants.collect::<Vec<_>>()))
    };
    row.rig.put(scope_and(0, &[&spare]));
    for index in 1..high {
        row.rig.put(scope_and(index, &[&asked, &spare]));
    }
    let scope = row.chain[0];
    let want = Denial::Publish { scope, allowed };
    let rule = "the task's own scope lacks the asked grant and the root lacks another";
    row.assert_read(rule, starved, &asked, Some(want.clone()));
    let (lowered, raised) = (scope_with(low, true), scope_and(high, &[&asked, &spare]));
    let moves = vec![(Key::Scope(row.chain[low]), row.peer(vec![lowered, raised]))];
    let rule = "a grant other than the asked one moves toward the root inside a pass";
    row.assert_read_across(rule, moves, starved, &asked, Ok(Some(want)));
}

/// Row 6: `Denial::Hold` stands ahead of every pause; `Denial::Paused` names `ScopeId::STORE` ahead of a broken
/// chain and of a paused chain scope, and otherwise the first paused scope from the task's own.
fn paused_row(row: &Row, stream: &mut Stream) {
    let Names { asked, never, .. } = Names::draw(stream);
    for index in 0..row.chain.len() {
        row.put_scope(index, std::slice::from_ref(&asked));
    }
    let lease = row.task((false, false));
    let id = row.intend(&lease, &asked);
    let blobs = locked(&row.rig.blobs.puts).len();
    let (own, root) = (row.chain[0], row.chain[row.chain.len() - 1]);
    let ancestor = row.chain[row.ancestor(stream)];
    let pause = |scope| row.change_scope(scope, |record| record.paused_at = Some(row.rig.at()));
    let resume = |scope| row.change_scope(scope, |record| record.paused_at = None);
    let pause_of = |scope| Some(Denial::Paused { scope });
    let lacking = Denial::Publish {
        scope: own,
        allowed: vec![asked.clone()],
    };
    let assert_gets = |rule: &str, task: TaskId, answer: Option<Denial>, want: &[Key]| {
        let start = row.store.gets().len();
        row.assert_read(rule, task, &asked, answer);
        let gets = row.store.gets();
        let (keys, at) = (&gets[start..], row.at());
        let (wanted, seen) = (want.len(), keys.len());
        assert_eq!(
            keys, want,
            "{at}: {rule}: {wanted} gets wanted, {seen} seen: the reading handle's gets were {keys:?}"
        );
    };
    let chain = row.chain.iter().map(|&scope| Key::Scope(scope));
    let pass: Vec<Key> = [Key::Task(lease.task), Key::Scope(ScopeId::STORE)]
        .into_iter()
        .chain(chain)
        .collect();
    let twice = [pass.clone(), pass].concat();
    let placement = |scope| {
        pause(scope);
        row.assert_denied(&lease, id);
        let rule = "a pause time names its scope for every destination";
        row.assert_read(rule, lease.task, &asked, pause_of(scope));
        row.assert_read(rule, lease.task, &never, pause_of(scope));
        if scope != ScopeId::STORE {
            let rule = "a chain scope's pause is named on the rows one pass gets and then confirms";
            assert_gets(rule, lease.task, pause_of(scope), &twice);
        }
        resume(scope);
        let rule = "the resume restores the answers of the unpaused chain";
        row.assert_read(rule, lease.task, &asked, None);
        row.assert_read(rule, lease.task, &never, Some(lacking.clone()));
    };
    placement(own);
    placement(ancestor);
    placement(root);
    let absent = row.rig.observer().get(&Key::Scope(ScopeId::STORE)).unwrap();
    let rule = "the store's row is absent ahead of the first key list";
    assert!(absent.is_none(), "{}: {rule}: {absent:?}", row.at());
    let rule = "with the store's row absent, one read gets the task, the store's scope and each chain scope, \
                then each again";
    assert_gets(rule, lease.task, None, &twice);
    let mut first = Scope::store(row.rig.at());
    first.paused_at = Some(row.rig.at());
    let first = row.peer(vec![Record::Scope(first)]);
    let moves = vec![(Key::Scope(ScopeId::STORE), first)];
    let rule = "the store's first row, paused, stored behind the read's sample of the absent key";
    let want = Ok(pause_of(ScopeId::STORE));
    row.assert_read_across(rule, moves, lease.task, &asked, want);
    row.assert_denied(&lease, id);
    let rule = "the store's first stored version, paused, names its scope for every destination";
    row.assert_read(rule, lease.task, &asked, pause_of(ScopeId::STORE));
    row.assert_read(rule, lease.task, &never, pause_of(ScopeId::STORE));
    let unchanged = row.rig.row(&Key::Scope(ancestor)).into_record();
    let moves = vec![(Key::Scope(ancestor), row.peer(vec![unchanged.clone()]))];
    let rule = "the store's pause stands on chain rows its answering pass loaded and confirmed";
    let want = Ok(pause_of(ScopeId::STORE));
    let racing = row.assert_read_across(rule, moves, lease.task, &asked, want);
    let (gets, at) = (racing.gets(), row.at());
    let longer = "the reading handle's gets run past one clean pass";
    assert!(gets.len() > twice.len(), "{at}: {rule}: {longer}: {gets:?}");
    let last = "the reading handle's gets end with one clean pass";
    assert!(gets.ends_with(&twice), "{at}: {rule}: {last}: {gets:?}");
    let (interrupted, key) = (&gets[..gets.len() - twice.len()], Key::Scope(ancestor));
    let again = interrupted.iter().filter(|&read| *read == key).count();
    let moved = "ahead of that pass, the read loads the moved row and reads it again";
    assert!(again >= 2, "{at}: {rule}: {moved}: {gets:?}");
    let still: fn() -> Hook = || Box::new(|| {});
    let bump = || row.peer(vec![unchanged.clone()]);
    for (bumps, answer) in [
        (7, Ok(pause_of(ScopeId::STORE))),
        (8, Err(KernelError::Contended)),
    ] {
        let version = row.rig.row(&key).version();
        let moves = (0..bumps).flat_map(|_| [(key.clone(), bump()), (key.clone(), still())]);
        let rule =
            format!("under the store's pause, the ancestor moves in the first {bumps} plans");
        let answered = answer.is_ok();
        let racing = row.assert_read_across(&rule, moves.collect(), lease.task, &asked, answer);
        assert_eq!(row.rig.row(&key).version(), version + bumps, "{at}: {rule}");
        if answered {
            let gets = racing.gets();
            assert!(gets.ends_with(&twice), "{at}: {rule}: {last}: {gets:?}");
        }
    }
    placement(ScopeId::STORE);
    let rule = "with the store's row stored, one read gets the task, the store's scope and each chain scope, \
                then each again";
    assert_gets(rule, lease.task, None, &twice);

    let (near, far) = (row.chain[1], row.chain[2]);
    let stamp = |scope, millis| {
        let at = Timestamp::from_millis(row.rig.at().as_millis() + millis);
        row.change_scope(scope, |record| record.paused_at = Some(at));
    };
    let rule = "the nearer of two paused ancestors, whichever pause time is the earlier";
    for (earlier, later) in [(near, far), (far, near)] {
        stamp(earlier, 1);
        stamp(later, 2);
        row.assert_read(rule, lease.task, &asked, pause_of(near));
        resume(near);
        resume(far);
    }

    let lands = |scope: ScopeId, paused_at: Option<Timestamp>| {
        let Record::Scope(mut record) = row.rig.row(&Key::Scope(scope)).into_record() else {
            panic!("{}: the key of {scope:?} holds another record", row.at());
        };
        record.paused_at = paused_at;
        vec![(Key::Scope(scope), row.peer(vec![Record::Scope(record)]))]
    };
    for scope in [ScopeId::STORE, ancestor] {
        let rule = "a pause time of zero stored behind the read's sample of its scope";
        let paused = lands(scope, Some(Timestamp::from_millis(0)));
        row.assert_read_across(rule, paused, lease.task, &asked, Ok(pause_of(scope)));
        let rule = "a resume stored behind the read's sample of its scope";
        row.assert_read_across(rule, lands(scope, None), lease.task, &asked, Ok(None));
    }
    let store_key = Key::Scope(ScopeId::STORE);
    let rule = "the publish rule answers the read once the store is resumed";
    row.assert_read(rule, lease.task, &never, Some(lacking.clone()));
    let rule = "the store's pause stored behind the sample of a read the publish rule answers";
    let paused = lands(ScopeId::STORE, Some(row.rig.at()));
    let want = Ok(pause_of(ScopeId::STORE));
    row.assert_read_across(rule, paused, lease.task, &never, want);
    let turned = row.plant((false, false));
    let rule = "the store's pause answers the read of a task with neither fact";
    row.assert_read(rule, turned, &asked, pause_of(ScopeId::STORE));
    let mut facts = row.rig.task(turned).0;
    (facts.exposed, facts.read_private) = (true, true);
    let moves = vec![(store_key.clone(), row.peer(vec![Record::Task(facts)]))];
    let rule = "both facts stored behind the sample of a read the store's pause answers";
    row.assert_read_across(rule, moves, turned, &asked, Ok(Some(Denial::Hold)));
    resume(ScopeId::STORE);
    let mut paused_store = Scope::store(row.rig.at());
    paused_store.paused_at = Some(row.rig.at());
    let mut broken_root = row.scope(row.chain.len() - 1, std::slice::from_ref(&asked));
    broken_root.parent = Some(ScopeId::STORE);
    let both = row.peer(vec![
        Record::Scope(paused_store),
        Record::Scope(broken_root),
    ]);
    let rule = "a peer pauses the store and breaks the chain after the read samples the store";
    row.assert_read_across(
        rule,
        vec![(store_key.clone(), both)],
        lease.task,
        &asked,
        Ok(pause_of(ScopeId::STORE)),
    );
    row.store
        .fail_get_of(Key::Scope(own), PortErrorKind::Unavailable);
    let rule = "a chain read error takes precedence over the store's pause";
    row.assert_answer(rule, lease.task, &asked, Err(KernelError::Unavailable));
    resume(ScopeId::STORE);
    row.change_scope(root, |scope| scope.parent = None);
    let touch = || row.peer(vec![row.rig.row(&store_key).into_record()]);
    let moves = (0..MOVES).map(|_| (store_key.clone(), touch())).collect();
    let rule = "the store's scope moves inside every pass";
    let contended = Err(KernelError::Contended);
    row.assert_read_across(rule, moves, lease.task, &asked, contended);
    row.store.fail_get_of(store_key, PortErrorKind::Unavailable);
    let rule = "a failed get of the store's scope";
    row.assert_answer(rule, lease.task, &asked, Err(KernelError::Unavailable));

    pause(ancestor);
    pause(own);
    let rule = "the first paused scope from the task's own";
    assert_gets(rule, lease.task, pause_of(own), &twice);
    let running = row.task((true, true)).task;
    pause(ScopeId::STORE);
    let rule = "the store's pause ahead of the chain's";
    row.assert_read(rule, lease.task, &asked, pause_of(ScopeId::STORE));
    let held = row.plant((true, true));
    let rule = "both facts hold every send, ahead of every pause, by the task row's two gets";
    assert_gets(
        rule,
        held,
        Some(Denial::Hold),
        &[Key::Task(held), Key::Task(held)],
    );
    let state = row.rig.task(running).0.state;
    let rule = "a running task with both facts is held ahead of every pause, by its row's two gets";
    let at = row.at();
    assert_eq!(state, TaskState::Running, "{at}: {rule}: {running:?}");
    let keys = [Key::Task(running), Key::Task(running)];
    assert_gets(rule, running, Some(Denial::Hold), &keys);
    row.change_scope(root, |scope| scope.parent = Some(ScopeId::STORE));
    let rule = "the store's pause on a root whose parent is the store's scope";
    row.assert_read(rule, lease.task, &never, pause_of(ScopeId::STORE));
    resume(ScopeId::STORE);
    row.assert_denied(&lease, id);
    let rule =
        "a walk that reaches the store's scope breaks the chain, whatever its scopes' pause times";
    row.assert_read(rule, lease.task, &asked, Some(Denial::Chain));

    row.change_scope(ScopeId::STORE, |scope| {
        scope.authority = Authority::empty().with_publish(asked.clone())
    });
    let rule = "the store's row in another shape";
    row.assert_answer(rule, lease.task, &asked, Err(KernelError::Unavailable));
    row.assert_read(rule, held, &asked, Some(Denial::Hold));
    pause(ScopeId::STORE);
    let rule = "the store's row in another shape, ahead of its pause time";
    row.assert_answer(rule, lease.task, &asked, Err(KernelError::Unavailable));
    resume(ScopeId::STORE);

    row.change_scope(ScopeId::STORE, |scope| scope.authority = Authority::empty());
    row.change_scope(root, |scope| scope.parent = None);
    resume(own);
    resume(ancestor);
    let rule = "every pause resumed and the chain repaired";
    row.assert_read(rule, lease.task, &asked, None);
    let seen = locked(&row.rig.blobs.puts).len();
    let held = "the row's reads and denied sends put no blob";
    assert_eq!(seen, blobs, "{}: {held}: {seen} puts seen", row.at());
    row.assert_sent(rule, &lease, id, &asked);
    let cancelled = row.rig.kernel.cancel_task(lease.task);
    let (at, task) = (row.at(), lease.task);
    assert_eq!(cancelled, Ok(()), "{at}: the cancel of {task:?}");
    pause(own);
    let rule = "a cancelled task's read names the pause";
    row.assert_read(rule, lease.task, &asked, pause_of(own));
    let ones = [(true, false), (false, true)].map(|facts| {
        let one = row.task(facts);
        let send = row.intend(&one, &asked);
        (one, send)
    });
    let named = |scope| {
        for (one, send) in &ones {
            row.assert_denied(one, *send);
            let rule = "one fact alone: the read names the pause on which the mark denies the send";
            row.assert_read(rule, one.task, &asked, pause_of(scope));
        }
    };
    named(own);
    pause(ScopeId::STORE);
    named(ScopeId::STORE);
    resume(ScopeId::STORE);
    resume(own);
    for (one, send) in &ones {
        let rule = "one fact alone behind the resumes: the read answers nothing and the mark sends";
        row.assert_read(rule, one.task, &asked, None);
        row.assert_sent(rule, one, *send, &asked);
    }
}

mod acceptance {
    mod p6 {
        use super::super::*;

        #[test]
        fn denial_names_the_rule_and_what_is_allowed() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, LABEL);
            let row = Row::new("1, the task's own scope", seed, &mut stream);
            let ancestor = row.ancestor(&mut stream);
            publish_row(&row, &mut stream, &[0, ancestor], 0);
            let row = Row::new("2, a drawn ancestor", seed, &mut stream);
            let ancestor = row.ancestor(&mut stream);
            publish_row(&row, &mut stream, &[ancestor], ancestor);
            let row = Row::new("3, the chain", seed, &mut stream);
            chain_row(&row, &mut stream);
            let row = Row::new("4, the hold", seed, &mut stream);
            hold_row(&row, &mut stream);
            let row = Row::deeper("5, a moved row", seed, &mut stream, DEEPER);
            moved_row(&row, &mut stream);
            let row = Row::new("6, the pause", seed, &mut stream);
            paused_row(&row, &mut stream);
        }
    }
}
