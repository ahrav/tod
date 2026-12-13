//! After a denied publish, `publish_denial` names the rule that denies the send and, for the publish rule,
//! the first scope that lacks the grant and the destinations the whole chain allows.
//!
//! The case seeds its choice stream with `TOD_SEED` and its label. Each row uses a fresh rig backed by
//! `NoScan`, so a `scan` call fails the case. Each row prints its name, the seed and its chain's scope ids
//! before the refusal helper runs.

use std::sync::Arc;

use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
use tod_core::records::{
    Authority, Budget, CompartmentId, Cost, DestinationId, EffectKind, Key, OperationId,
    OperationState, Scope, ScopeId, Serves, Task, TaskId, TaskState,
};
use tod_core::verbs::{Denial, EffectRequest, Lease};
use tod_kernel::{DenialKind, KernelError};

mod support;

use support::*;

const PUBLISH: KernelError = KernelError::Denied(DenialKind::Publish);
const LABEL: &str = "denial_names_the_rule_and_what_is_allowed";

fn destination(name: &str) -> DestinationId {
    DestinationId::new(name).unwrap()
}

/// `chain` lists scope ids from the task's own scope at index 0 to the root.
struct Row {
    name: &'static str,
    seed: u64,
    rig: Rig,
    store: Arc<NoScan>,
    chain: Vec<ScopeId>,
}

impl Row {
    fn new(name: &'static str, seed: u64, stream: &mut Stream) -> Self {
        let (rig, store) = Rig::over(NoScan::over);
        let len = 4 + stream.index(3);
        let mut chain: Vec<ScopeId> = (0..len)
            .map(|_| ScopeId::mint(rig.at(), rig.draw()).unwrap())
            .collect();
        stream.shuffle(&mut chain);
        let row = Self {
            name,
            seed,
            rig,
            store,
            chain,
        };
        eprintln!("{}", row.at());
        row
    }

    fn at(&self) -> String {
        let (name, seed, chain) = (self.name, self.seed, &self.chain);
        format!("row {name}, seed {seed}, chain {chain:?}")
    }

    fn put_scope(&self, index: usize, grants: &[DestinationId]) {
        let id = self.chain[index];
        let compartment = CompartmentId::of(id);
        let authority = grants.iter().fold(
            Authority::empty().with_read(compartment),
            |authority, to| authority.with_publish(to.clone()),
        );
        let budget = Budget::capped_at(Cost::from_billionths(1));
        let mut scope = Scope::new(id, authority, budget, compartment, self.rig.at());
        scope.parent = self.chain.get(index + 1).copied();
        self.rig.put(Record::Scope(scope));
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

    /// `plant` leaves the task unclaimed.
    fn plant(&self, facts: (bool, bool)) -> TaskId {
        let (own, at) = (self.chain[0], self.rig.at());
        let id = TaskId::mint(at, self.rig.draw()).unwrap();
        let mut task = Task::new(id, Serves::Goal, own, CompartmentId::of(own), at);
        (task.exposed, task.read_private) = facts;
        self.rig.put(Record::Task(task));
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
        let (observer, caller, at) = (self.rig.observer(), self.store.records(), self.at());
        let state = || {
            let log = self.rig.destination.log();
            (caller.commits(), log, snapshot(observer))
        };
        let before = state();
        let got = self.rig.kernel.publish_denial(task, to);
        assert_eq!(
            got,
            Ok(want),
            "{at}: {rule}: the read for {to:?} answered {got:?}"
        );
        let rule = format!("{at}: {rule}: the read for {to:?} writes and sends nothing");
        assert_eq!(state(), before, "{rule}");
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
/// read names the scope at `named`.
fn publish_row(row: &Row, stream: &mut Stream, lacking: &[usize], named: usize) {
    let Names { asked, listed, .. } = Names::draw(stream);
    let extra = |index: usize| destination(&format!("extra-{index}"));
    let len = row.chain.len();
    for index in 0..len {
        let mut grants = listed.to_vec();
        grants.extend((0..len).filter(|&other| other != index).map(extra));
        if !lacking.contains(&index) {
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
/// grant.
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
    row.put_scope(absent, std::slice::from_ref(&asked));
    row.assert_read("the repaired chain", lease.task, &asked, None);
    row.assert_sent("the repaired chain", &lease, id, &asked);
    row.put_scope(0, std::slice::from_ref(&never));
    let want = Denial::Publish {
        scope: row.chain[0],
        allowed: vec![],
    };
    let rule = "disjoint publish sets leave an empty list";
    row.assert_read(rule, lease.task, &asked, Some(want));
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
        }
    }
}
