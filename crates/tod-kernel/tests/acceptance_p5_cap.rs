use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::record_store::{
    CommitError, DueIndex, Expect, Guard, InMemoryRecordStore, IndexEntry, PageLimit,
    PendingSummary, Record, RecordKind, RecordStore, Transaction, Versioned,
};
use tod_core::records::{
    Budget, CompartmentId, ContentHash, CorrelationId, Cost, DeliveryId, EffectKind, EventId,
    FencingToken, Hold, Key, Scope, ScopeId, Serves, SourceId, Spend, Task, TaskId, TaskState,
    Timestamp, WorkerId,
};
use tod_core::verbs::{EffectRequest, LEASE_TERM_MS, Lease};
use tod_kernel::{DenialKind, Kernel, KernelError};

mod support;

#[path = "support/p5.rs"]
mod p5;

use p5::{
    Observer, Worker, budget_note, cap_commit, new_scope, new_scope_in, scope_of, set_cap, spend_of,
};
use support::{Rig, Stream, assert_refused, snapshot, tod_seed, tracker};

const DENIED: KernelError = KernelError::Denied(DenialKind::Budget);
const TEXT: &str = "tod alert v1: budget";

fn cost(billionths: u64) -> Cost {
    Cost::from_billionths(billionths)
}

fn stream(label: &str) -> Stream {
    Stream::new(tod_seed(), label)
}

struct Case {
    rig: Rig,
    observer: Observer,
}

impl Case {
    fn new() -> Self {
        Self {
            rig: Rig::new(),
            observer: Observer::default(),
        }
    }

    fn worker(&self) -> Worker {
        Worker::new(&self.rig, &self.observer)
    }

    fn failing(&self) -> (Worker, Arc<AtomicBool>) {
        let failed = Arc::new(AtomicBool::new(false));
        let flag = failed.clone();
        let worker = Worker::with_blobs(&self.rig, &self.observer, |inner| {
            Arc::new(FailFirst {
                inner,
                failed: flag,
            })
        });
        (worker, failed)
    }

    fn counting(&self) -> (Worker, Arc<AtomicUsize>) {
        let puts = Arc::new(AtomicUsize::new(0));
        let count = puts.clone();
        let worker = Worker::with_blobs(&self.rig, &self.observer, |inner| {
            Arc::new(CountPuts { inner, puts: count })
        });
        (worker, puts)
    }

    fn spend(&self, scope: ScopeId) -> Spend {
        spend_of(&self.rig, scope)
            .expect("the scope's spend row stands")
            .0
    }

    fn sum(&self, scope: ScopeId) -> u64 {
        self.spend(scope)
            .sum()
            .expect("a sum inside the range")
            .billionths()
    }

    fn budget_notes(&self) -> Vec<Key> {
        let body = ContentHash::of(TEXT.as_bytes());
        let notes = self.rig.observer().scan(RecordKind::Note).unwrap();
        let notes = notes.into_iter().map(Versioned::into_record);
        notes
            .filter_map(|record| match record {
                Record::Note(note) if note.body == body => Some(Key::Note(note.id)),
                _ => None,
            })
            .collect()
    }

    fn text_in(&self, compartment: CompartmentId) -> Option<Vec<u8>> {
        let blobs = self.rig.ports.ports().blob_store;
        blobs
            .get(compartment, &ContentHash::of(TEXT.as_bytes()))
            .unwrap()
    }
}

fn pairs(holds: &[Hold]) -> Vec<(CorrelationId, u64)> {
    let pair = |hold: &Hold| (hold.correlation, hold.amount.billionths());
    holds.iter().map(pair).collect()
}

struct FailFirst {
    inner: Arc<dyn BlobStore>,
    failed: Arc<AtomicBool>,
}

impl BlobStore for FailFirst {
    fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
        if !self.failed.swap(true, Ordering::SeqCst) {
            return Err(PortError::new(
                PortErrorKind::Unavailable,
                "a scripted put failure",
            ));
        }
        self.inner.put(compartment, bytes)
    }

    fn get(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
    ) -> Result<Option<Vec<u8>>, PortError> {
        self.inner.get(compartment, hash)
    }
}

struct CountPuts {
    inner: Arc<dyn BlobStore>,
    puts: Arc<AtomicUsize>,
}

impl BlobStore for CountPuts {
    fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
        self.puts.fetch_add(1, Ordering::SeqCst);
        self.inner.put(compartment, bytes)
    }

    fn get(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
    ) -> Result<Option<Vec<u8>>, PortError> {
        self.inner.get(compartment, hash)
    }
}

/// `Raised::get` adds `offset` to the stored version for `key` so tests can exercise spend rows near `u64::MAX`.
/// A put for `key` with `Expect::Version(u64::MAX)` conflicts because a successful put would advance the shown
/// version past `u64::MAX`.
struct Raised {
    inner: InMemoryRecordStore,
    key: Key,
    offset: u64,
    tried: AtomicUsize,
}

impl Raised {
    fn at(rig: &Rig, key: Key, version: u64) -> Arc<Self> {
        let stored = rig.row(&key).version();
        Arc::new(Self {
            inner: rig.worker_store(),
            key,
            offset: version - stored,
            tried: AtomicUsize::new(0),
        })
    }

    fn version(&self) -> u64 {
        self.get(&self.key).unwrap().unwrap().version()
    }

    fn tried(&self) -> usize {
        self.tried.load(Ordering::SeqCst)
    }

    fn stored(&self, key: &Key, expect: Expect, put: bool) -> Expect {
        match expect {
            Expect::Version(version) if *key == self.key => {
                let below = version.checked_sub(self.offset);
                let below = below.filter(|_| !put || version < u64::MAX);
                Expect::Version(below.unwrap_or(u64::MAX))
            }
            expect => expect,
        }
    }
}

impl RecordStore for Raised {
    fn max_version(&self) -> u64 {
        self.inner.max_version()
    }

    fn now(&self) -> Result<Timestamp, PortError> {
        self.inner.now()
    }

    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
        let shown = |row: Versioned| {
            if row.record().key() != self.key {
                return row;
            }
            let version = row.version() + self.offset;
            Versioned::new(row.into_record(), version)
        };
        Ok(self.inner.get(key)?.map(shown))
    }

    fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
        panic!("a spend verb scans the {kind:?} records")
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
        self.tried.fetch_add(1, Ordering::SeqCst);
        let mut stored = Transaction::new();
        for guard in transaction.guards() {
            stored = match guard {
                Guard::Check(key, expect) => {
                    stored.check(key.clone(), self.stored(key, *expect, false))
                }
                Guard::Fence(task, token) => stored.fence(*task, *token),
            };
        }
        for put in transaction.puts() {
            let expect = self.stored(&put.key(), put.expect(), true);
            stored = stored.put(put.record().clone(), expect);
        }
        self.inner.commit(stored)
    }
}

fn near_the_ceiling(rig: &Rig, scope: ScopeId, version: u64) -> (Arc<Raised>, Kernel) {
    let store = Raised::at(rig, Key::Spend(scope), version);
    let mut ports = rig.ports.worker().ports();
    ports.record_store = store.clone();
    let kernel = Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap());
    (store, kernel)
}

fn first_attempt(store: &support::Hooked, from: usize) -> Result<(), CommitError> {
    let attempts = store.commit_attempts();
    attempts
        .get(from)
        .cloned()
        .expect("the verb attempted a commit")
}

struct Over {
    cap: u64,
    fill: u64,
    over: u64,
    extra: u64,
}

fn draw_over(draws: &mut Stream) -> Over {
    let cap = draws.between(10, 1_000);
    let fill = draws.between(1, cap - 1);
    let over = draws.between(cap - fill + 1, cap);
    let extra = draws.between(0, 1_000);
    Over {
        cap,
        fill,
        over,
        extra,
    }
}

fn race(case: &Case, (cap, amount_a, amount_b): (u64, u64, u64), present: bool) -> usize {
    let rig = &case.rig;
    let scope = new_scope(rig, &case.observer, cap);
    let (a, b) = (case.worker(), case.worker());
    let (lease_a, lease_b) = (a.lease(rig, scope), b.lease(rig, scope));
    let mut runs = 0;
    if present {
        let warm = rig.correlation();
        assert_eq!(a.kernel.reserve_spend(&lease_a, warm, cost(0)), Ok(()));
        assert_eq!(a.kernel.settle_spend(scope, warm, cost(0)), Ok(()));
        runs += 2;
    }
    let start = spend_of(rig, scope).map(|(_, version)| version);
    assert_eq!(start.is_some(), present, "the row stands at the start");
    let (id_a, id_b) = (rig.correlation(), rig.correlation());
    let (peer, lease) = (b.kernel.clone(), lease_b.clone());
    a.hooked().before_commit(move || {
        assert_eq!(peer.reserve_spend(&lease, id_b, cost(amount_b)), Ok(()));
    });
    a.store.clear();
    b.store.clear();
    let from = a.hooked().commit_attempts().len();
    let answer = a.kernel.reserve_spend(&lease_a, id_a, cost(amount_a));
    assert_eq!(
        answer,
        Err(DENIED),
        "A's next plan is refused beside B's hold"
    );
    let ran = a.hooked().ran().before_commit;
    assert_eq!(ran, 1, "the hook ran B's reservation");
    let key = Key::Spend(scope);
    let refused = Err(CommitError::Conflict(key.clone()));
    assert_eq!(
        first_attempt(a.hooked(), from),
        refused,
        "A's first commit is refused"
    );
    assert_eq!(pairs(&case.spend(scope).holds), [(id_b, amount_b)]);
    let after_b = Some(start.map_or(1, |version| version + 1));
    let rule = "each plan reads the row once";
    assert_eq!(a.store.reads_of(&key), [start, after_b], "{rule}");
    assert_eq!(b.store.reads_of(&key), [start], "{rule}");
    let expect = start.map_or(Expect::Absent, Expect::Version);
    let rule = "the applied put expects the version its read returned";
    assert_eq!(case.observer.last_expect(scope), Some(expect), "{rule}");
    let fence = Some((lease_b.task, lease_b.token));
    assert_eq!(
        case.observer.last_fence(scope),
        fence,
        "B's put carries B's fence"
    );
    assert_ne!(lease_a.task, lease_b.task, "two tasks share the scope");
    runs + 1
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Exit {
    Note,
    Fresh,
    Late,
    Held,
}

fn late_scope(case: &Case, cap: u64) -> ScopeId {
    let rig = &case.rig;
    let late = ScopeId::mint(rig.at(), rig.draw()).unwrap();
    let mut scope = rig.scope_record(late, None, &[late]);
    scope.created_at = Timestamp::from_millis(1 << 48);
    scope.budget = Budget::capped_at(cost(cap));
    rig.put(Record::Scope(scope));
    case.observer.cap(late, 1, cost(cap));
    late
}

fn exit_scope(case: &Case, cap: u64, exit: Exit) -> ScopeId {
    match exit {
        Exit::Late => late_scope(case, cap),
        Exit::Note | Exit::Fresh | Exit::Held => new_scope(&case.rig, &case.observer, cap),
    }
}

fn raised_between_reads(case: &Case, plan: &Over, peer: u64, exit: Exit) -> usize {
    let rig = &case.rig;
    let scope = exit_scope(case, plan.cap, exit);
    let ((a, failed), b) = (case.failing(), case.worker());
    let (lease_a, lease_b) = (a.lease(rig, scope), b.lease(rig, scope));
    let fill = a
        .kernel
        .reserve_spend(&lease_a, rig.correlation(), cost(plan.fill));
    assert_eq!(fill, Ok(()), "A fills the cap but for its room");
    if exit == Exit::Note {
        failed.store(true, Ordering::SeqCst);
        let refusal = a
            .kernel
            .reserve_spend(&lease_a, rig.correlation(), cost(plan.over));
        assert_eq!(refusal, Err(DENIED), "a first refusal records its note");
        failed.store(false, Ordering::SeqCst);
    }
    let version = scope_of(rig, scope).1;
    let room = plan.cap - plan.fill;
    let raised = plan.fill + peer + room + plan.extra;
    let commit = cap_commit(rig, &case.observer, scope, raised);
    let (other, id) = (b.kernel.clone(), rig.correlation());
    a.hooked().before_get(Key::Spend(scope), move || {
        commit();
        assert_eq!(other.reserve_spend(&lease_b, id, cost(peer)), Ok(()));
    });
    a.store.clear();
    let mine = rig.correlation();
    let answer = a.kernel.reserve_spend(&lease_a, mine, cost(room));
    let rule = "a refusal judged on a cap that moved before the spend read plans again";
    assert_eq!(answer, Ok(()), "{rule}");
    assert_eq!(a.hooked().ran().before_get, 1, "the hook raised the cap");
    let reads = a.store.reads_of(&Key::Scope(scope));
    let (was, now) = (Some(version), Some(version + 1));
    assert_eq!(
        reads,
        [was, now, now],
        "the refusal reads the scope row again"
    );
    let spend = a.store.reads_of(&Key::Spend(scope));
    assert_eq!(spend.len(), 2, "one spend read in each plan");
    let holds = pairs(&case.spend(scope).holds);
    assert_eq!(holds[1..], [(id, peer), (mine, room)], "the request holds");
    let put = failed.load(Ordering::SeqCst);
    assert_eq!(
        put,
        exit == Exit::Fresh,
        "only a first refusal tried its blob"
    );
    if exit != Exit::Late {
        let note = rig.observer().get(&budget_note(rig, scope, version + 1));
        assert_eq!(
            note.map(|row| row.is_some()),
            Ok(false),
            "no note for the raise"
        );
    }
    3
}

fn lost_between_reads(case: &Case, plan: &Over, exit: Exit) -> usize {
    let rig = &case.rig;
    let scope = exit_scope(case, plan.cap, exit);
    let (w, peer) = (case.worker(), case.worker());
    let lease = w.lease(rig, scope);
    let filled = rig.correlation();
    let fill = w.kernel.reserve_spend(&lease, filled, cost(plan.fill));
    assert_eq!(fill, Ok(()), "the fill fits");
    if exit == Exit::Note {
        let refusal = w
            .kernel
            .reserve_spend(&lease, rig.correlation(), cost(plan.over));
        assert_eq!(refusal, Err(DENIED), "a first refusal records its note");
    }
    let before = spend_of(rig, scope);
    let (other, task, clock) = (peer.kernel.clone(), lease.task, rig.worker_store());
    w.hooked()
        .before_get(Key::Spend(scope), move || match exit {
            Exit::Late => {
                clock.advance(LEASE_TERM_MS + 1);
                assert!(other.claim(task).is_ok(), "a claim past the expiry");
            }
            Exit::Note | Exit::Fresh | Exit::Held => assert_eq!(other.cancel_task(task), Ok(())),
        });
    let id = match exit {
        Exit::Held => filled,
        Exit::Note | Exit::Fresh | Exit::Late => rig.correlation(),
    };
    let answer = w.kernel.reserve_spend(&lease, id, cost(plan.over));
    let want = match exit {
        Exit::Late => KernelError::LeaseLost,
        Exit::Note | Exit::Fresh | Exit::Held => KernelError::TaskCancelled,
    };
    let rule = "a refusal judged on a task that moved before the spend read plans again";
    assert_eq!(answer, Err(want), "{rule}");
    assert_eq!(w.hooked().ran().before_get, 1, "the hook moved the task");
    assert_eq!(
        spend_of(rig, scope),
        before,
        "the stale caller writes no hold"
    );
    1
}

fn refusals_race_for_one_note(case: &Case, plan: &Over) -> usize {
    let rig = &case.rig;
    let scope = new_scope(rig, &case.observer, plan.cap);
    let (a, b) = (case.worker(), case.worker());
    let (lease_a, lease_b) = (a.lease(rig, scope), b.lease(rig, scope));
    let fill = a
        .kernel
        .reserve_spend(&lease_a, rig.correlation(), cost(plan.fill));
    assert_eq!(fill, Ok(()), "A fills the cap but for its room");
    let note = budget_note(rig, scope, scope_of(rig, scope).1);
    let (peer, id, over) = (b.kernel.clone(), rig.correlation(), cost(plan.over));
    a.hooked().before_commit(move || {
        assert_eq!(peer.reserve_spend(&lease_b, id, over), Err(DENIED));
    });
    let (from, notes) = (a.hooked().commit_attempts().len(), case.observer.notes());
    let answer = a.kernel.reserve_spend(&lease_a, rig.correlation(), over);
    assert_eq!(answer, Err(DENIED), "A's next plan finds B's note");
    assert_eq!(
        a.hooked().ran().before_commit,
        1,
        "the hook ran B's refusal"
    );
    let attempts = a.hooked().commit_attempts()[from..].to_vec();
    let rule = "A's one commit attempt meets B's note";
    assert_eq!(
        attempts,
        [Err(CommitError::Conflict(note.clone()))],
        "{rule}"
    );
    assert_eq!(rig.row(&note).version(), 1, "one note stands");
    assert_eq!(case.observer.notes(), notes + 1, "one note commit applied");
    assert_eq!(case.spend(scope).holds.len(), 1, "no hold is added");
    1
}

fn raised_before_note(case: &Case, plan: &Over, moved: u64) -> usize {
    let rig = &case.rig;
    let scope = new_scope(rig, &case.observer, plan.cap);
    let w = case.worker();
    let lease = w.lease(rig, scope);
    let fill = w
        .kernel
        .reserve_spend(&lease, rig.correlation(), cost(plan.fill));
    assert_eq!(fill, Ok(()), "the fill fits");
    let version = scope_of(rig, scope).1;
    let raised = plan.fill + plan.over + plan.extra;
    let commit = cap_commit(rig, &case.observer, scope, raised);
    let clock = rig.worker_store();
    w.hooked().before_commit(move || {
        clock.advance(moved);
        commit();
    });
    let from = w.hooked().commit_attempts().len();
    let id = rig.correlation();
    let answer = w.kernel.reserve_spend(&lease, id, cost(plan.over));
    assert_eq!(answer, Ok(()), "the next plan reads the raised cap");
    assert_eq!(w.hooked().ran().before_commit, 1, "the hook raised the cap");
    let refused = Err(CommitError::Conflict(Key::Scope(scope)));
    let rule = "the note's commit checks the scope row";
    assert_eq!(first_attempt(w.hooked(), from), refused, "{rule}");
    let note = rig.observer().get(&budget_note(rig, scope, version));
    assert_eq!(
        note.map(|row| row.is_some()),
        Ok(false),
        "no note for the old version"
    );
    let holds = case.spend(scope).holds;
    assert_eq!(pairs(&holds)[1..], [(id, plan.over)]);
    let now = rig.observer().now().unwrap();
    let rule = "the hold takes the store's time of the plan that committed it";
    assert_eq!(holds[1].reserved_at, now, "{rule}");
    assert!(
        holds[0].reserved_at < now,
        "the hook moved the store's time"
    );
    2
}

fn renewed_before_commit(case: &Case, amount: u64) -> usize {
    let rig = &case.rig;
    let scope = new_scope(rig, &case.observer, amount);
    let (w, peer) = (case.worker(), case.worker());
    let lease = w.lease(rig, scope);
    let (before, renewing) = (rig.task(lease.task), lease.clone());
    let other = peer.kernel.clone();
    let renew = move || {
        let renewed = other.renew(&renewing).expect("the lease renews");
        assert_eq!(renewed.token, renewing.token, "a renewal keeps the token");
    };
    w.hooked().before_get(Key::Scope(scope), renew.clone());
    w.hooked().before_commit(renew);
    let from = w.hooked().commit_attempts().len();
    let answer = w
        .kernel
        .reserve_spend(&lease, rig.correlation(), cost(amount));
    assert_eq!(answer, Ok(()), "a renewal beside a reservation");
    assert_eq!(w.hooked().ran().before_get, 1);
    assert_eq!(w.store.reads_of(&Key::Spend(scope)), [None]);
    assert_eq!(
        w.hooked().ran().before_commit,
        1,
        "the hook renewed the lease"
    );
    let rule = "the reservation checks no task version";
    assert_eq!(first_attempt(w.hooked(), from), Ok(()), "{rule}");
    let after = rig.task(lease.task);
    assert!(after.1 > before.1, "the renewal moved the task row");
    assert_eq!(after.0.fencing_token, before.0.fencing_token);
    1
}

fn refused_through_failing(case: &Case, scope: ScopeId, amounts: &[u64], want: &KernelError) {
    refused_under(case, failing_lease(case, scope), amounts, want);
}

/// A failing worker of `case` with a lease on a new task of `scope`.
fn failing_lease(case: &Case, scope: ScopeId) -> (Worker, Arc<AtomicBool>, Lease) {
    let (fresh, failed) = case.failing();
    let lease = fresh.lease(&case.rig, scope);
    (fresh, failed, lease)
}

fn refused_under(
    case: &Case,
    (fresh, failed, lease): (Worker, Arc<AtomicBool>, Lease),
    amounts: &[u64],
    want: &KernelError,
) {
    let rig = &case.rig;
    let (caller, tried) = (
        fresh.hooked().records(),
        fresh.hooked().commit_attempts().len(),
    );
    for &amount in amounts {
        let call = || {
            fresh
                .kernel
                .reserve_spend(&lease, rig.correlation(), cost(amount))
        };
        assert_refused(rig.observer(), caller, &rig.destination, want.clone(), call);
    }
    assert!(!failed.load(Ordering::SeqCst), "the refusal puts no blob");
    let attempts = fresh.hooked().commit_attempts().len();
    assert_eq!(attempts, tried, "the refusal attempts no commit");
}

mod acceptance {
    mod p5 {
        use super::super::*;

        #[test]
        fn cap_holds_with_holds_in_flight_on_two_workers() {
            let mut draws = stream("cap_holds_with_holds_in_flight_on_two_workers");
            let unit = draws.between(1, 1_000);
            let fits = draws.between(4, 8);
            let cap = unit * fits + draws.between(0, unit - 1);
            let mut amounts = vec![draws.between(unit, 2 * unit)];
            let mut sum = amounts[0];
            while sum + 2 * unit <= cap {
                let amount = draws.between(unit, 2 * unit);
                sum += amount;
                amounts.push(amount);
            }
            let room = cap - sum;
            let refused = draws.between(room + 1, room + amounts[0]);
            let mut order: Vec<usize> = (0..amounts.len()).collect();
            draws.shuffle(&mut order);
            let charges: Vec<u64> = order
                .iter()
                .map(|&n| draws.between(0, amounts[n]))
                .collect();

            let case = Case::new();
            let rig = &case.rig;
            let scope = new_scope(rig, &case.observer, cap);
            let (a, b) = (case.worker(), case.worker());
            let (lease_a, lease_b) = (a.lease(rig, scope), b.lease(rig, scope));
            let mut ids: Vec<CorrelationId> = amounts.iter().map(|_| rig.correlation()).collect();
            ids.reverse();
            let held: Vec<(CorrelationId, u64)> = ids.into_iter().zip(amounts).collect();
            let rule = "a later reservation's id sorts before an earlier one's";
            assert!(held[1].0 < held[0].0, "{rule}");
            let answer = a.kernel.reserve_spend(&lease_a, held[0].0, cost(held[0].1));
            assert_eq!(answer, Ok(()), "A reserves and does not settle");
            for &(id, amount) in &held[1..] {
                let answer = b.kernel.reserve_spend(&lease_b, id, cost(amount));
                assert_eq!(answer, Ok(()), "B's request fits beside A's hold");
            }
            let before = case.spend(scope);
            assert!(before.holds.len() > 1, "B holds a hold beside A's");
            let answer = b
                .kernel
                .reserve_spend(&lease_b, rig.correlation(), cost(refused));
            assert_eq!(
                answer,
                Err(DENIED),
                "B's request fits only without A's hold"
            );
            let rule = "A's hold and B's holds stand in commit order";
            assert_eq!(pairs(&before.holds), held, "{rule}");
            assert_eq!(case.spend(scope), before, "the refusal puts no hold");
            for (n, (&at, &charge)) in order.iter().zip(&charges).enumerate() {
                let settler = if n % 2 == 0 { &a } else { &b };
                let id = held[at].0;
                assert_eq!(settler.kernel.settle_spend(scope, id, cost(charge)), Ok(()));
            }
            let end = case.spend(scope);
            assert!(end.holds.is_empty(), "every hold is settled");
            assert_eq!(
                end.settled,
                cost(charges.iter().sum()),
                "settled is the sum of the charges"
            );
            assert_eq!(case.observer.runs(), 2 * held.len());
        }

        #[test]
        fn racing_reserves_are_ordered_by_the_row() {
            let mut draws = stream("racing_reserves_are_ordered_by_the_row");
            let mut pair = || {
                let cap = draws.between(2, 1_000);
                let amount_a = draws.between(cap / 2 + 1, cap);
                (cap, amount_a, draws.between(cap - amount_a + 1, cap))
            };
            let (present, absent) = (pair(), pair());
            let exits = [Exit::Note, Exit::Fresh, Exit::Late];
            let between = exits.map(|exit| (draw_over(&mut draws), draws.between(1, 1_000), exit));
            let lost = [Exit::Note, Exit::Late].map(|exit| (draw_over(&mut draws), exit));
            let (before_note, renewal) = (draw_over(&mut draws), draws.between(0, 1_000));
            let one_note = draw_over(&mut draws);
            let moved = draws.between(1, 1_000);
            let held = draw_over(&mut draws);

            let case = Case::new();
            let mut runs = race(&case, present, true) + race(&case, absent, false);
            for (plan, peer, exit) in &between {
                runs += raised_between_reads(&case, plan, *peer, *exit);
            }
            for (plan, exit) in &lost {
                runs += lost_between_reads(&case, plan, *exit);
            }
            runs += raised_before_note(&case, &before_note, moved)
                + renewed_before_commit(&case, renewal)
                + refusals_race_for_one_note(&case, &one_note)
                + lost_between_reads(&case, &held, Exit::Held);
            assert_eq!(case.observer.runs(), runs);
        }

        #[test]
        fn racing_reserves_refuse_a_cap_raised_after_park() {
            use tod_core::verbs::{Step, StepEnd};

            let amount = stream("racing_reserves_refuse_a_cap_raised_after_park").between(1, 1_000);
            let case = Case::new();
            let rig = &case.rig;
            let scope = new_scope(rig, &case.observer, 0);
            let (worker, peer) = (case.worker(), case.worker());
            let lease = worker.lease(rig, scope);
            let parking = lease.clone();
            let wait = support::wait_on(rig.correlation(), rig.at().as_millis() + 1_000);
            let raise = cap_commit(rig, &case.observer, scope, amount);
            worker.hooked().before_get(Key::Scope(scope), move || {
                let step = Step::new(vec![], vec![wait], vec![], StepEnd::Park);
                peer.kernel.commit_step(&parking, step).unwrap();
                raise();
            });

            let answer = worker
                .kernel
                .reserve_spend(&lease, rig.correlation(), cost(amount));
            let (parked, _) = rig.task(lease.task);
            assert_eq!(parked.state, TaskState::Waiting);
            assert_eq!(parked.fencing_token, lease.token);
            assert_eq!(scope_of(rig, scope).0.budget.cap(), cost(amount));
            assert_eq!(answer, Err(KernelError::IllegalTransition));
            assert!(spend_of(rig, scope).is_none());
        }

        #[test]
        fn over_cap_is_refused_and_puts_no_hold() {
            let mut draws = stream("over_cap_is_refused_and_puts_no_hold");
            let cap = draws.between(1, 1_000);
            let over = cost(draws.between(cap + 1, 2 * cap));
            let fit = draws.between(1, cap);
            let room = draws.between(2, 1_000);
            let dead = draws.between(1, room - 1);
            let expiry = draws.between(LEASE_TERM_MS + 1, 1 << 40);

            let case = Case::new();
            let rig = &case.rig;
            let first = new_scope(rig, &case.observer, cap);
            let w = case.worker();
            let lease = w.lease(rig, first);
            let (before, log) = (snapshot(rig.observer()), rig.destination.log());
            let answer = w.kernel.reserve_spend(&lease, rig.correlation(), over);
            assert_eq!(answer, Err(DENIED), "a first request above the cap");
            assert_eq!(
                rig.destination.log(),
                log,
                "a refusal reaches no destination"
            );
            let after = snapshot(rig.observer());
            let added: Vec<Key> = after
                .iter()
                .filter(|row| !before.contains(row))
                .map(|row| row.record().key())
                .collect();
            let note = budget_note(rig, first, scope_of(rig, first).1);
            assert_eq!(added, [note], "the refusal adds its note alone");
            assert_eq!(
                after.len(),
                before.len() + 1,
                "every other row stands equal"
            );
            assert_eq!(spend_of(rig, first), None, "no Spend row stands");

            let second = new_scope(rig, &case.observer, cap);
            let lease = w.lease(rig, second);
            assert_eq!(
                w.kernel.reserve_spend(&lease, rig.correlation(), cost(fit)),
                Ok(())
            );
            let over = cost(cap - fit + 1);
            let answer = w.kernel.reserve_spend(&lease, rig.correlation(), over);
            assert_eq!(answer, Err(DENIED), "the next request is refused");
            let named = snapshot(rig.observer())
                .iter()
                .any(|row| match row.record() {
                    Record::Spend(spend) => spend.scope == second,
                    _ => false,
                });
            assert!(
                named,
                "the helper's snapshot holds the second scope's Spend row"
            );
            refused_through_failing(&case, second, &[over.billionths()], &DENIED);

            let third = new_scope(rig, &case.observer, room);
            let dying = case.worker();
            let lease = dying.lease(rig, third);
            let dead_id = rig.correlation();
            assert_eq!(
                dying.kernel.reserve_spend(&lease, dead_id, cost(dead)),
                Ok(())
            );
            let handle = dying.hooked().records();
            handle.kill_after(handle.commits());
            let empty = Transaction::new();
            assert_eq!(handle.commit(empty), Err(CommitError::Unavailable));
            assert!(handle.killed(), "the reserving worker's handle is killed");
            let standing = case.spend(third).holds;
            rig.observer().advance(expiry);
            let taker = case.worker();
            let taken = taker
                .kernel
                .claim(lease.task)
                .expect("a claim past the expiry");
            assert!(taken.token > lease.token, "the claim raises the token");
            let past = cost(room - dead + 1);
            let answer = taker.kernel.reserve_spend(&taken, rig.correlation(), past);
            assert_eq!(answer, Err(DENIED), "the dead hold still counts");
            let exact = rig.correlation();
            let answer = taker.kernel.reserve_spend(&taken, exact, cost(room - dead));
            assert_eq!(answer, Ok(()), "a request of exactly the room is admitted");
            let holds = case.spend(third).holds;
            assert_eq!(
                holds[..1],
                standing[..],
                "the dead hold keeps its amount and time"
            );
            assert_eq!(pairs(&holds), [(dead_id, dead), (exact, room - dead)]);

            let fourth = new_scope(rig, &case.observer, 1_000);
            let (racer, thief) = (case.worker(), case.worker());
            let raced = racer.lease(rig, fourth);
            let (peer, clock, task) = (thief.kernel.clone(), rig.worker_store(), raced.task);
            racer.hooked().before_commit(move || {
                clock.advance(LEASE_TERM_MS + 1);
                assert!(peer.claim(task).is_ok(), "a claim lands before the commit");
            });
            let from = racer.hooked().commit_attempts().len();
            let answer = racer
                .kernel
                .reserve_spend(&raced, rig.correlation(), cost(1));
            assert_eq!(
                answer,
                Err(KernelError::LeaseLost),
                "the fence refuses the commit"
            );
            let fenced = Err(CommitError::Fenced(raced.task));
            let rule = "the store's fence answers";
            assert_eq!(first_attempt(racer.hooked(), from), fenced, "{rule}");
            let ran = racer.hooked().ran().before_commit;
            assert_eq!(ran, 1, "the hook ran the claim");
            assert_eq!(
                spend_of(rig, fourth),
                None,
                "the fenced commit puts no hold"
            );

            let fifth = new_scope(rig, &case.observer, cap);
            let (racer, thief) = (case.worker(), case.worker());
            let raced = racer.lease(rig, fifth);
            let (peer, clock, task) = (thief.kernel.clone(), rig.worker_store(), raced.task);
            racer.hooked().before_commit(move || {
                clock.advance(LEASE_TERM_MS + 1);
                assert!(peer.claim(task).is_ok(), "a claim lands before the commit");
            });
            let from = racer.hooked().commit_attempts().len();
            let answer = racer
                .kernel
                .reserve_spend(&raced, rig.correlation(), cost(cap + 1));
            let rule = "the fence refuses the note's commit";
            assert_eq!(answer, Err(KernelError::LeaseLost), "{rule}");
            let fenced = Err(CommitError::Fenced(raced.task));
            assert_eq!(first_attempt(racer.hooked(), from), fenced, "{rule}");
            let ran = racer.hooked().ran().before_commit;
            assert_eq!(ran, 1, "the hook ran the claim");
            let note = budget_note(rig, fifth, scope_of(rig, fifth).1);
            let note = rig.observer().get(&note).map(|row| row.is_some());
            assert_eq!(note, Ok(false), "a stale owner's refusal records no note");

            let late = ScopeId::mint(rig.at(), rig.draw()).unwrap();
            let mut scope = rig.scope_record(late, None, &[late]);
            scope.created_at = Timestamp::from_millis(1 << 48);
            rig.put(Record::Scope(scope));
            refused_through_failing(&case, late, &[2], &KernelError::OutOfRange);
            assert_eq!(
                case.text_in(CompartmentId::of(late)),
                None,
                "no text stands"
            );

            let bent = ScopeId::mint(rig.at(), rig.draw()).unwrap();
            let mut scope = rig.scope_record(bent, None, &[bent]);
            scope.scope = late;
            assert!(!scope.is_well_formed(), "the row names another scope");
            rig.put(Record::Scope(scope));
            refused_through_failing(&case, bent, &[0, 2], &KernelError::Unavailable);
            assert_eq!(
                spend_of(rig, bent),
                None,
                "an ill-formed scope gains no row"
            );

            let store = ScopeId::STORE;
            let w = case.worker();
            let lease = w.lease(rig, store);
            let leased = failing_lease(&case, store);
            let mut forged = Scope::store(rig.at());
            forged.budget = Budget::capped_at(cost(1_000));
            rig.put(Record::Scope(forged));
            refused_under(&case, leased, &[0, 2], &KernelError::Unavailable);
            assert_eq!(
                spend_of(rig, store),
                None,
                "a forged store scope gains no row"
            );
            rig.put(Record::Scope(Scope::store(rig.at())));
            case.observer.cap(store, scope_of(rig, store).1, cost(0));
            let zero = w.kernel.reserve_spend(&lease, rig.correlation(), cost(0));
            assert_eq!(
                zero,
                Ok(()),
                "the canonical store scope admits a zero amount"
            );
            let answer = w.kernel.reserve_spend(&lease, rig.correlation(), cost(1));
            assert_eq!(answer, Err(DENIED), "and refuses any other");

            let mut paused = Scope::store(rig.at());
            paused.paused_at = Some(rig.at());
            rig.put(Record::Scope(paused));
            case.observer.cap(store, scope_of(rig, store).1, cost(0));
            let id = rig.correlation();
            let zero = w.kernel.reserve_spend(&lease, id, cost(0));
            let rule = "a paused store row keeps the store's shape and its cap";
            assert_eq!(zero, Ok(()), "{rule}");
            let answer = w.kernel.reserve_spend(&lease, rig.correlation(), cost(1));
            assert_eq!(answer, Err(DENIED), "{rule}");
            let held = case.spend(store).holds.len();
            assert_eq!(w.kernel.settle_spend(store, id, cost(0)), Ok(()));
            let rule = "a settle reads no pause";
            assert_eq!(case.spend(store).holds.len() + 1, held, "{rule}");
            let beside = taker
                .kernel
                .reserve_spend(&taken, rig.correlation(), cost(0));
            assert_eq!(
                beside,
                Ok(()),
                "a reservation of another scope reads no pause"
            );
            assert_eq!(case.observer.runs(), 7);
        }

        #[test]
        fn a_settled_charge_counts_against_the_cap() {
            let mut draws = stream("a_settled_charge_counts_against_the_cap");
            let cap = draws.between(10, 1_000);
            let charged = draws.between(1, cap - 2);
            let held = draws.between(1, cap - charged - 1);
            let reserved = draws.between(charged, cap);

            let case = Case::new();
            let rig = &case.rig;
            let mut runs = 0;
            for (cap, reserved, charged, held) in [(10, 8, 8, 1), (cap, reserved, charged, held)] {
                let room = cap - charged - held;
                let rule = "the refused request fits the cap beside the hold alone";
                assert!(held + room < cap, "{rule}");
                let scope = new_scope(rig, &case.observer, cap);
                let w = case.worker();
                let lease = w.lease(rig, scope);
                let reserve = |id, amount| w.kernel.reserve_spend(&lease, id, cost(amount));
                let (first, standing) = (rig.correlation(), rig.correlation());
                assert_eq!(reserve(first, reserved), Ok(()), "the first request fits");
                assert_eq!(w.kernel.settle_spend(scope, first, cost(charged)), Ok(()));
                assert_eq!(reserve(standing, held), Ok(()), "a hold beside the charge");
                let before = spend_of(rig, scope).expect("the row stands");
                let rule = "the row holds the settled charge and one hold";
                assert_eq!(before.0.settled, cost(charged), "{rule}");
                assert_eq!(pairs(&before.0.holds), [(standing, held)], "{rule}");
                let over = reserve(rig.correlation(), room + 1);
                let rule = "the settled charge, the hold and the request pass the cap";
                assert_eq!(over, Err(DENIED), "{rule}");
                assert_eq!(
                    spend_of(rig, scope),
                    Some(before),
                    "the refusal puts no hold"
                );
                let fits = rig.correlation();
                let rule = "a request of exactly the room is admitted";
                assert_eq!(reserve(fits, room), Ok(()), "{rule}");
                let row = case.spend(scope);
                assert_eq!(row.settled, cost(charged), "a reservation settles nothing");
                assert_eq!(
                    pairs(&row.holds),
                    [(standing, held), (fits, room)],
                    "{rule}"
                );
                runs += 4;
            }
            assert_eq!(case.observer.runs(), runs);
        }

        #[test]
        fn moving_a_scope_preserves_the_old_ledger_and_refuses_new_holds() {
            let mut draws = stream("moving_a_scope_preserves_the_old_ledger_and_refuses_new_holds");
            let cap = draws.between(2, 1_000);
            let amount = draws.between(1, cap - 1);
            let charge = draws.between(0, amount);
            let case = Case::new();
            let rig = &case.rig;
            let scope = new_scope(rig, &case.observer, cap);
            let worker = case.worker();
            let lease = worker.lease(rig, scope);
            let held = rig.correlation();
            assert_eq!(
                worker.kernel.reserve_spend(&lease, held, cost(amount)),
                Ok(())
            );
            let before = spend_of(rig, scope).unwrap();

            let (mut moved, version) = scope_of(rig, scope);
            moved.compartment = CompartmentId::of(ScopeId::mint(rig.at(), rig.draw()).unwrap());
            assert_ne!(moved.compartment, before.0.compartment);
            case.observer.cap(scope, version + 1, moved.budget.cap());
            rig.put(Record::Scope(moved));

            refused_through_failing(&case, scope, &[1, cap], &KernelError::Unavailable);
            assert_eq!(spend_of(rig, scope).unwrap(), before);
            assert_eq!(
                worker.kernel.settle_spend(scope, held, cost(charge)),
                Ok(())
            );
            let settled = case.spend(scope);
            assert_eq!(settled.compartment, before.0.compartment);
            assert_eq!(settled.settled, cost(charge));
            assert!(settled.holds.is_empty());
        }

        #[test]
        fn settle_charges_the_answer_and_an_unknown_outcome_in_full() {
            let mut draws = stream("settle_charges_the_answer_and_an_unknown_outcome_in_full");
            let cap = draws.between(1_000, 1_000_000);
            let mut quarter = |low| draws.between(low, cap / 4);
            let (first, second, third, fourth) = (quarter(2), quarter(1), quarter(1), quarter(0));
            let (raced, beside) = (quarter(1), quarter(1));
            let (lost, exhausted) = (quarter(1), quarter(1));
            let below = draws.between(0, first - 1);
            let lost_charge = draws.between(1, lost);
            let charge = draws.between(0, third);
            let raced_charge = draws.between(0, raced);
            let aged = draws.between(1, 1_000);
            let excess = draws.between(1, cap);

            let case = Case::new();
            let rig = &case.rig;
            let own = CompartmentId::of(ScopeId::mint(rig.at(), rig.draw()).unwrap());
            let scope = new_scope_in(rig, &case.observer, cap, Some(own));
            rig.observer().advance(aged);
            let (w, other) = (case.worker(), case.worker());
            let lease = w.lease(rig, scope);
            let reserve = |id, amount| {
                assert_eq!(w.kernel.reserve_spend(&lease, id, cost(amount)), Ok(()));
            };
            let one = rig.correlation();
            reserve(one, first);
            let (row, now) = (case.spend(scope), rig.observer().now().unwrap());
            assert_eq!(
                row.compartment, own,
                "the row takes the scope row's compartment"
            );
            assert_ne!(
                own,
                rig.task(lease.task).0.compartment,
                "the task's differs"
            );
            assert_eq!(row.created_at, now, "the row's time is the store's");
            let made = scope_of(rig, scope).0.created_at;
            assert_ne!(now, made, "the store's time passed the scope row's");
            assert_eq!(
                row.holds[0].reserved_at, now,
                "the hold's time is the store's"
            );
            let sum = case.sum(scope);
            assert_eq!(w.kernel.settle_spend(scope, one, cost(below)), Ok(()));
            assert_eq!(
                case.sum(scope),
                sum - first + below,
                "a charge below its hold"
            );
            let two = rig.correlation();
            reserve(two, second);
            let sum = case.sum(scope);
            assert_eq!(w.kernel.settle_spend(scope, two, cost(second)), Ok(()));
            assert_eq!(
                case.sum(scope),
                sum,
                "a charge of the hold's amount keeps the sum"
            );

            let (commits, row) = (w.commits(), spend_of(rig, scope));
            let bare = new_scope(rig, &case.observer, cap);
            let settles = [
                (scope, two, second),
                (scope, rig.correlation(), 1),
                (bare, rig.correlation(), 1),
            ];
            for (at, id, charge) in settles {
                assert_eq!(w.kernel.settle_spend(at, id, cost(charge)), Ok(()));
            }
            assert_eq!(
                w.commits(),
                commits,
                "a settle that finds no hold commits nothing"
            );
            assert_eq!(spend_of(rig, scope), row, "the row keeps its version");
            assert_eq!(spend_of(rig, bare), None, "an absent row stays absent");

            let three = rig.correlation();
            assert_eq!(w.kernel.reserve_spend(&lease, three, cost(third)), Ok(()));
            let elsewhere = new_scope(rig, &case.observer, cap);
            let there = other.lease(rig, elsewhere);
            let answer = other
                .kernel
                .reserve_spend(&there, rig.correlation(), cost(1));
            assert_eq!(answer, Ok(()), "another scope's row stands");
            let rows = || (spend_of(rig, scope), spend_of(rig, elsewhere));
            let (before, commits) = (rows(), w.commits());
            assert_eq!(w.kernel.settle_spend(elsewhere, three, cost(1)), Ok(()));
            let rule = "a hold of another scope's row is no hold of this one";
            assert_eq!((rows(), w.commits()), (before, commits), "{rule}");
            rig.observer().advance(LEASE_TERM_MS + 1);
            let taken = other
                .kernel
                .claim(lease.task)
                .expect("a claim past the expiry");
            assert!(
                taken.token > lease.token,
                "the second claim raises the token"
            );
            let settled = case.spend(scope).settled;
            assert_eq!(w.kernel.settle_spend(scope, three, cost(charge)), Ok(()));
            let after = case.spend(scope);
            assert!(
                after.holds.is_empty(),
                "the first handle's settle removes its hold"
            );
            assert_eq!(after.settled.billionths(), settled.billionths() + charge);

            let four = rig.correlation();
            assert_eq!(
                other.kernel.reserve_spend(&taken, four, cost(fourth)),
                Ok(())
            );
            let call = || other.kernel.reserve_spend(&taken, four, cost(fourth));
            let (caller, want) = (other.hooked().records(), KernelError::IllegalTransition);
            assert_refused(rig.observer(), caller, &rig.destination, want, call);
            let call = || other.kernel.reserve_spend(&taken, four, cost(cap + 1));
            let want = KernelError::IllegalTransition;
            assert_refused(rig.observer(), caller, &rig.destination, want, call);

            let (settler, peer) = (case.worker(), case.worker());
            let contested = new_scope(rig, &case.observer, cap);
            let (mine, theirs) = (settler.lease(rig, contested), peer.lease(rig, contested));
            let (five, six) = (rig.correlation(), rig.correlation());
            let fill = settler.kernel.reserve_spend(&mine, five, cost(raced));
            assert_eq!(fill, Ok(()), "the settler's hold");
            let (version, settled) = (
                spend_of(rig, contested).unwrap().1,
                case.spend(contested).settled,
            );
            let racer = peer.kernel.clone();
            settler.hooked().before_commit(move || {
                assert_eq!(racer.reserve_spend(&theirs, six, cost(beside)), Ok(()));
            });
            settler.store.clear();
            let from = settler.hooked().commit_attempts().len();
            let answer = settler
                .kernel
                .settle_spend(contested, five, cost(raced_charge));
            assert_eq!(answer, Ok(()), "the settle plans again and applies");
            assert_eq!(
                settler.hooked().ran().before_commit,
                1,
                "the hook reserved beside"
            );
            let refused = Err(CommitError::Conflict(Key::Spend(contested)));
            assert_eq!(
                first_attempt(settler.hooked(), from),
                refused,
                "the put's version"
            );
            let reads = settler.store.reads_of(&Key::Spend(contested));
            let rule = "each plan reads the row once";
            assert_eq!(reads, [Some(version), Some(version + 1)], "{rule}");
            let end = case.spend(contested);
            assert_eq!(pairs(&end.holds), [(six, beside)], "the peer's hold stands");
            let charged = settled.billionths() + raced_charge;
            assert_eq!(end.settled.billionths(), charged, "the charge lands once");

            let full = new_scope(rig, &case.observer, cap);
            let seven = rig.correlation();
            let mut row = Spend::new(full, CompartmentId::of(full), rig.at());
            row.settled = cost(u64::MAX);
            row.holds = vec![Hold::new(seven, cost(1), rig.at())];
            rig.put(Record::Spend(row));
            let call = || settler.kernel.settle_spend(full, seven, cost(1));
            let (caller, want) = (settler.hooked().records(), KernelError::OutOfRange);
            assert_refused(rig.observer(), caller, &rig.destination, want, call);
            let version = spend_of(rig, full).unwrap().1;
            let unwatched = rig.kernel.settle_spend(full, seven, cost(0));
            assert_eq!(
                unwatched,
                Ok(()),
                "a zero charge fits beside a full settled sum"
            );
            let (row, now) = spend_of(rig, full).unwrap();
            assert!(row.holds.is_empty(), "the zero charge removes the hold");
            assert_eq!((row.settled, now), (cost(u64::MAX), version + 1));

            let above = new_scope(rig, &case.observer, cap);
            let ten = rig.correlation();
            let mut row = Spend::new(above, CompartmentId::of(above), rig.at());
            row.settled = cost(first);
            row.holds = vec![Hold::new(ten, cost(second), rig.at())];
            rig.put(Record::Spend(row));
            let whole = rig.kernel.settle_spend(above, ten, cost(second + excess));
            assert_eq!(whole, Ok(()), "a charge above its hold settles");
            let row = case.spend(above);
            assert!(row.holds.is_empty(), "the charge removes its hold");
            let rule = "a charge above its hold is recorded whole";
            assert_eq!(row.settled, cost(first + second + excess), "{rule}");

            let (keeper, filler) = (case.worker(), case.worker());
            let kept = new_scope(rig, &case.observer, cap);
            let (mine, theirs) = (keeper.lease(rig, kept), filler.lease(rig, kept));
            let (eight, nine) = (rig.correlation(), rig.correlation());
            assert_eq!(
                keeper.kernel.reserve_spend(&mine, eight, cost(lost)),
                Ok(())
            );
            assert_eq!(
                keeper.kernel.reserve_spend(&mine, nine, cost(exhausted)),
                Ok(())
            );
            keeper.store.lose_next_reply();
            let answer = keeper.kernel.settle_spend(kept, eight, cost(lost_charge));
            assert_eq!(answer, Err(KernelError::Unavailable), "the reply is lost");
            let (row, version) = spend_of(rig, kept).unwrap();
            assert_eq!(pairs(&row.holds), [(nine, exhausted)], "the settle applied");
            assert_eq!(row.settled, cost(lost_charge));
            let tried = keeper.hooked().commit_attempts().len();
            let repeat = keeper.kernel.settle_spend(kept, eight, cost(lost_charge));
            assert_eq!(repeat, Ok(()), "the repeat finds no hold");
            let rule = "the repeat commits nothing";
            assert_eq!(keeper.hooked().commit_attempts().len(), tried, "{rule}");
            assert_eq!(spend_of(rig, kept).unwrap(), (row, version), "{rule}");
            let peers: Vec<CorrelationId> = (0..8).map(|_| rig.correlation()).collect();
            for id in peers.iter().copied() {
                let (peer, lease) = (filler.kernel.clone(), theirs.clone());
                keeper.hooked().before_commit(move || {
                    assert_eq!(peer.reserve_spend(&lease, id, cost(0)), Ok(()));
                });
            }
            let from = keeper.hooked().commit_attempts().len();
            let answer = keeper.kernel.settle_spend(kept, nine, cost(exhausted));
            assert_eq!(answer, Err(KernelError::Contended), "eight plans conflict");
            assert_eq!(
                keeper.hooked().ran().before_commit,
                8,
                "eight peer writes ran"
            );
            let conflict = Err(CommitError::Conflict(Key::Spend(kept)));
            let attempts = keeper.hooked().commit_attempts()[from..].to_vec();
            assert_eq!(attempts, vec![conflict; 8], "no ninth attempt");
            let row = case.spend(kept);
            assert_eq!(row.holds[0].correlation, nine, "the target hold stands");
            assert_eq!(row.holds.len(), 9, "beside the peers' holds");
            assert_eq!(row.settled, cost(lost_charge), "the caller charged nothing");

            let caller = other.hooked().records();
            let at = rig.at();
            let refuse = |lease: &Lease, want: KernelError| {
                let call = || {
                    other
                        .kernel
                        .reserve_spend(lease, rig.correlation(), cost(0))
                };
                assert_refused(rig.observer(), caller, &rig.destination, want, call);
            };
            let task_in = |scope: ScopeId, edit: fn(&mut Task)| {
                let id = TaskId::mint(at, rig.draw()).unwrap();
                let mut task = Task::new(id, Serves::Goal, scope, CompartmentId::of(scope), at);
                edit(&mut task);
                rig.put(Record::Task(task));
                id
            };
            let missing = TaskId::mint(at, rig.draw()).unwrap();
            let unleased = Lease::new(missing, FencingToken::INITIAL, at);
            refuse(&unleased, KernelError::NotFound(Key::Task(missing)));
            let gone = other.lease(rig, scope);
            assert_eq!(other.kernel.cancel_task(gone.task), Ok(()));
            refuse(&gone, KernelError::TaskCancelled);
            let stale = Lease::new(gone.task, FencingToken::INITIAL, at);
            refuse(&stale, KernelError::TaskCancelled);
            refuse(&lease, KernelError::LeaseLost);
            let bare_task = task_in(scope, |_| {});
            let unleased = Lease::new(bare_task, FencingToken::INITIAL, at);
            refuse(&unleased, KernelError::NotLeased);
            let orphan = ScopeId::mint(at, rig.draw()).unwrap();
            let granted = FencingToken::INITIAL.successor().unwrap();
            let waiting = task_in(orphan, |task| {
                task.state = TaskState::Waiting;
                task.fencing_token = FencingToken::INITIAL.successor().unwrap();
                task.lease_holder = Some(WorkerId::mint(task.created_at, 7).unwrap());
                task.lease_expires_at = Some(task.created_at);
            });
            let waiting = Lease::new(waiting, granted, at);
            refuse(&waiting, KernelError::IllegalTransition);
            let orphaned = other.kernel.claim(task_in(orphan, |_| {})).unwrap();
            refuse(&orphaned, KernelError::NotFound(Key::Scope(orphan)));
            assert_eq!(case.observer.runs(), 22);
        }

        #[test]
        fn a_refusal_at_the_cap_alerts_once_a_scope_version() {
            let mut draws = stream("a_refusal_at_the_cap_alerts_once_a_scope_version");
            let cap = draws.between(10, 1_000);
            let fill = draws.between(1, cap - 1);
            let mut moves: Vec<u64> = (0..4).map(|_| draws.between(1, 1_000)).collect();
            let raised = cap + draws.between(1, 1_000);

            let case = Case::new();
            let rig = &case.rig;
            let scope = rig.scope;
            let own = CompartmentId::of(ScopeId::mint(rig.at(), rig.draw()).unwrap());
            let mut row = scope_of(rig, scope).0;
            row.compartment = own;
            rig.put(Record::Scope(row));
            let first_version = set_cap(rig, &case.observer, scope, cap);
            let ((a, a_puts), (b, b_puts)) = (case.counting(), case.counting());
            let (lease_a, lease_b) = (a.lease(rig, scope), b.lease(rig, scope));
            let home = rig.task(lease_a.task).0.compartment;
            assert_ne!(
                own, home,
                "the scope row's compartment differs from the task's"
            );
            assert_ne!(
                own,
                CompartmentId::of(scope),
                "and from the one its id derives"
            );
            assert_eq!((case.text_in(own), case.text_in(home)), (None, None));
            let (failing, failed) = case.failing();
            let lease_c = failing.lease(rig, scope);
            let answer = a
                .kernel
                .reserve_spend(&lease_a, rig.correlation(), cost(fill));
            assert_eq!(answer, Ok(()), "A fills the cap but for its room");
            let over = cost(cap - fill + 1);
            let call = || {
                failing
                    .kernel
                    .reserve_spend(&lease_c, rig.correlation(), over)
            };
            let (caller, want) = (failing.hooked().records(), KernelError::Unavailable);
            assert_refused(rig.observer(), caller, &rig.destination, want, call);
            assert!(failed.load(Ordering::SeqCst), "the failing put ran");
            assert_eq!(case.text_in(own), None, "the failed put left no text");
            let refused_at = rig.observer().now().unwrap();
            let answer = failing
                .kernel
                .reserve_spend(&lease_c, rig.correlation(), over);
            assert_eq!(answer, Err(DENIED), "the next refusal records the note");
            rig.observer().advance(moves.pop().unwrap());
            let (tried, puts) = (
                a.hooked().commit_attempts().len(),
                a_puts.load(Ordering::SeqCst),
            );
            let answer = a.kernel.reserve_spend(&lease_a, rig.correlation(), over);
            assert_eq!(answer, Err(DENIED), "A is refused at the cap");
            assert_eq!(a_puts.load(Ordering::SeqCst), puts, "A puts no blob");
            assert_eq!(
                a.hooked().commit_attempts().len(),
                tried,
                "A attempts no commit"
            );
            rig.observer().advance(moves.pop().unwrap());
            a.ports.clock().advance(moves.pop().unwrap());
            b.ports.clock().advance(moves.pop().unwrap());
            let (tried, puts) = (
                b.hooked().commit_attempts().len(),
                b_puts.load(Ordering::SeqCst),
            );
            let answer = b.kernel.reserve_spend(&lease_b, rig.correlation(), over);
            assert_eq!(answer, Err(DENIED), "B is refused at the cap");
            assert_eq!(b_puts.load(Ordering::SeqCst), puts, "B puts no blob");
            assert_eq!(
                b.hooked().commit_attempts().len(),
                tried,
                "B attempts no commit"
            );
            let first = budget_note(rig, scope, first_version);
            let rule = "two refusals leave one note";
            assert_eq!(case.budget_notes(), std::slice::from_ref(&first), "{rule}");
            let text = Some(TEXT.as_bytes().to_vec());
            assert_eq!(
                case.text_in(own),
                text,
                "the text stands in the scope row's"
            );
            assert_eq!(case.text_in(home), None, "and in no task's compartment");
            let room = cost(cap - fill);
            let answer = b.kernel.reserve_spend(&lease_b, rig.correlation(), room);
            let rule = "a fitting request is admitted beside the refusals";
            assert_eq!(answer, Ok(()), "{rule}");
            let last = case.spend(scope).holds.pop().expect("the admitted hold");
            let now = rig.observer().now().unwrap();
            assert_eq!(last.reserved_at, now, "the store's time, not a worker's");
            let Record::Note(note) = rig.row(&first).into_record() else {
                panic!("the first note stands")
            };
            assert_eq!(
                note.created_at, refused_at,
                "the note's time is the refusal's"
            );

            let second_version = set_cap(rig, &case.observer, scope, raised);
            let reach = cost(raised - cap);
            assert_eq!(
                a.kernel.reserve_spend(&lease_a, rig.correlation(), reach),
                Ok(())
            );
            let answer = a.kernel.reserve_spend(&lease_a, rig.correlation(), cost(1));
            assert_eq!(answer, Err(DENIED), "the raised cap is reached");
            let second = budget_note(rig, scope, second_version);
            let third_version = set_cap(rig, &case.observer, scope, cap);
            let answer = b.kernel.reserve_spend(&lease_b, rig.correlation(), cost(1));
            assert_eq!(answer, Err(DENIED), "the cap set back is passed");
            let third = budget_note(rig, scope, third_version);
            let mut want = vec![first, second, third];
            want.sort();
            want.dedup();
            assert_eq!(want.len(), 3, "three versions give three ids");
            assert_eq!(case.budget_notes(), want, "one note for each scope version");
            for key in &want {
                let Record::Note(note) = rig.row(key).into_record() else {
                    panic!("a note under {key:?}")
                };
                assert_eq!(
                    note.sources,
                    [Key::Scope(scope)],
                    "the note cites the scope"
                );
                assert_eq!((note.scope, note.compartment), (scope, own));
            }
            assert_eq!(scope_of(rig, scope).0.paused_at, None, "no refusal pauses");
            let store = rig.observer().get(&Key::Scope(ScopeId::STORE));
            assert_eq!(
                store.map(|row| row.is_some()),
                Ok(false),
                "the store is unpaused"
            );
            let lease = rig.leased_task("after-refusals");
            let kind = EffectKind::new("comment").unwrap();
            let effect = EffectRequest::new(kind.clone(), tracker(), b"after".to_vec());
            let id = rig.kernel.request_effect(&lease, effect).unwrap();
            assert!(
                rig.kernel.dispatch(&lease, id).is_ok(),
                "a dispatch after the refusals"
            );
            let effect = EffectRequest::new(kind, tracker(), b"worker".to_vec());
            let id = b.kernel.request_effect(&lease_b, effect).unwrap();
            let from = rig.destination.log().len();
            assert!(
                b.kernel.dispatch(&lease_b, id).is_ok(),
                "a worker's dispatch"
            );
            let rule = "the rig's log holds B's delivery";
            let log = rig.destination.log();
            let delivered = |call: &support::Call| {
                (call.handle, call.verb, call.operation) == ("worker", "deliver", id)
            };
            assert!(log[from..].iter().any(delivered), "{rule}");
            assert_eq!(case.observer.runs(), 3);
        }

        #[test]
        fn a_lowered_cap_racing_a_reserve_wins() {
            let mut draws = stream("a_lowered_cap_racing_a_reserve_wins");
            let cap = draws.between(10, 1_000);
            let held = draws.between(2, cap / 2);
            let lowered = draws.between(0, held - 1);
            let amount = cost(draws.between(1, cap - held));
            let charge = draws.between(0, held - 1);
            let moved = draws.between(1, 1_000);

            let case = Case::new();
            let rig = &case.rig;
            let scope = new_scope(rig, &case.observer, cap);
            let w = case.worker();
            let lease = w.lease(rig, scope);
            let standing = rig.correlation();
            assert_eq!(w.kernel.reserve_spend(&lease, standing, cost(held)), Ok(()));
            let commit = cap_commit(rig, &case.observer, scope, lowered);
            let clock = rig.worker_store();
            w.hooked().before_commit(move || {
                clock.advance(moved);
                commit();
            });
            let from = w.hooked().commit_attempts().len();
            let version = scope_of(rig, scope).1;
            w.store.clear();
            let answer = w.kernel.reserve_spend(&lease, rig.correlation(), amount);
            assert_eq!(answer, Err(DENIED), "the next plan reads the lowered cap");
            assert_eq!(
                w.hooked().ran().before_commit,
                1,
                "the hook lowered the cap"
            );
            let refused = Err(CommitError::Conflict(Key::Scope(scope)));
            assert_eq!(
                first_attempt(w.hooked(), from),
                refused,
                "the scope check refuses"
            );
            let reads = w.store.reads_of(&Key::Scope(scope));
            let rule = "each plan reads the scope row once";
            assert_eq!(reads, [Some(version), Some(version + 1)], "{rule}");
            assert_eq!(
                pairs(&case.spend(scope).holds),
                [(standing, held)],
                "no new hold"
            );
            let note = rig.row(&budget_note(rig, scope, version + 1));
            let Record::Note(note) = note.into_record() else {
                panic!("the refusal's note stands")
            };
            let now = rig.observer().now().unwrap();
            let rule = "the note takes the store's time of the plan that refused";
            assert_eq!(note.created_at, now, "{rule}");
            let sum = case.sum(scope);
            assert!(sum > lowered, "the sum stands above the lowered cap");
            let zero = w.kernel.reserve_spend(&lease, rig.correlation(), cost(0));
            let rule = "a zero amount above a lowered cap is refused";
            assert_eq!(zero, Err(DENIED), "{rule}");
            let holds = pairs(&case.spend(scope).holds);
            assert_eq!(holds, [(standing, held)], "{rule}");
            assert_eq!(w.kernel.settle_spend(scope, standing, cost(charge)), Ok(()));
            assert!(case.sum(scope) < sum, "the settle lowers the sum");
            assert_eq!(case.observer.runs(), 2);
        }

        #[test]
        fn a_reservation_leaves_a_store_version_for_each_hold() {
            let mut draws = stream("a_reservation_leaves_a_store_version_for_each_hold");
            let holds = draws.index(8) + 1;
            let amounts: Vec<u64> = (0..=holds).map(|_| draws.between(0, 1_000)).collect();
            let charges: Vec<u64> = amounts.iter().map(|&at| draws.between(0, at)).collect();
            let cap = amounts.iter().sum();
            let top = u64::MAX - 1 - u64::try_from(holds).unwrap();

            let case = Case::new();
            let rig = &case.rig;
            let stand = |count: usize| {
                let scope = new_scope(rig, &case.observer, cap);
                let ids: Vec<CorrelationId> = (0..count).map(|_| rig.correlation()).collect();
                let mut row = Spend::new(scope, CompartmentId::of(scope), rig.at());
                let standing = ids[..count - 1].iter().zip(&amounts);
                let hold =
                    |(&id, &amount): (&CorrelationId, &u64)| Hold::new(id, cost(amount), rig.at());
                row.holds = standing.map(hold).collect();
                rig.put(Record::Spend(row));
                let (store, kernel) = near_the_ceiling(rig, scope, top);
                let lease = case.worker().lease(rig, scope);
                (scope, ids, store, kernel, lease)
            };

            let (fits, ids, store, kernel, lease) = stand(holds);
            let id = ids[holds - 1];
            let answer = kernel.reserve_spend(&lease, id, cost(amounts[holds - 1]));
            let rule = "a reservation that leaves a version for each hold is taken";
            assert_eq!(answer, Ok(()), "{rule}");
            assert_eq!(store.version(), top + 1, "{rule}");
            assert_eq!(case.spend(fits).holds.len(), holds, "{rule}");
            for (n, &id) in ids.iter().enumerate().rev() {
                let settle = kernel.settle_spend(fits, id, cost(charges[n]));
                assert_eq!(settle, Ok(()), "each hold settles, the new one first");
            }
            let row = case.spend(fits);
            assert!(row.holds.is_empty(), "every hold is settled");
            assert_eq!(row.settled, cost(charges[..holds].iter().sum()));
            let rule = "the last settle takes the largest version";
            assert_eq!(store.version(), u64::MAX, "{rule}");

            let (short, ids, store, kernel, lease) = stand(holds + 1);
            let (caller, tried) = (&store.inner, store.tried());
            let call = || kernel.reserve_spend(&lease, ids[holds], cost(amounts[holds]));
            let want = KernelError::OutOfRange;
            assert_refused(rig.observer(), caller, &rig.destination, want, call);
            assert_eq!(store.tried(), tried, "the refusal attempts no commit");
            assert_eq!(store.version(), top, "the row keeps its version");
            for (n, &id) in ids[..holds].iter().enumerate() {
                let settle = kernel.settle_spend(short, id, cost(charges[n]));
                assert_eq!(settle, Ok(()), "each standing hold settles");
            }
            assert!(case.spend(short).holds.is_empty(), "every hold is settled");
            assert_eq!(store.version(), u64::MAX - 1, "one version stays");
        }
    }
}
