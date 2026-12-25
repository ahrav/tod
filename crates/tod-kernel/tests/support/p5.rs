//! The spend-cap fixture records the key and observed version for each `get`.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use tod_core::port_error::PortError;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::record_store::{
    CommitError, DueIndex, Expect, Guard, IndexEntry, PageLimit, PendingSummary, Record,
    RecordKind, RecordStore, Transaction, Versioned,
};
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::{
    AlertKind, Budget, CompartmentId, ContentHash, CorrelationId, Cost, DeliveryId, EventId,
    FencingToken, Key, NoteId, Scope, ScopeId, Serves, SourceId, Spend, Task, TaskId, Timestamp,
    WorkerId,
};
use tod_core::verbs::Lease;
use tod_kernel::Kernel;

use super::support::{Hooked, Rig, locked};

pub struct Logged<S> {
    inner: Arc<S>,
    gets: Mutex<Vec<(Key, Option<u64>)>>,
    lose: Mutex<bool>,
}

impl<S: RecordStore> Logged<S> {
    pub fn over(inner: Arc<S>) -> Arc<Self> {
        Arc::new(Self {
            inner,
            gets: Mutex::new(Vec::new()),
            lose: Mutex::new(false),
        })
    }

    pub fn inner(&self) -> &S {
        &self.inner
    }

    pub fn reads_of(&self, key: &Key) -> Vec<Option<u64>> {
        let gets = locked(&self.gets);
        gets.iter()
            .filter(|(read, _)| read == key)
            .map(|(_, version)| *version)
            .collect()
    }

    pub fn lose_next_reply(&self) {
        *locked(&self.lose) = true;
    }

    pub fn clear(&self) {
        locked(&self.gets).clear();
    }
}

impl<S: RecordStore> RecordStore for Logged<S> {
    fn max_version(&self) -> u64 {
        self.inner.max_version()
    }

    fn now(&self) -> Result<Timestamp, PortError> {
        self.inner.now()
    }

    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
        let row = self.inner.get(key);
        let version = row
            .as_ref()
            .ok()
            .and_then(|row| row.as_ref().map(Versioned::version));
        locked(&self.gets).push((key.clone(), version));
        row
    }

    fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
        self.inner.scan(kind)
    }

    fn event_by_delivery(&self, delivery: &DeliveryId) -> Result<Option<Versioned>, PortError> {
        self.inner.event_by_delivery(delivery)
    }

    fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
        self.inner.pending_event_summary(source)
    }

    fn pending_events_by_correlation(
        &self,
        correlation: CorrelationId,
        after: Option<EventId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.inner
            .pending_events_by_correlation(correlation, after, limit)
    }

    fn open_waits_of_task(
        &self,
        task: TaskId,
        after: Option<CorrelationId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.inner.open_waits_of_task(task, after, limit)
    }

    fn records_with(
        &self,
        entry: &IndexEntry,
        after: Option<&Key>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.inner.records_with(entry, after, limit)
    }

    fn records_due(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.inner.records_due(index, through, after, limit)
    }

    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        let answer = self.inner.commit(transaction);
        let lost = std::mem::take(&mut *locked(&self.lose));
        match answer {
            Ok(()) if lost => Err(CommitError::Unavailable),
            other => other,
        }
    }
}

type Fence = (TaskId, FencingToken);

type TurnInput = Box<dyn Fn() -> Key + Send>;

#[derive(Default)]
struct Seen {
    caps: BTreeMap<(ScopeId, u64), Cost>,
    last: BTreeMap<ScopeId, (Spend, Expect, Option<Fence>)>,
    notes: usize,
    runs: usize,
    turn_input: Option<TurnInput>,
}

#[derive(Clone, Default)]
pub struct Observer(Arc<Mutex<Seen>>);

impl Observer {
    pub fn watch(&self, store: &Hooked) {
        let seen = self.0.clone();
        store.record_commits(move |transaction| judge(&mut locked(&seen), transaction));
    }

    /// From this call on, each guarded put carries one `Expect::Absent` check of the key that `input` names at
    /// that put's commit, after its fence and scope version check. When `turn_input` is `None`, the observer
    /// requires exactly two guards: the fence and the scope version check.
    #[allow(dead_code, reason = "the model cases alone name a turn's input")]
    pub fn name_turn_input(&self, input: impl Fn() -> Key + Send + 'static) {
        locked(&self.0).turn_input = Some(Box::new(input));
    }

    pub fn cap(&self, scope: ScopeId, version: u64, cap: Cost) {
        locked(&self.0).caps.insert((scope, version), cap);
    }

    pub fn runs(&self) -> usize {
        locked(&self.0).runs
    }

    pub fn notes(&self) -> usize {
        locked(&self.0).notes
    }

    pub fn last_expect(&self, scope: ScopeId) -> Option<Expect> {
        locked(&self.0)
            .last
            .get(&scope)
            .map(|(_, expect, _)| *expect)
    }

    pub fn last_fence(&self, scope: ScopeId) -> Option<Fence> {
        locked(&self.0)
            .last
            .get(&scope)
            .and_then(|(_, _, fence)| *fence)
    }
}

fn guarded(seen: &Seen, transaction: &Transaction, scope: ScopeId) -> (TaskId, FencingToken, u64) {
    let named = seen.turn_input.as_ref().map(|name| name());
    let pair = match (transaction.guards(), &named) {
        ([pair @ .., Guard::Check(key, Expect::Absent)], Some(input)) if key == input => pair,
        (pair, None) => pair,
        _ => panic!(
            "a turn's guarded put holds, behind its fence and its scope row's check, one absence check of \
             the input entry its fixture names, {named:?}: {transaction:?}"
        ),
    };
    match pair {
        [
            Guard::Fence(task, token),
            Guard::Check(Key::Scope(id), Expect::Version(version)),
        ]
        | [
            Guard::Check(Key::Scope(id), Expect::Version(version)),
            Guard::Fence(task, token),
        ] if *id == scope => (*task, *token, *version),
        _ => panic!(
            "a guarded spend put holds one fence and one check of its scope row: {transaction:?}"
        ),
    }
}

fn judge(seen: &mut Seen, transaction: &Transaction) {
    for put in transaction.puts() {
        if let Record::Note(note) = put.record()
            && note.body == ContentHash::of(AlertKind::Budget.text().as_bytes())
        {
            let rule = "a budget note commits alone under Absent";
            assert_eq!(transaction.puts().len(), 1, "{rule}: {transaction:?}");
            assert_eq!(put.expect(), Expect::Absent, "{rule}");
            guarded(seen, transaction, note.scope);
            seen.notes += 1;
        }
        let Record::Spend(row) = put.record() else {
            continue;
        };
        let rule = "a transaction that puts a Spend row puts nothing else";
        assert_eq!(transaction.puts().len(), 1, "{rule}: {transaction:?}");
        let empty = Spend::new(row.scope, row.compartment, row.created_at);
        let last = seen.last.get(&row.scope).map(|(spend, _, _)| spend.clone());
        let before = last.unwrap_or(empty);
        let fence = if row.holds.len() == before.holds.len() + 1 {
            Some(judge_reserve(seen, transaction, &before, row))
        } else {
            let rule = "a settle carries no guard";
            assert!(transaction.guards().is_empty(), "{rule}: {transaction:?}");
            judge_settle(&before, row);
            None
        };
        seen.last
            .insert(row.scope, (row.clone(), put.expect(), fence));
        seen.runs += 1;
    }
}

fn judge_reserve(
    seen: &Seen,
    transaction: &Transaction,
    before: &Spend,
    row: &Spend,
) -> (TaskId, FencingToken) {
    let rule = "a hold is appended last";
    assert_eq!(row.holds[..before.holds.len()], before.holds, "{rule}");
    assert_eq!(row.settled, before.settled, "a reservation settles nothing");
    let (task, token, version) = guarded(seen, transaction, row.scope);
    let cap = seen.caps.get(&(row.scope, version));
    let cap = *cap.unwrap_or_else(|| panic!("the fixture stored a cap at version {version}"));
    let sum = row.sum().expect("a stored sum inside the range of Cost");
    assert!(sum <= cap, "the sum {sum:?} stands at most the cap {cap:?}");
    (task, token)
}

fn judge_settle(before: &Spend, row: &Spend) {
    let rule = "a put adds or removes one hold";
    assert_eq!(row.holds.len() + 1, before.holds.len(), "{rule}");
    let mut pairs = before.holds.iter().zip(&row.holds);
    let at = pairs
        .position(|(was, is)| was != is)
        .unwrap_or(row.holds.len());
    let rule = "the other holds keep their order";
    assert_eq!(before.holds[at + 1..], row.holds[at..], "{rule}");
    let raised = row
        .settled
        .billionths()
        .checked_sub(before.settled.billionths());
    let raised = raised.expect("a settle raises settled");
    let gone = before.holds[at].amount.billionths();
    assert!(raised <= gone, "a charge at most its hold");
    let total = "a stored sum inside the range of Cost";
    let (sum, was) = (row.sum().expect(total), before.sum().expect(total));
    assert!(sum <= was, "a settle leaves the sum no higher");
}

pub struct Worker {
    pub ports: InMemoryPorts,
    pub store: Arc<Logged<Hooked>>,
    pub kernel: Arc<Kernel>,
}

impl Worker {
    pub fn new(rig: &Rig, observer: &Observer) -> Self {
        Self::with_blobs(rig, observer, |blobs| blobs)
    }

    pub fn with_blobs(
        rig: &Rig,
        observer: &Observer,
        blobs: impl FnOnce(Arc<dyn BlobStore>) -> Arc<dyn BlobStore>,
    ) -> Self {
        let ports = rig.ports.worker();
        let store = Logged::over(Hooked::over(rig.worker_store()));
        observer.watch(store.inner());
        let mut wired = ports.ports();
        wired.record_store = store.clone();
        wired.blob_store = blobs(wired.blob_store);
        wired.destination = rig.destination.sharing("worker", vec![]);
        let id = WorkerId::mint(rig.at(), rig.draw()).unwrap();
        let kernel = Arc::new(Kernel::new(wired, id));
        Self {
            ports,
            store,
            kernel,
        }
    }

    pub fn hooked(&self) -> &Hooked {
        self.store.inner()
    }

    pub fn commits(&self) -> u64 {
        self.hooked().records().commits()
    }

    pub fn lease(&self, rig: &Rig, scope: ScopeId) -> Lease {
        let id = TaskId::mint(rig.at(), rig.draw()).unwrap();
        let task = Task::new(id, Serves::Goal, scope, CompartmentId::of(scope), rig.at());
        rig.put(Record::Task(task));
        self.kernel.claim(id).expect("a new task is claimable")
    }
}

pub fn scope_of(rig: &Rig, scope: ScopeId) -> (Scope, u64) {
    let row = rig.row(&Key::Scope(scope));
    let version = row.version();
    match row.into_record() {
        Record::Scope(record) => (record, version),
        other => panic!("{other:?} under a scope key"),
    }
}

pub fn new_scope(rig: &Rig, observer: &Observer, cap: u64) -> ScopeId {
    new_scope_in(rig, observer, cap, None)
}

pub fn new_scope_in(
    rig: &Rig,
    observer: &Observer,
    cap: u64,
    compartment: Option<CompartmentId>,
) -> ScopeId {
    let id = ScopeId::mint(rig.at(), rig.draw()).unwrap();
    let mut scope = rig.scope_record(id, None, &[id]);
    scope.budget = Budget::capped_at(Cost::from_billionths(cap));
    scope.compartment = compartment.unwrap_or(scope.compartment);
    rig.put(Record::Scope(scope));
    observer.cap(id, 1, Cost::from_billionths(cap));
    id
}

pub fn set_cap(rig: &Rig, observer: &Observer, scope: ScopeId, cap: u64) -> u64 {
    let commit = cap_commit(rig, observer, scope, cap);
    commit();
    scope_of(rig, scope).1
}

pub fn cap_commit(
    rig: &Rig,
    observer: &Observer,
    scope: ScopeId,
    cap: u64,
) -> impl FnOnce() + Send + 'static {
    let (mut record, version) = scope_of(rig, scope);
    record.budget = Budget::capped_at(Cost::from_billionths(cap));
    observer.cap(scope, version + 1, Cost::from_billionths(cap));
    let store = rig.worker_store();
    move || {
        let put = Transaction::new().put(Record::Scope(record), Expect::Version(version));
        assert_eq!(store.commit(put), Ok(()), "the fixture's commit of the cap");
    }
}

pub fn spend_of(rig: &Rig, scope: ScopeId) -> Option<(Spend, u64)> {
    let row = rig.observer().get(&Key::Spend(scope)).unwrap()?;
    let version = row.version();
    match row.into_record() {
        Record::Spend(spend) => Some((spend, version)),
        other => panic!("{other:?} under a spend key"),
    }
}

pub fn budget_note(rig: &Rig, scope: ScopeId, version: u64) -> Key {
    let onset = scope_of(rig, scope).0.created_at;
    let mut frame = vec![1];
    frame.extend_from_slice(&1u64.to_le_bytes());
    frame.push(4);
    frame.extend_from_slice(&17u64.to_le_bytes());
    frame.push(1);
    frame.extend_from_slice(&scope.to_bytes());
    frame.extend_from_slice(&8u64.to_le_bytes());
    frame.extend_from_slice(&version.to_le_bytes());
    let mut head = [0; 16];
    head.copy_from_slice(&ContentHash::of(&frame).as_bytes()[..16]);
    let id = NoteId::mint(onset, u128::from_be_bytes(head));
    Key::Note(id.expect("an onset inside the id range"))
}
