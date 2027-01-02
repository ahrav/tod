//! These tests exercise the store pause and the `RESTART_BOUND` limit on `claim`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::record_store::{
    CommitError, DueIndex, Expect, Guard, IndexEntry, PageLimit, PendingSummary, Record,
    RecordKind, RecordStore, Transaction, Versioned,
};
use tod_core::ports::sandbox::COMMAND_V1;
use tod_core::ports::wiring::Ports;
use tod_core::records::{
    Alert, AlertKind, CompartmentId, ContentHash, CorrelationId, DeliveryId, EffectKind, EventId,
    FencingToken, Key, Note, NoteId, Scope, ScopeId, Serves, SourceId, Statement, Task, TaskId,
    TaskState, Timestamp, WorkerId,
};
use tod_core::verbs::{
    EffectRequest, LEASE_TERM_MS, Lease, Question, RESTART_BOUND, SettleOutcome, Settlement, Step,
    StepEnd, ToolRequest,
};
use tod_kernel::{Kernel, KernelError, StandingAlert};

mod support;

use support::*;

/// `puts` includes attempts that return `Unavailable`.
struct Blobs {
    inner: Arc<dyn BlobStore>,
    puts: Mutex<Vec<(CompartmentId, Vec<u8>)>>,
    refusing: AtomicBool,
}

impl BlobStore for Blobs {
    fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
        locked(&self.puts).push((compartment, bytes.to_vec()));
        if self.refusing.load(Ordering::SeqCst) {
            return Err(PortError::new(PortErrorKind::Unavailable, "a refused put"));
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

/// `Bent` calls the closure with the store, cutoff, and cursor to supply a queued `DueIndex::AtRestartBound` page.
type Page = Box<dyn FnOnce(&Hooked, Timestamp, Option<&(Timestamp, Key)>) -> Vec<Versioned> + Send>;

/// `Bent` serves one queued page per `AtRestartBound` read in FIFO order, then delegates further reads to the store.
/// The first `AtRestartBound` read beyond `cap` panics.
///
/// When `clock_fails` is set, the next `Bent::now` reads the hooked store's clock, clears the flag, and returns
/// `Unavailable`.
struct Bent {
    inner: Arc<Hooked>,
    pages: Mutex<Vec<Page>>,
    due_reads: Mutex<usize>,
    cap: usize,
    clock_fails: AtomicBool,
}

impl Bent {
    fn queue(
        &self,
        page: impl FnOnce(&Hooked, Timestamp, Option<&(Timestamp, Key)>) -> Vec<Versioned>
        + Send
        + 'static,
    ) {
        locked(&self.pages).insert(0, Box::new(page));
    }
}

impl RecordStore for Bent {
    fn max_version(&self) -> u64 {
        self.inner.max_version()
    }

    fn now(&self) -> Result<Timestamp, PortError> {
        let read = self.inner.now();
        if self.clock_fails.swap(false, Ordering::SeqCst) {
            return Err(PortError::new(
                PortErrorKind::Unavailable,
                "a failed clock read",
            ));
        }
        read
    }

    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
        self.inner.get(key)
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
        if index == DueIndex::AtRestartBound || (self.cap == 0 && index == DueIndex::ClaimableFrom)
        {
            let mut reads = locked(&self.due_reads);
            *reads += 1;
            assert!(*reads <= self.cap, "a walk of {} pages at most", self.cap);
            if let Some(page) = locked(&self.pages).pop() {
                return Ok(page(&self.inner, through, after));
            }
        }
        self.inner.records_due(index, through, after, limit)
    }

    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        self.inner.commit(transaction)
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Calls {
    gets: Vec<Key>,
    clock_reads: usize,
    commits: Vec<Result<(), CommitError>>,
    puts: Vec<(CompartmentId, Vec<u8>)>,
}

/// The rig's own kernel is a second worker over the claimant's records.
struct Fx {
    rig: Rig,
    store: Arc<Hooked>,
    blobs: Arc<Blobs>,
    kernel: Kernel,
    worker: WorkerId,
    committed: Arc<Mutex<Vec<Transaction>>>,
    stream: Mutex<Stream>,
}

impl Fx {
    fn new(label: &str) -> Self {
        let rig = Rig::new();
        let store = Hooked::over(rig.worker_store());
        let mut ports: Ports = rig.ports.worker().ports();
        ports.record_store = store.clone();
        ports.destination = rig.destination.sharing("claimant", vec![]);
        let blobs = Arc::new(Blobs {
            inner: ports.blob_store.clone(),
            puts: Mutex::default(),
            refusing: AtomicBool::new(false),
        });
        ports.blob_store = blobs.clone();
        let worker = WorkerId::mint(rig.at(), rig.draw()).unwrap();
        let kernel = Kernel::new(ports, worker);
        let committed = Arc::new(Mutex::new(Vec::new()));
        let into = committed.clone();
        store.record_commits(move |applied| locked(&into).push(applied.clone()));
        let stream = Mutex::new(Stream::new(tod_seed(), label));
        Self {
            rig,
            store,
            blobs,
            kernel,
            worker,
            committed,
            stream,
        }
    }

    fn draw(&self, low: u64, high: u64) -> u64 {
        locked(&self.stream).between(low, high)
    }

    fn now(&self) -> Timestamp {
        self.rig.observer().now().unwrap()
    }

    fn task(&self) -> TaskId {
        self.task_in(self.rig.scope)
    }

    /// A pending task of `scope`, stored through the observer.
    fn task_in(&self, scope: ScopeId) -> TaskId {
        self.task_of(scope, CompartmentId::of(scope))
    }

    fn task_of(&self, scope: ScopeId, compartment: CompartmentId) -> TaskId {
        let id = TaskId::mint(self.rig.at(), self.rig.draw()).unwrap();
        let task = Task::new(id, Serves::Goal, scope, compartment, self.now());
        self.rig.put(Record::Task(task));
        id
    }

    /// Moves the store's clock past every lease granted at its time.
    fn expire(&self) {
        let past = LEASE_TERM_MS + self.draw(1, 1_000);
        self.rig.observer().advance(past);
    }

    /// `count` grants of `task` to the claimant, each behind the expiry of the one before, and the last lease.
    fn grants(&self, task: TaskId, count: u32) -> Lease {
        let mut last = None;
        for n in 1..=count {
            if last.is_some() {
                self.expire();
            }
            let lease = self.kernel.claim(task);
            let lease = lease.unwrap_or_else(|error| panic!("grant {n}: {error:?}"));
            let count = self.row(task).0.grants_since_step;
            assert_eq!(count, n, "grant {n} stores the count plus one");
            last = Some(lease);
        }
        last.expect("one grant at least")
    }

    fn row(&self, task: TaskId) -> (Task, u64) {
        self.rig.task(task)
    }

    /// The row of scope `id` with its version, read through the observer.
    fn scope_row(&self, id: ScopeId) -> Option<(Scope, u64)> {
        let row = self.rig.observer().get(&Key::Scope(id)).unwrap()?;
        let version = row.version();
        match row.into_record() {
            Record::Scope(scope) => Some((scope, version)),
            other => panic!("{other:?} under a scope key"),
        }
    }

    fn store_row(&self) -> Option<(Scope, u64)> {
        self.scope_row(ScopeId::STORE)
    }

    /// Scope `id` as stored with `paused_at` set, and `Scope::store`'s fields where the store's own row is absent.
    fn paused_scope(&self, id: ScopeId, paused_at: Option<Timestamp>) -> Scope {
        let mut scope = match self.scope_row(id) {
            Some((scope, _)) => scope,
            None if id == ScopeId::STORE => Scope::store(self.now()),
            None => panic!("no scope {id:?} to pause"),
        };
        scope.paused_at = paused_at;
        scope
    }

    /// The store's row as `pause` and `resume` write it: its fields, or `Scope::store`'s, with `paused_at`.
    fn store_paused(&self, paused_at: Option<Timestamp>) -> Scope {
        self.paused_scope(ScopeId::STORE, paused_at)
    }

    /// The kernel uses the claimant's store, blob store, and worker ID. The returned `Bent` caps the kernel's
    /// `AtRestartBound` reads at `cap`.
    fn bent(&self, cap: usize) -> (Kernel, Arc<Bent>) {
        let bent = Arc::new(Bent {
            inner: self.store.clone(),
            pages: Mutex::default(),
            due_reads: Mutex::default(),
            cap,
            clock_fails: AtomicBool::new(false),
        });
        let mut ports: Ports = self.rig.ports.worker().ports();
        ports.record_store = bent.clone();
        ports.destination = self.rig.destination.sharing("bent", vec![]);
        ports.blob_store = self.blobs.clone();
        (Kernel::new(ports, self.worker), bent)
    }

    fn pause(&self) {
        self.rig
            .put(Record::Scope(self.store_paused(Some(self.now()))));
    }

    fn resume(&self) {
        self.rig.put(Record::Scope(self.store_paused(None)));
    }

    /// The restart alert of `task` at the token its row holds.
    fn alert(&self, task: TaskId) -> Alert {
        let (row, _) = self.row(task);
        Alert::RestartBound {
            task,
            onset: row.created_at,
            token: row.fencing_token,
        }
    }

    fn alert_at(&self, task: TaskId, token: u64) -> Alert {
        let (row, _) = self.row(task);
        Alert::RestartBound {
            task,
            onset: row.created_at,
            token: FencingToken::new(token).unwrap(),
        }
    }

    fn note(&self, id: NoteId) -> Option<Note> {
        let row = self.rig.observer().get(&Key::Note(id)).unwrap()?;
        match row.into_record() {
            Record::Note(note) => Some(note),
            other => panic!("{other:?} under a note key"),
        }
    }

    fn notes(&self) -> usize {
        let rows = self.rig.observer().scan(RecordKind::Note);
        rows.unwrap().len()
    }

    /// Runs `call` and returns its answer with the calls it made through the claimant's ports.
    fn measured<T>(&self, call: impl FnOnce() -> T) -> (T, Calls) {
        let gets = self.store.gets().len();
        let clock_reads = self.store.clock_reads();
        let commits = self.store.commit_attempts().len();
        let puts = locked(&self.blobs.puts).len();
        let answer = call();
        let calls = Calls {
            gets: self.store.gets()[gets..].to_vec(),
            clock_reads: self.store.clock_reads() - clock_reads,
            commits: self.store.commit_attempts()[commits..].to_vec(),
            puts: locked(&self.blobs.puts)[puts..].to_vec(),
        };
        (answer, calls)
    }

    fn last_commit(&self) -> Transaction {
        locked(&self.committed)
            .last()
            .cloned()
            .expect("an applied commit")
    }

    /// A further worker over its own hooked store, and that store.
    fn rival(&self) -> (Kernel, Arc<Hooked>) {
        let store = Hooked::over(self.rig.worker_store());
        (kernel_on(&self.rig, store.clone()), store)
    }

    fn rival_on_blobs(&self) -> (Kernel, Arc<Hooked>) {
        let store = Hooked::over(self.rig.worker_store());
        let mut ports: Ports = self.rig.ports.worker().ports();
        ports.record_store = store.clone();
        ports.destination = self.rig.destination.sharing("rival", vec![]);
        ports.blob_store = self.blobs.clone();
        let worker = WorkerId::mint(self.rig.at(), self.rig.draw()).unwrap();
        (Kernel::new(ports, worker), store)
    }

    /// Asserts that the claimant's `claim` of `task` answers `want` and writes nothing.
    #[track_caller]
    fn refused(&self, task: TaskId, want: KernelError) {
        let caller = self.store.records();
        let call = || self.kernel.claim(task);
        assert_refused(
            self.rig.observer(),
            caller,
            &self.rig.destination,
            want,
            call,
        );
    }

    /// The restart alerts of one `status` reading, which stand behind every other alert.
    fn restart_alerts(&self) -> Vec<StandingAlert> {
        restarts_of(&self.kernel.status().unwrap().alerts)
    }

    /// Checks that `kernel.status` consumes every queued `AtRestartBound` page, performs zero writes, and returns
    /// `Unavailable`.
    #[track_caller]
    fn walk_refused(&self, kernel: &Kernel, pages: &Bent, what: &str) {
        let before = snapshot(self.rig.observer());
        let (answer, calls) = self.measured(|| kernel.status().map(|_| ()));
        assert_eq!(answer, Err(KernelError::Unavailable), "{what}");
        assert_eq!(
            (calls.commits, calls.puts),
            (vec![], vec![]),
            "{what}: nothing written"
        );
        assert_eq!(snapshot(self.rig.observer()), before, "{what}");
        assert!(
            locked(&pages.pages).is_empty(),
            "{what}: every queued page read"
        );
    }

    /// `forged` creates a task in the rig's scope.
    fn forged(&self, token: u64, count: u32, half: bool) -> TaskId {
        let id = self.task();
        self.forge(id, token, count, half);
        id
    }

    /// `forge` sets task `id` to `Running` with another worker as lease holder. When `half` is false, `forge`
    /// sets the expiry to one millisecond before the store's clock reading.
    fn forge(&self, id: TaskId, token: u64, count: u32, half: bool) {
        let mut row = self.row(id).0;
        row.state = TaskState::Running;
        row.lease_holder = Some(WorkerId::mint(self.rig.at(), self.rig.draw()).unwrap());
        let expired = Timestamp::from_millis(self.now().as_millis() - 1);
        row.lease_expires_at = (!half).then_some(expired);
        row.fencing_token = FencingToken::new(token).unwrap();
        row.grants_since_step = count;
        self.rig.put(Record::Task(row));
    }
}

/// The restart alerts of `alerts`, asserted to stand behind every other alert.
#[track_caller]
fn restarts_of(alerts: &[StandingAlert]) -> Vec<StandingAlert> {
    let restarts = |standing: &StandingAlert| standing.alert.kind() == AlertKind::RestartBound;
    let first = alerts.iter().position(restarts).unwrap_or(alerts.len());
    let behind = &alerts[first..];
    assert!(
        behind.iter().all(restarts),
        "restart alerts last: {alerts:?}"
    );
    behind.to_vec()
}

fn due_pair(row: &Versioned) -> (Timestamp, Key) {
    let at = DueIndex::AtRestartBound.time_of(row.record()).unwrap();
    (at, row.record().key())
}

/// The kernel's budget of plans for one call.
const ATTEMPTS: usize = 8;

fn text() -> Vec<u8> {
    AlertKind::RestartBound.text().as_bytes().to_vec()
}

fn continuing() -> Step {
    Step::new(vec![], vec![], vec![], StepEnd::Continue)
}

fn finishing() -> Step {
    Step::new(vec![], vec![], vec![], StepEnd::Finish)
}

fn guards_and_puts(transaction: &Transaction) -> (Vec<Guard>, Vec<(Key, Expect)>) {
    let puts = transaction
        .puts()
        .iter()
        .map(|put| (put.key(), put.expect()));
    (transaction.guards().to_vec(), puts.collect())
}

fn store_gets(calls: &Calls) -> usize {
    let store = Key::Scope(ScopeId::STORE);
    calls.gets.iter().filter(|key| **key == store).count()
}

mod acceptance {
    mod claim_bound {
        use super::super::*;

        #[test]
        #[should_panic(expected = "a walk of 0 pages at most")]
        fn zero_cap_rejects_a_claimable_read() {
            let fx = Fx::new("zero_cap_rejects_a_claimable_read");
            let (_, store) = fx.bent(0);
            let _ = store.records_due(DueIndex::ClaimableFrom, fx.now(), None, PageLimit::MAX);
        }

        #[test]
        fn paused_store_refuses_every_claim() {
            let fx = Fx::new("paused_store_refuses_every_claim");
            let pending = fx.task();
            let done = fx.task();
            let mut finished = fx.row(done).0;
            finished.state = TaskState::Done;
            fx.rig.put(Record::Task(finished));
            let bound = fx.task();
            fx.grants(bound, RESTART_BOUND);
            fx.expire();
            let held = fx.task();
            fx.rig.kernel.claim(held).expect("another worker's lease");
            let unknown = TaskId::mint(fx.rig.at(), fx.rig.draw()).unwrap();
            fx.rig.observer().advance(fx.draw(0, 1_000));
            fx.pause();
            let ids = [pending, done, held, bound, unknown];
            let one_read = Calls {
                gets: vec![Key::Scope(ScopeId::STORE)],
                clock_reads: 0,
                commits: vec![],
                puts: vec![],
            };
            for id in ids {
                let (_, calls) = fx.measured(|| fx.refused(id, KernelError::Paused));
                assert_eq!(calls, one_read, "{id:?}: one read of the store's row");
            }
            fx.resume();
            let answers = ids.map(|id| fx.kernel.claim(id).map(|_| ()));
            let unpaused = [
                Ok(()),
                Err(KernelError::IllegalTransition),
                Err(KernelError::LeaseHeld),
                Err(KernelError::RestartBound),
                Err(KernelError::NotFound(Key::Task(unknown))),
            ];
            assert_eq!(answers, unpaused, "each answer the pause stood ahead of");
            assert_eq!(KernelError::Paused.to_string(), "the store is paused");
        }

        #[test]
        fn a_granted_claim_reads_the_stores_row_once_and_checks_it() {
            let fx = Fx::new("a_granted_claim_reads_the_stores_row_once_and_checks_it");
            for stored in [false, true] {
                if stored {
                    fx.pause();
                    fx.rig.observer().advance(fx.draw(0, 1_000));
                    fx.resume();
                }
                let row = fx.store_row();
                assert_eq!(row.is_some(), stored, "{stored}: the store's row");
                assert_eq!(
                    fx.kernel.store_scope_row(),
                    Ok(row.clone()),
                    "{stored}: the operator's read gives the row that claim reads, with its version"
                );
                let expect = row.map_or(Expect::Absent, |(_, v)| Expect::Version(v));
                let task = fx.task();
                let (before, version) = fx.row(task);
                let now = fx.now();
                let (answer, calls) = fx.measured(|| fx.kernel.claim(task));
                let lease = answer.unwrap_or_else(|error| panic!("{stored}: {error:?}"));
                let expires_at = Timestamp::from_millis(now.as_millis() + LEASE_TERM_MS);
                let token = FencingToken::INITIAL.successor().unwrap();
                assert_eq!(lease, Lease::new(task, token, expires_at), "{stored}");
                let granted = Calls {
                    gets: vec![Key::Scope(ScopeId::STORE), Key::Task(task)],
                    clock_reads: 1,
                    commits: vec![Ok(())],
                    puts: vec![],
                };
                assert_eq!(
                    calls, granted,
                    "{stored}: two reads, the clock and one commit"
                );
                let checked = vec![Guard::Check(Key::Scope(ScopeId::STORE), expect)];
                let put = vec![(Key::Task(task), Expect::Version(version))];
                let what = "one check of the store's row beside the task's put";
                assert_eq!(
                    guards_and_puts(&fx.last_commit()),
                    (checked, put),
                    "{stored}: {what}"
                );
                let want = Task {
                    state: TaskState::Running,
                    lease_holder: Some(fx.worker),
                    lease_expires_at: Some(expires_at),
                    fencing_token: token,
                    grants_since_step: 1,
                    ..before
                };
                assert_eq!(
                    fx.row(task),
                    (want, version + 1),
                    "{stored}: the granted row"
                );
            }
        }

        #[test]
        fn pause_racing_a_claim_wins() {
            let fx = Fx::new("pause_racing_a_claim_wins");
            for stored in [false, true] {
                if stored {
                    fx.pause();
                    fx.resume();
                }
                let task = fx.task();
                let before = fx.row(task);
                let paused = fx.store_paused(Some(fx.now()));
                fx.store
                    .before_commit(peer_put(&fx.rig, Record::Scope(paused.clone())));
                let (answer, calls) = fx.measured(|| fx.kernel.claim(task));
                assert_eq!(answer, Err(KernelError::Paused), "{stored}: the pause wins");
                assert_eq!(fx.store.ran().before_commit, 1 + usize::from(stored));
                let raced = Calls {
                    gets: vec![
                        Key::Scope(ScopeId::STORE),
                        Key::Task(task),
                        Key::Scope(ScopeId::STORE),
                    ],
                    clock_reads: 1,
                    commits: vec![Err(CommitError::Conflict(Key::Scope(ScopeId::STORE)))],
                    puts: vec![],
                };
                assert_eq!(
                    calls, raced,
                    "{stored}: the grant's commit fails on the store's row"
                );
                assert_eq!(fx.row(task), before, "{stored}: the task row is equal");
                assert_eq!(fx.store_row().map(|(row, _)| row), Some(paused), "{stored}");
                fx.resume();
            }
            let task = fx.task();
            fx.grants(task, RESTART_BOUND);
            fx.expire();
            let before = fx.row(task);
            let id = fx.alert(task).id().unwrap();
            let paused = fx.store_paused(Some(fx.now()));
            fx.store
                .before_commit(peer_put(&fx.rig, Record::Scope(paused.clone())));
            let (answer, calls) = fx.measured(|| fx.kernel.claim(task));
            assert_eq!(
                answer,
                Err(KernelError::Paused),
                "the pause wins over the note"
            );
            let store = Key::Scope(ScopeId::STORE);
            let raced = Calls {
                gets: vec![store.clone(), Key::Task(task), Key::Note(id), store.clone()],
                clock_reads: 1,
                commits: vec![Err(CommitError::Conflict(store))],
                puts: vec![(before.0.compartment, text())],
            };
            assert_eq!(calls, raced, "the note's commit fails on the store's row");
            assert_eq!(fx.note(id), None, "no note stands under the pause");
            assert_eq!(fx.row(task), before, "the task row is equal");
            assert_eq!(fx.store_row().map(|(row, _)| row), Some(paused));
            fx.resume();
            let refused = fx.kernel.claim(task);
            assert_eq!(
                refused,
                Err(KernelError::RestartBound),
                "the stand behind the resume"
            );
            assert!(fx.note(id).is_some(), "the stand's note behind the resume");

            let task = fx.task();
            let bound = fx.task();
            fx.grants(bound, RESTART_BOUND);
            fx.expire();
            let id = fx.alert(bound).id().unwrap();
            for (task, what) in [(task, "a grant"), (bound, "a note")] {
                let before = fx.row(task);
                let paused = fx.store_paused(Some(fx.now()));
                fx.store
                    .before_commit(peer_put(&fx.rig, Record::Scope(paused.clone())));
                for _ in 1..ATTEMPTS {
                    let row = Record::Task(fx.row(task).0);
                    fx.store.before_commit(peer_put(&fx.rig, row));
                }
                let (answer, calls) = fx.measured(|| fx.kernel.claim(task));
                assert_eq!(
                    (answer, store_gets(&calls)),
                    (Err(KernelError::Paused), ATTEMPTS + 1),
                    "{what}: a pause ahead of the last attempt, which one more get of the store's row finds"
                );
                let mut conflicts = vec![Err(CommitError::Conflict(Key::Task(task))); ATTEMPTS - 1];
                conflicts.push(Err(CommitError::Conflict(Key::Scope(ScopeId::STORE))));
                assert_eq!(
                    calls.commits, conflicts,
                    "{what}: seven conflicts, then the pause"
                );
                if task != bound {
                    assert_eq!(calls.puts, [], "{what}: the spent attempts put no blob");
                } else {
                    let fixed = (before.0.compartment, text());
                    let strays: Vec<_> = calls.puts.iter().filter(|put| **put != fixed).collect();
                    assert_eq!(
                        strays,
                        Vec::<&(CompartmentId, Vec<u8>)>::new(),
                        "{what}: each put of the spent attempts is the restart alert's text in the task's compartment"
                    );
                }
                assert_eq!(fx.row(task).0, before.0, "{what}: nothing granted");
                assert_eq!(fx.note(id), None, "{what}: no note");
                assert_eq!(fx.store_row().map(|(row, _)| row), Some(paused));
                fx.refused(task, KernelError::Paused);
                fx.resume();
            }
        }

        #[test]
        fn a_claims_last_conflict_reads_the_stores_row_on_that_row_alone() {
            use KernelError::{Contended, Unavailable};

            let fx = Fx::new("a_claims_last_conflict_reads_the_stores_row_on_that_row_alone");
            let (pending, bound) = (fx.task(), fx.task());
            fx.grants(bound, RESTART_BOUND);
            fx.expire();
            for (task, what) in [(pending, "a grant"), (bound, "a note")] {
                let row = fx.row(task).0;
                let note = fx.alert(task).note(row.scope, row.compartment, fx.now());
                let note = (task == bound).then(|| Record::Note(note.unwrap()));
                let row = Record::Task(row);
                let mut lasts = vec![
                    (row.clone(), ATTEMPTS, Contended),
                    (fx.rig.store_scope(None), ATTEMPTS + 1, Contended),
                    (fx.rig.bent_store_scope(None), ATTEMPTS + 1, Unavailable),
                ];
                lasts.extend(note.map(|note| (note, ATTEMPTS, Contended)));
                for (last, gets, want) in lasts {
                    fx.rig.resume();
                    let case = format!("{what}: {want:?} at a last conflict on {:?}", last.key());
                    let mut conflicts = vec![Err(CommitError::Conflict(row.key())); ATTEMPTS - 1];
                    conflicts.push(Err(CommitError::Conflict(last.key())));
                    fx.store.before_commit(peer_put(&fx.rig, last));
                    for _ in 1..ATTEMPTS {
                        fx.store.before_commit(peer_put(&fx.rig, row.clone()));
                    }
                    let (answer, calls) = fx.measured(|| fx.kernel.claim(task));
                    assert_eq!((answer, store_gets(&calls)), (Err(want), gets), "{case}");
                    assert_eq!(calls.commits, conflicts, "{case}: no commit applied");
                    let texts = "the note's commit alone follows a put of its text";
                    assert_eq!(calls.puts.is_empty(), task == pending, "{case}: {texts}");
                }
            }
        }

        #[test]
        fn a_seeking_pass_ends_at_a_claim_that_a_pause_refuses_at_its_last_conflict() {
            use tod_core::ports::runner::InMemoryRunner;
            use tod_kernel::{PassKind, RunLimits, Worker};

            for page in [1, 2] {
                let fx = Fx::new(
                    "a_seeking_pass_ends_at_a_claim_that_a_pause_refuses_at_its_last_conflict",
                );
                for _ in 0..3 {
                    fx.task();
                }
                let listed = fx.rig.kernel.next_work(PageLimit::MAX).unwrap().claimable;
                assert_eq!(listed.len(), 3, "page {page}: three tasks to claim");
                let mut ports: Ports = fx.rig.ports.worker().ports();
                ports.record_store = fx.store.clone();
                ports.destination = fx.rig.destination.sharing("seeker", vec![]);
                let limits = RunLimits::new(1, LEASE_TERM_MS, PageLimit::new(page).unwrap());
                let runner = Arc::new(InMemoryRunner::default());
                let mut worker = Worker::new(ports, runner, vec![], limits).unwrap();
                worker.take_in();
                let rows = |fx: &Fx| {
                    listed
                        .iter()
                        .map(|&task| fx.row(task).0)
                        .collect::<Vec<_>>()
                };
                let before = rows(&fx);
                let paused = fx.store_paused(Some(fx.now()));
                fx.store
                    .before_commit(peer_put(&fx.rig, Record::Scope(paused)));
                for _ in 1..ATTEMPTS {
                    let row = Record::Task(fx.row(listed[0]).0);
                    fx.store.before_commit(peer_put(&fx.rig, row));
                }
                let (pass, calls) = fx.measured(|| worker.pass());
                assert_eq!(
                    (pass.did, store_gets(&calls)),
                    (PassKind::Idle, ATTEMPTS + 1),
                    "page {page}: the pass ends at the first claim, which reads the store's row once a plan and once more"
                );
                let mut conflicts =
                    vec![Err(CommitError::Conflict(Key::Task(listed[0]))); ATTEMPTS - 1];
                conflicts.push(Err(CommitError::Conflict(Key::Scope(ScopeId::STORE))));
                assert_eq!(calls.commits, conflicts, "page {page}: one claim's commits");
                assert_eq!(rows(&fx), before, "page {page}: nothing granted");
                fx.resume();
                let behind = worker.pass().did;
                let states: Vec<_> = rows(&fx).iter().map(|row| row.state).collect();
                let pending = TaskState::Pending;
                assert_eq!(
                    (behind, states),
                    (
                        PassKind::Claimed,
                        vec![TaskState::Running, pending, pending]
                    ),
                    "page {page}: the pass behind the resume starts at the first task listed"
                );
            }
        }

        #[test]
        fn a_pause_on_the_tasks_own_scope_refuses_no_claim() {
            let fx = Fx::new("a_pause_on_the_tasks_own_scope_refuses_no_claim");
            let root = fx.rig.scope;
            let child = ScopeId::mint(fx.rig.at(), fx.rig.draw()).unwrap();
            fx.rig.put(Record::Scope(fx.rig.scope_record(
                child,
                Some(root),
                &[root, child],
            )));
            let at = Timestamp::from_millis(fx.now().as_millis() + fx.draw(0, 1_000));
            for (scope, paused) in [(root, root), (child, child), (child, root)] {
                fx.rig.put(Record::Scope(fx.paused_scope(paused, Some(at))));
                let task = fx.task_in(scope);
                let (answer, calls) = fx.measured(|| fx.kernel.claim(task));
                assert!(
                    answer.is_ok(),
                    "{scope:?} under {paused:?}'s pause: {answer:?}"
                );
                let reads = vec![Key::Scope(ScopeId::STORE), Key::Task(task)];
                assert_eq!(
                    calls.gets, reads,
                    "{scope:?}: the store's row alone of the scopes"
                );
                assert_eq!(fx.store_row(), None, "the store's row stays unwritten");
                fx.rig.put(Record::Scope(fx.paused_scope(paused, None)));
            }
        }

        #[test]
        fn claim_propagates_a_failed_or_misshapen_store_row() {
            let fx = Fx::new("claim_propagates_a_failed_or_misshapen_store_row");
            let task = fx.task();
            let store = Key::Scope(ScopeId::STORE);
            for stored in [false, true] {
                if stored {
                    fx.pause();
                    fx.resume();
                }
                fx.store
                    .fail_get_of(store.clone(), PortErrorKind::Unavailable);
                let (_, calls) = fx.measured(|| fx.refused(task, KernelError::Unavailable));
                assert_eq!(
                    calls.gets,
                    std::slice::from_ref(&store),
                    "{stored}: a failed read of the store's row"
                );
                assert_eq!(
                    (calls.commits, calls.puts),
                    (vec![], vec![]),
                    "{stored}: a failed read of the store's row attempts no commit and puts no blob"
                );
                fx.store
                    .fail_get_of(store.clone(), PortErrorKind::Unavailable);
                assert_eq!(
                    fx.kernel.store_scope_row(),
                    Err(KernelError::Unavailable),
                    "{stored}: the operator's read of the row fails with it"
                );
            }
            for paused_at in [None, Some(fx.now())] {
                let mut misshapen = Scope::store(fx.now());
                misshapen.authority = misshapen.authority.with_publish(tracker());
                misshapen.paused_at = paused_at;
                fx.rig.put(Record::Scope(misshapen));
                let (_, calls) = fx.measured(|| fx.refused(task, KernelError::Unavailable));
                let what = "a row with a publish grant, ahead of its pause time";
                assert_eq!(
                    calls.gets,
                    std::slice::from_ref(&store),
                    "{paused_at:?}: {what}"
                );
                assert_eq!(
                    (calls.commits, calls.puts),
                    (vec![], vec![]),
                    "{paused_at:?}: {what}, attempts no commit and puts no blob"
                );
                assert_eq!(
                    fx.kernel.store_scope_row(),
                    Err(KernelError::Unavailable),
                    "{paused_at:?}: the operator's read refuses the row that claim refuses"
                );
            }
            let own = Scope::store(fx.now());
            fx.rig.put(Record::Scope(own.clone()));
            let version = fx.store_row().expect("the store's row").1;
            assert_eq!(
                fx.kernel.store_scope_row(),
                Ok(Some((own, version))),
                "the operator's read gives the store's own shape"
            );
            assert!(
                fx.kernel.claim(task).is_ok(),
                "the store's own shape grants again"
            );
        }

        #[test]
        fn a_lease_taken_before_the_pause_renews_and_steps() {
            let fx = Fx::new("a_lease_taken_before_the_pause_renews_and_steps");
            let task = fx.task();
            let store = Key::Scope(ScopeId::STORE);
            let reads = || fx.store.reads(&store);
            let (lease, claimed) = fx.measured(|| fx.kernel.claim(task));
            let lease = lease.expect("a lease before the pause");
            assert_eq!(claimed.gets.iter().filter(|key| **key == store).count(), 1);
            fx.pause();
            fx.rig.observer().advance(fx.draw(1, LEASE_TERM_MS - 1));
            let before = reads();
            let renewed = fx.kernel.renew(&lease).expect("a renewal under the pause");
            assert_eq!(renewed.token, lease.token, "the renewal keeps the token");
            assert_eq!(reads(), before, "renew reads no pause");
            let past = renewed.expires_at.as_millis() + fx.draw(1, 1_000);
            fx.rig.observer().set(Timestamp::from_millis(past));
            assert_eq!(fx.kernel.commit_step(&renewed, continuing()), Ok(()));
            assert_eq!(fx.kernel.commit_step(&renewed, finishing()), Ok(()));
            assert_eq!(reads(), before, "commit_step reads no pause");
            let (done, _) = fx.row(task);
            assert_eq!(
                done.state,
                TaskState::Done,
                "the step under an expired current lease"
            );
            assert_eq!(done.grants_since_step, 0);
            assert!(
                fx.store_row()
                    .is_some_and(|(row, _)| row.paused_at.is_some())
            );
            fx.refused(task, KernelError::Paused);
        }

        #[test]
        fn claim_past_the_bound_is_refused_and_alerts_once() {
            let fx = Fx::new("claim_past_the_bound_is_refused_and_alerts_once");
            assert_eq!(RESTART_BOUND, 8, "the ninth claim is the first refused");
            let apart = ScopeId::mint(fx.rig.at(), fx.rig.draw()).unwrap();
            let task = fx.task_of(fx.rig.scope, CompartmentId::of(apart));
            let last = fx.grants(task, RESTART_BOUND);
            assert_eq!(
                last.token,
                FencingToken::new(u64::from(RESTART_BOUND)).unwrap()
            );
            fx.expire();
            let (before, version) = fx.row(task);
            let alert = fx.alert(task);
            let id = alert.id().expect("an onset inside the id range");
            let at = fx.now();
            let (answer, calls) = fx.measured(|| fx.kernel.claim(task));
            assert_eq!(answer, Err(KernelError::RestartBound), "the ninth claim");
            let printed = KernelError::RestartBound.to_string();
            assert_eq!(printed, "the task reached its restart bound");
            let refused = Calls {
                gets: vec![Key::Scope(ScopeId::STORE), Key::Task(task), Key::Note(id)],
                clock_reads: 1,
                commits: vec![Ok(())],
                puts: vec![(before.compartment, text())],
            };
            assert_eq!(
                calls, refused,
                "three reads, the clock, the text's put and the note's commit"
            );
            assert_ne!(before.compartment, CompartmentId::of(before.scope));
            let checked = vec![
                Guard::Check(Key::Scope(ScopeId::STORE), Expect::Absent),
                Guard::Check(Key::Task(task), Expect::Version(version)),
            ];
            let stand = fx
                .rig
                .entry(task, "restart-bound", &[Key::Note(id), Key::Task(task)]);
            let put = vec![
                (Key::Note(id), Expect::Absent),
                (Key::TraceEntry(stand.id), Expect::Absent),
            ];
            let what = "the note and the stand's entry, each expected absent, under checks of the store's row and the task";
            assert_eq!(guards_and_puts(&fx.last_commit()), (checked, put), "{what}");
            let note = fx.note(id).expect("the note at the alert's id");
            let body = ContentHash::of(&text());
            let want = (
                vec![Key::Task(task)],
                before.scope,
                before.compartment,
                body,
                at,
            );
            let got = (
                note.sources.clone(),
                note.scope,
                note.compartment,
                note.body,
                note.created_at,
            );
            assert_eq!(
                got, want,
                "the note names the task in its scope and compartment"
            );
            assert!(note.subjects.is_empty());
            assert_eq!(
                note.id.to_bytes()[..6],
                NoteId::mint(before.created_at, 0).unwrap().to_bytes()[..6]
            );
            assert_eq!(fx.notes(), 1, "one note");
            for _ in 0..2 {
                let (_, calls) = fx.measured(|| fx.refused(task, KernelError::RestartBound));
                assert_eq!(
                    (calls.commits, calls.puts),
                    (vec![], vec![]),
                    "a later refusal writes nothing"
                );
            }
            assert_eq!(
                fx.row(task),
                (before, version),
                "the refusals write no task row"
            );
            let listed = fx.kernel.next_work(PageLimit::MAX).unwrap().claimable;
            assert!(
                listed.contains(&task),
                "the task stays claimable: {listed:?}"
            );
        }

        #[test]
        fn a_committed_step_sets_the_count_back() {
            let fx = Fx::new("a_committed_step_sets_the_count_back");
            let task = fx.task();
            let granted = u32::try_from(fx.draw(1, u64::from(RESTART_BOUND))).unwrap();
            let lease = fx.grants(task, granted);
            assert_eq!(fx.kernel.commit_step(&lease, continuing()), Ok(()));
            assert_eq!(
                fx.row(task).0.grants_since_step,
                0,
                "a step stores 0 after {granted}"
            );
            fx.expire();
            let lease = fx.grants(task, RESTART_BOUND);
            fx.expire();
            let first = fx.kernel.claim(task);
            assert_eq!(
                first,
                Err(KernelError::RestartBound),
                "the claim past the bound"
            );
            fx.refused(task, KernelError::RestartBound);
            let first = Key::Note(fx.alert(task).id().unwrap());
            let first_row = fx.rig.row(&first);
            let standing = vec![StandingAlert::new(fx.alert(task), true)];
            assert_eq!(fx.restart_alerts(), standing, "listed at the bound");
            let stepped = fx.kernel.commit_step(&lease, continuing());
            assert_eq!(stepped, Ok(()), "a step under the last grant's token");
            assert_eq!(fx.row(task).0.grants_since_step, 0);
            assert_eq!(fx.restart_alerts(), vec![], "the step ends the listing");
            let again = fx.kernel.claim(task).expect("a grant behind the step");
            assert!(again.token > lease.token);
            assert_eq!(fx.row(task).0.grants_since_step, 1);

            for n in 2..=RESTART_BOUND {
                fx.expire();
                let granted = fx.kernel.claim(task);
                granted.unwrap_or_else(|error| panic!("grant {n} of the second stand: {error:?}"));
            }
            fx.expire();
            let next = fx.alert(task);
            let id = next.id().unwrap();
            assert_ne!(Key::Note(id), first, "a later stand takes another id");
            let unrecorded = vec![StandingAlert::new(next.clone(), false)];
            assert_eq!(fx.restart_alerts(), unrecorded, "the second stand alone");
            let refused = fx.kernel.claim(task);
            assert_eq!(refused, Err(KernelError::RestartBound), "the second stand");
            assert_eq!(
                fx.rig.row(&first),
                first_row,
                "the first stand's note as written"
            );
            assert!(fx.note(id).is_some(), "the second stand's note");
            assert_eq!(fx.notes(), 2, "one note for each stand");
            let recorded = vec![StandingAlert::new(next, true)];
            assert_eq!(fx.restart_alerts(), recorded, "the second stand, recorded");
            let (_, calls) = fx.measured(|| fx.refused(task, KernelError::RestartBound));
            assert_eq!((calls.commits, calls.puts), (vec![], vec![]));
        }

        #[test]
        fn park_and_wake_cycles_pass_the_bound_in_tokens_and_are_never_refused() {
            let fx = Fx::new("park_and_wake_cycles_pass_the_bound_in_tokens_and_are_never_refused");
            let task = fx.task();
            for cycle in 1..=24_u64 {
                let lease = fx.kernel.claim(task);
                let lease = lease.unwrap_or_else(|error| panic!("cycle {cycle}: {error:?}"));
                assert_eq!(
                    lease.token,
                    FencingToken::new(cycle).unwrap(),
                    "cycle {cycle}"
                );
                assert_eq!(fx.row(task).0.grants_since_step, 1, "cycle {cycle}");
                let wait = fx.rig.correlation();
                let deadline = fx.now().as_millis() + fx.draw(1, 1_000);
                let park = Step::new(vec![], vec![wait_on(wait, deadline)], vec![], StepEnd::Park);
                assert_eq!(fx.kernel.commit_step(&lease, park), Ok(()), "cycle {cycle}");
                assert_eq!(
                    fx.row(task).0.grants_since_step,
                    0,
                    "cycle {cycle}: the park"
                );
                fx.rig.observer().set(Timestamp::from_millis(deadline));
                let settled = fx.kernel.settle_wait(wait, Settlement::Timeout);
                assert_eq!(settled, Ok(SettleOutcome::Settled), "cycle {cycle}");
                let (woken, _) = fx.row(task);
                assert_eq!(
                    (woken.state, woken.grants_since_step),
                    (TaskState::Pending, 0)
                );
            }
            assert!(fx.row(task).0.fencing_token.get() > u64::from(RESTART_BOUND));
            assert_eq!(fx.notes(), 0, "no claim was refused");
        }

        #[test]
        fn renewals_and_effect_requests_keep_the_count() {
            let fx = Fx::new("renewals_and_effect_requests_keep_the_count");
            let task = fx.task();
            let lease = fx.grants(task, RESTART_BOUND - 1);
            let kept = |what: &str, version: u64| {
                let (row, now) = fx.row(task);
                assert_eq!(now, version + 1, "{what} puts the task row");
                assert_eq!(
                    row.grants_since_step,
                    RESTART_BOUND - 1,
                    "{what} keeps the count"
                );
                now
            };
            let version = fx.row(task).1;
            let renewed = fx.kernel.renew(&lease).expect("a renewal");
            let version = kept("a renewal", version);
            let kind = EffectKind::new("comment").unwrap();
            let effect = EffectRequest::new(kind, tracker(), b"a comment".to_vec());
            fx.kernel
                .request_effect(&renewed, effect)
                .expect("an intent");
            let version = kept("an effect request", version);
            let event = fx.rig.take_in(arrival("read"));
            fx.kernel
                .read(task, &Key::Event(event))
                .expect("a served event");
            assert!(fx.row(task).0.exposed, "the read marks the task");
            let version = kept("a read mark", version);
            let command = ToolRequest::new(vec![COMMAND_V1, 0]);
            let called = fx.kernel.run_tool(&renewed, command);
            assert!(called.is_ok(), "a tool call: {called:?}");
            let version = kept("a tool call", version);
            let question = Question::new(Statement::new("which build?").unwrap());
            let asked = fx.kernel.ask_person(&renewed, question);
            assert!(asked.is_ok(), "a question: {asked:?}");
            let version = kept("a question", version);
            let wait = fx.rig.correlation();
            let deadline = fx.now().as_millis() + fx.draw(1, 1_000);
            let registered = fx.kernel.register_wait(&renewed, wait_on(wait, deadline));
            assert!(registered.is_ok(), "a registration: {registered:?}");
            let version = kept("a registration", version);
            fx.rig.observer().set(Timestamp::from_millis(deadline));
            let settled = fx.kernel.settle_wait(wait, Settlement::Timeout);
            assert_eq!(settled, Ok(SettleOutcome::Settled), "a settlement");
            assert!(
                fx.row(task).0.woken,
                "the settlement wakes the running task"
            );
            kept("a settlement", version);

            let bound = fx.task();
            let last = fx.grants(bound, RESTART_BOUND);
            let (held, version) = fx.row(bound);
            fx.rig.observer().advance(fx.draw(1, LEASE_TERM_MS - 1));
            let expires_at = Timestamp::from_millis(fx.now().as_millis() + LEASE_TERM_MS);
            assert!(expires_at > last.expires_at, "the clock moved");
            let renewed = fx.kernel.renew(&last);
            let what = "a renewal at the bound takes its expiry from the moved clock";
            assert_eq!(
                renewed,
                Ok(Lease::new(bound, last.token, expires_at)),
                "{what}"
            );
            let renewed = renewed.map(|lease| lease.token);
            assert_eq!(
                renewed,
                Ok(last.token),
                "the last grant's holder renews at the bound"
            );
            let want = Task {
                lease_expires_at: Some(expires_at),
                ..held
            };
            let what = "a renewal at the bound puts the task row once, with the new expiry alone";
            assert_eq!(fx.row(bound), (want, version + 1), "{what}");
            assert_eq!(
                fx.row(bound).0.grants_since_step,
                RESTART_BOUND,
                "a renewal at the bound keeps the count"
            );
        }

        #[test]
        fn a_live_lease_answers_lease_held_ahead_of_the_bound() {
            let fx = Fx::new("a_live_lease_answers_lease_held_ahead_of_the_bound");
            let task = fx.task();
            let last = fx.grants(task, RESTART_BOUND);
            fx.rig.observer().advance(fx.draw(0, LEASE_TERM_MS));
            assert!(fx.now() <= last.expires_at, "the last lease is live");
            let id = fx.alert(task).id().unwrap();
            let (rival, store) = fx.rival();
            for _ in 0..2 {
                let call = || rival.claim(task);
                let caller = store.records();
                let want = KernelError::LeaseHeld;
                assert_refused(fx.rig.observer(), caller, &fx.rig.destination, want, call);
            }
            assert_eq!(
                fx.note(id),
                None,
                "a claim against a live lease writes no note"
            );
            let own = fx.kernel.claim(task);
            assert_eq!(
                own,
                Err(KernelError::RestartBound),
                "the holder's own claim"
            );
            let bound = RESTART_BOUND;
            let last = u64::MAX - 1;
            let rows = [
                (8, bound, true, KernelError::NotLeased, 8),
                (last, bound, false, KernelError::RestartBound, last),
                (last, bound - 1, false, KernelError::OutOfRange, last),
                (9, bound + 1, false, KernelError::RestartBound, 8),
                (
                    u64::from(u32::MAX),
                    u32::MAX,
                    false,
                    KernelError::RestartBound,
                    8,
                ),
            ];
            for (token, count, half, want, stand) in rows {
                let forged = fx.forged(token, count, half);
                let id = fx.alert_at(forged, stand).id().unwrap();
                let before = fx.row(forged);
                let (answer, calls) = fx.measured(|| fx.kernel.claim(forged));
                assert_eq!(fx.row(forged), before, "a refusal writes no task row");
                let row = format!("token {token}, count {count}, half lease {half}");
                assert_eq!(answer, Err(want.clone()), "{row}");
                let clock = usize::from(want != KernelError::NotLeased);
                assert_eq!(
                    calls.clock_reads, clock,
                    "{row}: half a lease answers ahead of the clock read"
                );
                let noted = fx.note(id).is_some();
                assert_eq!(noted, want == KernelError::RestartBound, "{row}: the note");
            }
            assert!(
                fx.note(id).is_some(),
                "the holder's refusal writes the note"
            );

            let done = fx.forged(8, bound, true);
            let mut row = fx.row(done).0;
            row.state = TaskState::Done;
            fx.rig.put(Record::Task(row));
            let (_, calls) = fx.measured(|| fx.refused(done, KernelError::IllegalTransition));
            assert_eq!(
                calls.clock_reads, 0,
                "a done task answers ahead of half a lease and of the clock read"
            );

            let (below, at_bound) = (fx.task(), fx.task());
            let latest = Timestamp::from_millis(u64::MAX - LEASE_TERM_MS);
            fx.rig.observer().set(latest);
            assert_eq!(fx.now(), latest, "a clock at which no lease's expiry fits");
            let rows = [
                (below, bound - 1, KernelError::OutOfRange),
                (at_bound, bound, KernelError::RestartBound),
            ];
            for (task, count, want) in rows {
                fx.forge(task, 8, count, false);
                let id = fx.alert(task).id().unwrap();
                let answer = fx.kernel.claim(task);
                let row = format!("count {count} at the latest clock");
                assert_eq!(answer, Err(want.clone()), "{row}");
                let noted = fx.note(id).is_some();
                assert_eq!(noted, want == KernelError::RestartBound, "{row}: the note");
            }
        }

        #[test]
        fn a_step_racing_the_refusal_wins() {
            let fx = Fx::new("a_step_racing_the_refusal_wins");
            let task = fx.task();
            let last = fx.grants(task, RESTART_BOUND);
            fx.expire();
            let id = fx.alert(task).id().unwrap();
            let peer = Arc::new(fx.rig.other_worker());
            let (stepper, held) = (peer.clone(), last.clone());
            fx.store.before_commit(move || {
                assert_eq!(
                    stepper.commit_step(&held, continuing()),
                    Ok(()),
                    "the peer's step"
                );
            });
            let (answer, calls) = fx.measured(|| fx.kernel.claim(task));
            let lease = answer.expect("the next attempt reads the count the step set");
            assert!(lease.token > last.token, "a grant at the next token");
            let commits = vec![Err(CommitError::Conflict(Key::Task(task))), Ok(())];
            assert_eq!(
                calls.commits, commits,
                "the note's commit fails on the task's version"
            );
            assert_eq!(calls.puts, [(fx.row(task).0.compartment, text())]);
            assert_eq!(
                fx.row(task).0.grants_since_step,
                1,
                "the step's 0, then the grant"
            );
            assert_eq!(fx.note(id), None, "no note stands");

            let task = fx.task();
            fx.grants(task, RESTART_BOUND);
            fx.expire();
            let id = fx.alert(task).id().unwrap();
            fx.blobs.refusing.store(true, Ordering::SeqCst);
            let (_, calls) = fx.measured(|| fx.refused(task, KernelError::Unavailable));
            assert_eq!(calls.puts.len(), 1, "the text's put is refused");
            fx.blobs.refusing.store(false, Ordering::SeqCst);
            fx.store
                .fail_get_of(Key::Note(id), PortErrorKind::Unavailable);
            let (_, calls) = fx.measured(|| fx.refused(task, KernelError::Unavailable));
            assert_eq!(calls.puts, [], "a failed lookup of the note puts no text");
            assert_eq!(fx.note(id), None, "no note stands");
            assert_eq!(fx.kernel.claim(task), Err(KernelError::RestartBound));
            assert!(
                fx.note(id).is_some(),
                "the blob store's return admits the note"
            );

            let task = fx.task();
            fx.grants(task, RESTART_BOUND);
            fx.expire();
            let id = fx.alert(task).id().unwrap();
            let (bent, clock) = fx.bent(0);
            clock.clock_fails.store(true, Ordering::SeqCst);
            let before = snapshot(fx.rig.observer());
            let (answer, calls) = fx.measured(|| bent.claim(task));
            let what = "a failed clock read at the bound";
            assert_eq!(answer, Err(KernelError::Unavailable), "{what}");
            let fired = !clock.clock_fails.load(Ordering::SeqCst);
            assert!(fired, "{what}: the claim read the failing clock");
            let failed = Calls {
                gets: vec![Key::Scope(ScopeId::STORE), Key::Task(task)],
                clock_reads: 1,
                commits: vec![],
                puts: vec![],
            };
            assert_eq!(
                calls, failed,
                "{what}: two reads and the clock, no lookup of the note, no put and no commit"
            );
            assert_eq!(snapshot(fx.rig.observer()), before, "{what}: no record");
            assert_eq!(fx.note(id), None, "{what}: no note");
            assert_eq!(bent.claim(task), Err(KernelError::RestartBound));
            assert!(fx.note(id).is_some(), "the clock's return admits the note");

            let far = fx.forged(8, RESTART_BOUND, false);
            let mut row = fx.row(far).0;
            row.created_at = Timestamp::from_millis(1 << 48);
            fx.rig.put(Record::Task(row));
            assert_eq!(fx.alert(far).id(), None, "an onset past the id range");
            let (_, calls) = fx.measured(|| fx.refused(far, KernelError::OutOfRange));
            let reads = vec![Key::Scope(ScopeId::STORE), Key::Task(far)];
            let what = "an id past the range: no lookup, no put and no commit";
            let unwritten = (reads, vec![], vec![]);
            assert_eq!((calls.gets, calls.commits, calls.puts), unwritten, "{what}");

            let task = fx.task();
            fx.grants(task, RESTART_BOUND);
            fx.expire();
            let id = fx.alert(task).id().unwrap();
            let before = fx.row(task).0;
            for _ in 0..ATTEMPTS {
                let row = Record::Task(fx.row(task).0);
                fx.store.before_commit(peer_put(&fx.rig, row));
            }
            let (answer, calls) = fx.measured(|| fx.kernel.claim(task));
            let what = "a note's commit that conflicts on every attempt";
            assert_eq!(answer, Err(KernelError::Contended), "{what}");
            let conflicts = vec![Err(CommitError::Conflict(Key::Task(task))); ATTEMPTS];
            assert_eq!(
                calls.commits, conflicts,
                "{what}: each on the task's version"
            );
            let fixed = (before.compartment, text());
            let strays: Vec<_> = calls.puts.iter().filter(|put| **put != fixed).collect();
            assert_eq!(
                strays,
                Vec::<&(CompartmentId, Vec<u8>)>::new(),
                "{what}: each put is the restart alert's text in the task's compartment"
            );
            assert_eq!(
                fx.row(task).0,
                before,
                "{what}: nothing granted, the count kept"
            );
            assert_eq!(fx.note(id), None, "{what}: no note");

            let task = fx.task();
            fx.grants(task, RESTART_BOUND);
            fx.expire();
            let id = fx.alert(task).id().unwrap();
            let before = fx.row(task);
            fx.store.lose_commit_reply_after(0);
            let (answer, calls) = fx.measured(|| fx.kernel.claim(task));
            let what = "a note's commit that applies and loses its reply";
            assert_eq!(answer, Err(KernelError::Unavailable), "{what}");
            assert_eq!(calls.commits, vec![Err(CommitError::Unavailable)], "{what}");
            assert_eq!(fx.row(task), before, "{what}: the task row is equal");
            assert!(fx.note(id).is_some(), "{what}: the note stands");
            let recorded = StandingAlert::new(fx.alert(task), true);
            assert!(fx.restart_alerts().contains(&recorded), "{what}: recorded");
            let (_, calls) = fx.measured(|| fx.refused(task, KernelError::RestartBound));
            let what = "the stand's next refusal finds the note";
            assert_eq!((calls.commits, calls.puts), (vec![], vec![]), "{what}");

            let task = fx.task();
            let (before, version) = fx.row(task);
            fx.store.lose_commit_reply_after(0);
            let lost = fx.kernel.claim(task);
            assert_eq!(
                lost,
                Err(KernelError::Unavailable),
                "a grant that loses its reply"
            );
            let (row, stored) = fx.row(task);
            let spent = (row.grants_since_step, row.fencing_token, stored);
            let token = before.fencing_token.successor().unwrap();
            let what = "the applied grant spends one count";
            assert_eq!(
                spent,
                (before.grants_since_step + 1, token, version + 1),
                "{what}"
            );

            let fx = Fx::new("a_step_racing_the_refusal_wins, a refused note commit");
            let task = fx.task();
            fx.grants(task, RESTART_BOUND);
            fx.expire();
            let id = fx.alert(task).id().unwrap();
            let before = fx.row(task);
            let handle = fx.store.records();
            handle.kill_after(handle.commits());
            let (answer, calls) = fx.measured(|| fx.kernel.claim(task));
            let what = "a note's commit that the store refuses before it applies";
            assert_eq!(answer, Err(KernelError::Unavailable), "{what}");
            assert_eq!(calls.commits, vec![Err(CommitError::Unavailable)], "{what}");
            assert_eq!(fx.row(task), before, "{what}: the task row is equal");
            assert_eq!(fx.note(id), None, "{what}: no note stands");
            let (rival, _) = fx.rival();
            let refused = rival.claim(task);
            let what = "a live handle's claim writes the note";
            assert_eq!(refused, Err(KernelError::RestartBound), "{what}");
            assert!(fx.note(id).is_some(), "{what}");
            assert_eq!(fx.notes(), 1, "{what}: one note");
        }

        #[test]
        fn status_lists_a_task_at_the_bound_until_its_cancel() {
            let fx = Fx::new("status_lists_a_task_at_the_bound_until_its_cancel");
            let (live, expired) = (fx.task(), fx.task());
            fx.grants(expired, RESTART_BOUND);
            fx.expire();
            let last = fx.grants(live, RESTART_BOUND);
            assert!(
                fx.now() <= last.expires_at,
                "the live task's last lease is live"
            );
            let standing = |task, recorded| StandingAlert::new(fx.alert(task), recorded);
            let others = [AlertKind::StaleIntake, AlertKind::OldWork];
            for (reading, paused) in [(0, false), (1, false), (2, true)] {
                if paused {
                    fx.pause();
                }
                let before = snapshot(fx.rig.observer());
                let (status, calls) = fx.measured(|| fx.kernel.status().unwrap());
                let kinds: Vec<_> = status.alerts.iter().map(|one| one.alert.kind()).collect();
                let what = format!("reading {reading}, paused {paused}");
                assert_eq!(status.paused_at.is_some(), paused, "{what}");
                let sources = usize::from(paused);
                assert_eq!(kinds[0] == AlertKind::Pause, paused, "{what}: {kinds:?}");
                let source = others.contains(&kinds[sources]);
                assert!(source, "{what}: the source's alerts ahead: {kinds:?}");
                let listed = vec![standing(expired, false)];
                let restarts = restarts_of(&status.alerts);
                assert_eq!(
                    restarts, listed,
                    "{what}: the expired task alone, unrecorded"
                );
                let (writes, puts) = (calls.commits, calls.puts);
                assert_eq!((writes, puts), (vec![], vec![]), "{what} writes nothing");
                assert_eq!(snapshot(fx.rig.observer()), before, "{what}");
                if paused {
                    fx.resume();
                }
            }
            let id = fx.alert(expired).id().unwrap();
            assert_eq!(fx.note(id), None, "status writes no note");
            assert_eq!(fx.kernel.claim(expired), Err(KernelError::RestartBound));
            let recorded = vec![standing(expired, true)];
            let note = Key::Note(id);
            let rows = (fx.row(expired), fx.rig.row(&note));
            let before = snapshot(fx.rig.observer());
            let (status, calls) = fx.measured(|| fx.kernel.status().unwrap());
            let what = "a reading that finds the stand's note";
            assert_eq!(restarts_of(&status.alerts), recorded, "{what} lists it");
            assert_eq!(
                (calls.commits, calls.puts),
                (vec![], vec![]),
                "{what} attempts no commit and puts no blob"
            );
            assert_eq!(
                (fx.row(expired), fx.rig.row(&note)),
                rows,
                "{what} leaves the task row at its version and the note as written"
            );
            assert_eq!(snapshot(fx.rig.observer()), before, "{what}");
            assert_eq!(fx.restart_alerts(), recorded, "recorded behind the refusal");
            let past = last.expires_at.as_millis() + fx.draw(1, 1_000);
            fx.rig.observer().set(Timestamp::from_millis(past));
            let both = vec![standing(expired, true), standing(live, false)];
            assert_eq!(fx.restart_alerts(), both, "in the index's order");
            assert_eq!(fx.kernel.cancel_task(expired), Ok(()));
            let listed = vec![standing(live, false)];
            assert_eq!(
                fx.restart_alerts(),
                listed,
                "a cancelled task is listed no more"
            );
            let (cancelled, _) = fx.row(expired);
            let kept = (cancelled.state, cancelled.grants_since_step);
            assert_eq!(
                kept,
                (TaskState::Cancelled, RESTART_BOUND),
                "the cancel keeps the count"
            );
            let (_, calls) = fx.measured(|| fx.refused(expired, KernelError::IllegalTransition));
            assert_eq!(
                calls.clock_reads, 0,
                "a cancelled task answers ahead of the clock read"
            );
            assert_eq!(fx.kernel.cancel_task(live), Ok(()));

            let counts = [RESTART_BOUND, RESTART_BOUND + 1, u32::MAX];
            let mut walked = Vec::new();
            for n in 0..=PageLimit::MAX.get() {
                if n == 1 {
                    fx.forged(8, RESTART_BOUND - 1, false);
                }
                let count = counts[n % counts.len()];
                let forged = fx.forged(u64::from(count), count, false);
                walked.push(StandingAlert::new(fx.alert_at(forged, 8), false));
            }
            let before = snapshot(fx.rig.observer());
            let (listed, calls) = fx.measured(|| fx.restart_alerts());
            assert_eq!(
                listed, walked,
                "every task at the bound past the first page, in order"
            );
            assert_eq!(
                (calls.commits, calls.puts),
                (vec![], vec![]),
                "the walk writes nothing"
            );
            assert_eq!(snapshot(fx.rig.observer()), before);

            fx.rig.observer().advance(fx.draw(2, 1_000));
            let at = fx.now();
            let Alert::RestartBound { task: head, .. } = walked[0].alert else {
                panic!("a restart alert: {:?}", walked[0]);
            };
            let (original, _) = fx.row(head);
            let mut renewed = original.clone();
            renewed.lease_expires_at = Some(Timestamp::from_millis(at.as_millis() - 1));
            let renewal = peer_put(&fx.rig, Record::Task(renewed));
            let (bent, pages) = fx.bent(2);
            pages.queue(move |store, through, after| {
                let page =
                    store.records_due(DueIndex::AtRestartBound, through, after, PageLimit::MAX);
                renewal();
                page.unwrap()
            });
            let (status, calls) = fx.measured(|| bent.status().unwrap());
            let what = "a row a commit moves behind the first page lists its task once";
            assert_eq!(restarts_of(&status.alerts), walked, "{what}");
            assert_eq!((calls.commits, calls.puts), (vec![], vec![]), "{what}");
            assert_eq!(*locked(&pages.due_reads), 2, "{what}: two pages");
            let mut moved = walked[1..].to_vec();
            moved.push(walked[0].clone());
            assert_eq!(
                fx.restart_alerts(),
                moved,
                "the moved row stands behind the first page"
            );
            fx.rig.put(Record::Task(original));

            let edge = fx.forged(8, RESTART_BOUND, false);
            let mut row = fx.row(edge).0;
            let start = fx.now();
            row.lease_expires_at = Some(start);
            fx.rig.put(Record::Task(row));
            let clock = fx.rig.worker_store();
            let (bent, pages) = fx.bent(2);
            pages.queue(move |store, through, after| {
                let page =
                    store.records_due(DueIndex::AtRestartBound, through, after, PageLimit::MAX);
                clock.advance(1);
                page.unwrap()
            });
            let (status, _) = fx.measured(|| bent.status().unwrap());
            let what = "the clock moves between the walk's pages";
            assert_eq!(status.at, start, "{what}: the cutoff is the first reading");
            assert_eq!(*locked(&pages.due_reads), 2, "{what}: two pages");
            assert!(fx.now() > start, "{what}");
            assert_eq!(
                restarts_of(&status.alerts),
                walked,
                "{what}: due past the cutoff"
            );
            let mut later = walked.clone();
            later.push(standing(edge, false));
            assert_eq!(fx.restart_alerts(), later, "a fresh reading lists it");
            assert_eq!(fx.kernel.cancel_task(edge), Ok(()));

            let held = fx.task();
            fx.grants(held, RESTART_BOUND);
            let done = fx.task();
            let mut finished = fx.row(done).0;
            finished.state = TaskState::Done;
            fx.rig.put(Record::Task(finished));
            let (bent, pages) = fx.bent(1);
            pages.queue(|store, through, _| {
                let page = |after: Option<&(Timestamp, Key)>| {
                    let index = DueIndex::AtRestartBound;
                    store
                        .records_due(index, through, after, PageLimit::MAX)
                        .unwrap()
                };
                let mut long = page(None);
                let next = page(Some(&due_pair(long.last().unwrap())));
                long.push(next[0].clone());
                long
            });
            fx.walk_refused(&bent, &pages, "a page one row longer than its limit");
            let below = fx.forged(8, RESTART_BOUND - 1, false);
            for (task, what) in [
                (held, "a row due past the cutoff"),
                (done, "a row of no index time"),
                (below, "a claimable row below the bound"),
            ] {
                let (bent, pages) = fx.bent(1);
                pages.queue(move |store, _, _| vec![store.get(&Key::Task(task)).unwrap().unwrap()]);
                fx.walk_refused(&bent, &pages, what);
            }
            let (bent, pages) = fx.bent(2);
            pages.queue(|store, through, after| {
                let index = DueIndex::AtRestartBound;
                store
                    .records_due(index, through, after, PageLimit::MAX)
                    .unwrap()
            });
            pages.queue(|store, through, _| {
                let index = DueIndex::AtRestartBound;
                store
                    .records_due(index, through, None, PageLimit::MAX)
                    .unwrap()
            });
            fx.walk_refused(&bent, &pages, "a second page that repeats the first");

            let fx =
                Fx::new("status_lists_a_task_at_the_bound_until_its_cancel, behind a page below");
            for _ in 0..PageLimit::MAX.get() {
                fx.task();
            }
            fx.rig.observer().advance(fx.draw(1, 1_000));
            let tail = fx.forged(8, RESTART_BOUND, false);
            fx.rig.observer().advance(fx.draw(1, 1_000));
            let (bent, pages) = fx.bent(2);
            let claimable = fx.store.due_reads(DueIndex::ClaimableFrom);
            let (status, calls) = fx.measured(|| bent.status().unwrap());
            let what = "a task at the bound behind a full page below the bound";
            let listed = vec![StandingAlert::new(fx.alert(tail), false)];
            assert_eq!(restarts_of(&status.alerts), listed, "{what}");
            assert_eq!(*locked(&pages.due_reads), 1, "{what}: one page");
            assert_eq!(
                fx.store.due_reads(DueIndex::ClaimableFrom),
                claimable,
                "{what}: no read of the claimable index"
            );
            assert_eq!((calls.commits, calls.puts), (vec![], vec![]), "{what}");
        }

        #[test]
        fn the_rest_doubles_to_its_ceiling_and_a_step_sets_it_back() {
            let fx = Fx::new("the_rest_doubles_to_its_ceiling_and_a_step_sets_it_back");
            let task = fx.task();
            let last = fx.grants(task, RESTART_BOUND);
            fx.rig.observer().advance(fx.draw(1, LEASE_TERM_MS - 1));
            let mut lease = fx.kernel.renew(&last).expect("a renewal at the bound");
            assert!(
                lease.expires_at > last.expires_at,
                "the renewal moves the expiry"
            );
            let at = |millis: u64| fx.rig.observer().set(Timestamp::from_millis(millis));
            let terms = [10, 10, 20, 40, 80, 160, 320, 320, 320];
            for (count, terms) in (RESTART_BOUND..).zip(terms) {
                let row = format!("count {count}, a rest of {terms} lease terms");
                let (before, _) = fx.row(task);
                assert_eq!(before.grants_since_step, count, "{row}");
                assert_eq!(before.lease_expires_at, Some(lease.expires_at), "{row}");
                let expiry = lease.expires_at.as_millis();
                let end = expiry + terms * LEASE_TERM_MS;
                at(expiry + fx.draw(1, terms * LEASE_TERM_MS));
                let inside = fx.kernel.claim(task);
                assert_eq!(
                    inside,
                    Err(KernelError::RestartBound),
                    "{row}: inside the rest"
                );
                at(end);
                fx.refused(task, KernelError::RestartBound);
                at(end + 1);
                let (granted, calls) = fx.measured(|| fx.kernel.claim(task));
                lease = granted.unwrap_or_else(|error| panic!("{row}: past the rest: {error:?}"));
                let reads = vec![Key::Scope(ScopeId::STORE), Key::Task(task)];
                assert_eq!(calls.gets, reads, "{row}: the grant reads no note");
                let one = (1, vec![Ok(())], vec![]);
                let what = "one clock read, one commit and no put";
                assert_eq!(
                    (calls.clock_reads, calls.commits, calls.puts),
                    one,
                    "{row}: {what}"
                );
                let (after, _) = fx.row(task);
                assert_eq!(
                    after.grants_since_step,
                    count + 1,
                    "{row}: the count one higher"
                );
                let next = before.fencing_token.successor().unwrap();
                assert_eq!((lease.token, after.fencing_token), (next, next), "{row}");
                let expires_at = Timestamp::from_millis(end + 1 + LEASE_TERM_MS);
                assert_eq!(lease.expires_at, expires_at, "{row}: the grant's expiry");
                if count == RESTART_BOUND {
                    at(expires_at.as_millis());
                    let what = "at the expiry of the first grant behind a rest";
                    let (rival, store) = fx.rival_on_blobs();
                    let caller = store.records();
                    let held = KernelError::LeaseHeld;
                    let call = || rival.claim(task);
                    let (attempts, puts) =
                        (store.commit_attempts().len(), locked(&fx.blobs.puts).len());
                    assert_refused(fx.rig.observer(), caller, &fx.rig.destination, held, call);
                    let tried = (store.commit_attempts().len(), locked(&fx.blobs.puts).len());
                    assert_eq!(tried, (attempts, puts), "{what}: the rival tries no write");
                    let own = || fx.refused(task, KernelError::RestartBound);
                    let (_, calls) = fx.measured(own);
                    let none = (vec![], vec![]);
                    assert_eq!(
                        (calls.commits, calls.puts),
                        none,
                        "{what}: the holder's own"
                    );
                }
            }
            assert_eq!(fx.notes(), 1, "one note for the stand");
            let stepped = fx.kernel.commit_step(&lease, continuing());
            assert_eq!(stepped, Ok(()), "a step under the last grant's token");
            assert_eq!(fx.row(task).0.grants_since_step, 0, "the step stores 0");
            fx.expire();
            let lease = fx.grants(task, RESTART_BOUND);
            let stand = fx.alert_at(task, lease.token.get());
            let end = lease.expires_at.as_millis() + 10 * LEASE_TERM_MS;
            at(end);
            let refused = fx.kernel.claim(task);
            let what = "the next stand rests ten lease terms";
            assert_eq!(refused, Err(KernelError::RestartBound), "{what}");
            at(end + 1);
            let granted = fx.kernel.claim(task);
            let granted = granted.unwrap_or_else(|error| panic!("{what}: {error:?}"));
            assert_eq!(fx.row(task).0.grants_since_step, RESTART_BOUND + 1);
            assert_eq!(fx.notes(), 2, "the next stand's note");
            at(granted.expires_at.as_millis() + 1);
            let what = "inside the next stand's second rest";
            let (_, calls) = fx.measured(|| fx.refused(task, KernelError::RestartBound));
            let reads = vec![
                Key::Scope(ScopeId::STORE),
                Key::Task(task),
                Key::Note(stand.id().unwrap()),
            ];
            let found = (reads, vec![], vec![]);
            assert_eq!((calls.gets, calls.commits, calls.puts), found, "{what}");
            let recorded = vec![StandingAlert::new(stand, true)];
            assert_eq!(fx.restart_alerts(), recorded, "{what}: the stand's alert");
            assert_eq!(fx.notes(), 2, "{what}: no further note");
        }

        #[test]
        fn a_stand_keeps_one_note_and_one_alert_across_its_rests() {
            let fx = Fx::new("a_stand_keeps_one_note_and_one_alert_across_its_rests");
            let task = fx.task();
            let first = fx.grants(task, RESTART_BOUND);
            let alert = fx.alert_at(task, first.token.get());
            let id = alert.id().unwrap();
            let compartment = fx.row(task).0.compartment;
            let unrecorded = vec![StandingAlert::new(alert.clone(), false)];
            let recorded = vec![StandingAlert::new(alert, true)];
            let at = |millis: u64| fx.rig.observer().set(Timestamp::from_millis(millis));
            let rest =
                |lease: &Lease, terms: u64| lease.expires_at.as_millis() + terms * LEASE_TERM_MS;

            fx.blobs.refusing.store(true, Ordering::SeqCst);
            at(first.expires_at.as_millis() + fx.draw(1, 10 * LEASE_TERM_MS));
            let (_, calls) = fx.measured(|| fx.refused(task, KernelError::Unavailable));
            assert_eq!(
                calls.puts,
                [(compartment, text())],
                "the refused put of the text"
            );
            assert_eq!(
                (fx.note(id), fx.notes()),
                (None, 0),
                "no note while the put fails"
            );
            assert_eq!(fx.restart_alerts(), unrecorded, "the stand, unrecorded");
            at(rest(&first, 10) + 1);
            let what = "past the first rest, ahead of its grant";
            assert_eq!(fx.restart_alerts(), unrecorded, "{what}");
            let (granted, calls) = fx.measured(|| fx.kernel.claim(task));
            let second = granted.expect("a grant behind the first rest");
            assert_eq!(
                (calls.puts, fx.notes()),
                (vec![], 0),
                "a grant writes no note"
            );
            assert_eq!(
                fx.restart_alerts(),
                vec![],
                "under the live lease of the grant"
            );
            at(second.expires_at.as_millis());
            assert_eq!(fx.restart_alerts(), vec![], "at the lease's expiry");
            at(second.expires_at.as_millis() + 1);
            let what = "one millisecond past the expiry, the stand's alert again";
            assert_eq!(fx.restart_alerts(), unrecorded, "{what}");

            fx.blobs.refusing.store(false, Ordering::SeqCst);
            fx.rig
                .observer()
                .advance(fx.draw(0, 10 * LEASE_TERM_MS - 1));
            let (answer, calls) = fx.measured(|| fx.kernel.claim(task));
            let what = "the first refusal that finds the blob store answering";
            assert_eq!(answer, Err(KernelError::RestartBound), "{what}");
            let reads = vec![Key::Scope(ScopeId::STORE), Key::Task(task), Key::Note(id)];
            let wrote = (reads, vec![Ok(())], vec![(compartment, text())]);
            assert_eq!((calls.gets, calls.commits, calls.puts), wrote, "{what}");
            assert!(
                fx.note(id).is_some(),
                "{what} writes the note at the stand's id"
            );
            assert_eq!(fx.restart_alerts(), recorded, "the stand, recorded");

            at(rest(&second, 10) + 1);
            let what = "past the second rest, ahead of its grant";
            assert_eq!(fx.restart_alerts(), recorded, "{what}");
            let third = fx
                .kernel
                .claim(task)
                .expect("a grant behind the second rest");
            assert_eq!(
                third.token.get(),
                first.token.get() + 2,
                "the third grant's token"
            );
            assert_eq!(fx.row(task).0.grants_since_step, RESTART_BOUND + 2);
            at(third.expires_at.as_millis() + fx.draw(1, 20 * LEASE_TERM_MS));
            let (_, calls) = fx.measured(|| fx.refused(task, KernelError::RestartBound));
            let reads = vec![Key::Scope(ScopeId::STORE), Key::Task(task), Key::Note(id)];
            let what = "a refusal at a later token finds the note";
            assert_eq!((calls.gets, calls.puts), (reads, vec![]), "{what}");
            assert_eq!(fx.restart_alerts(), recorded, "{what}: one alert");
            assert_eq!(fx.notes(), 1, "one note for the stand");
        }

        #[test]
        fn a_pause_and_a_cancel_win_behind_the_rest() {
            let fx = Fx::new("a_pause_and_a_cancel_win_behind_the_rest");
            let (rested, cancelled, resting) = (fx.task(), fx.task(), fx.task());
            let mut ends = Vec::new();
            for task in [rested, cancelled] {
                let last = fx.grants(task, RESTART_BOUND);
                assert_eq!(fx.kernel.claim(task), Err(KernelError::RestartBound));
                ends.push(last.expires_at.as_millis() + 10 * LEASE_TERM_MS);
                fx.expire();
            }
            let past = ends.iter().max().unwrap() + fx.draw(1, 1_000);
            fx.rig.observer().set(Timestamp::from_millis(past));
            fx.grants(resting, RESTART_BOUND);
            fx.expire();
            assert_eq!(
                fx.kernel.cancel_task(cancelled),
                Ok(()),
                "the operator's cancel"
            );
            let before = [rested, cancelled, resting].map(|task| fx.row(task));
            fx.pause();
            let one_read = Calls {
                gets: vec![Key::Scope(ScopeId::STORE)],
                clock_reads: 0,
                commits: vec![],
                puts: vec![],
            };
            for task in [rested, cancelled, resting] {
                let (_, calls) = fx.measured(|| fx.refused(task, KernelError::Paused));
                assert_eq!(calls, one_read, "{task:?}: one read of the store's row");
            }
            fx.resume();
            let paused = fx.store_paused(Some(fx.now()));
            fx.store
                .before_commit(peer_put(&fx.rig, Record::Scope(paused.clone())));
            let (answer, calls) = fx.measured(|| fx.kernel.claim(rested));
            let what = "a pause inside the grant's commit behind the rest";
            assert_eq!(answer, Err(KernelError::Paused), "{what}");
            let conflict = vec![Err(CommitError::Conflict(Key::Scope(ScopeId::STORE)))];
            assert_eq!(calls.commits, conflict, "{what} fails the commit");
            assert_eq!(fx.store_row().map(|(row, _)| row), Some(paused), "{what}");
            let after = [rested, cancelled, resting].map(|task| fx.row(task));
            assert_eq!(after, before, "no claim writes a task row under the pause");
            fx.resume();
            let (_, calls) = fx.measured(|| fx.refused(cancelled, KernelError::IllegalTransition));
            assert_eq!(
                calls.clock_reads, 0,
                "a cancelled task answers ahead of the clock read"
            );
            let refused = fx.kernel.claim(resting);
            assert_eq!(refused, Err(KernelError::RestartBound), "inside its rest");
            let lease = fx
                .kernel
                .claim(rested)
                .expect("the claim behind the resume");
            let (row, _) = fx.row(rested);
            let want = (
                TaskState::Running,
                Some(fx.worker),
                RESTART_BOUND + 1,
                lease.token,
            );
            let got = (
                row.state,
                row.lease_holder,
                row.grants_since_step,
                row.fencing_token,
            );
            assert_eq!(got, want, "the grant behind the rest and the resume");
        }

        #[test]
        fn a_takeover_behind_the_rest_names_its_worker_and_fences_the_last_holder() {
            let name = "a_takeover_behind_the_rest_names_its_worker_and_fences_the_last_holder";
            let fx = Fx::new(name);
            let task = fx.task();
            let last = fx.grants(task, RESTART_BOUND);
            let (taker, _) = fx.rival_on_blobs();
            let end = last.expires_at.as_millis() + 10 * LEASE_TERM_MS;
            fx.rig.observer().set(Timestamp::from_millis(end));
            let what = "another worker's claim on the rest's last millisecond";
            assert_eq!(taker.claim(task), Err(KernelError::RestartBound), "{what}");
            assert_eq!(fx.notes(), 1, "{what} writes the stand's note");
            let (before, _) = fx.row(task);
            assert_eq!(before.lease_holder, Some(fx.worker), "the last holder");
            let past = end + fx.draw(1, 1_000);
            fx.rig.observer().set(Timestamp::from_millis(past));
            let taken = taker.claim(task);
            let taken = taken.expect("another worker's claim behind the rest");
            let (after, _) = fx.row(task);
            let what = "the takeover behind the rest";
            assert!(after.lease_holder.is_some(), "{what} stores a holder");
            assert_ne!(
                after.lease_holder, before.lease_holder,
                "{what}: its worker"
            );
            let next = before.fencing_token.successor().unwrap();
            let stored = (
                taken.token,
                after.fencing_token,
                after.grants_since_step,
                after.lease_expires_at,
            );
            let expires_at = Timestamp::from_millis(past + LEASE_TERM_MS);
            let want = (next, next, RESTART_BOUND + 1, Some(expires_at));
            assert_eq!(stored, want, "{what}");

            let what = "under the taker's live lease";
            fx.refused(task, KernelError::LeaseHeld);
            let renewed = fx.kernel.renew(&last);
            assert_eq!(
                renewed,
                Err(KernelError::LeaseLost),
                "{what}: the last token"
            );
            let stepped = fx.kernel.commit_step(&last, continuing());
            assert_eq!(
                stepped,
                Err(KernelError::LeaseLost),
                "{what}: the last token"
            );
            let own = taker.claim(task);
            assert_eq!(own, Err(KernelError::RestartBound), "{what}: its own claim");
            assert_eq!(
                fx.row(task).0,
                after,
                "{what}: no refused call writes the row"
            );
            assert_eq!(taker.commit_step(&taken, continuing()), Ok(()), "{what}");
            assert_eq!(fx.row(task).0.grants_since_step, 0, "the step stores 0");
            assert_eq!(fx.notes(), 1, "one note for the stand");
        }

        #[test]
        fn a_count_at_its_greatest_value_rests_at_the_ceiling_and_stays() {
            let fx = Fx::new("a_count_at_its_greatest_value_rests_at_the_ceiling_and_stays");
            let task = fx.forged(8, u32::MAX, false);
            let id = fx.alert_at(task, 0).id().unwrap();
            assert_ne!(
                fx.alert(task).id(),
                Some(id),
                "the row's own token takes another id"
            );
            fx.rig.observer().advance(fx.draw(0, 1_000));
            let answer = fx.kernel.claim(task);
            assert_eq!(answer, Err(KernelError::RestartBound), "the rest");
            assert!(fx.note(id).is_some(), "the note at the id of token 0");
            for grant in 1..=3_u64 {
                let what = format!("grant {grant}");
                let (row, _) = fx.row(task);
                let end = row.lease_expires_at.unwrap().as_millis() + 320 * LEASE_TERM_MS;
                fx.rig.observer().set(Timestamp::from_millis(end));
                fx.refused(task, KernelError::RestartBound);
                fx.rig.observer().set(Timestamp::from_millis(end + 1));
                let lease = fx.kernel.claim(task);
                let lease = lease.unwrap_or_else(|error| panic!("{what}: {error:?}"));
                let (granted, _) = fx.row(task);
                let next = row.fencing_token.successor().unwrap();
                let stored = (
                    granted.grants_since_step,
                    granted.fencing_token,
                    lease.token,
                );
                let what = format!("{what}: the same count and the next token");
                assert_eq!(stored, (u32::MAX, next, next), "{what}");
            }
            assert_eq!(fx.notes(), 1, "one note at the id of token 0");

            let what = "a pending row at the bound with no lease";
            let (bare, below) = (fx.task(), fx.task());
            for (task, count) in [(bare, RESTART_BOUND), (below, RESTART_BOUND - 1)] {
                let (mut row, _) = fx.row(task);
                row.fencing_token = FencingToken::new(u64::from(count)).unwrap();
                row.grants_since_step = count;
                fx.rig.put(Record::Task(row));
            }
            fx.rig.observer().advance(fx.draw(1, 1_000));
            let before = fx.row(bare);
            assert_eq!(
                fx.kernel.claim(bare),
                Err(KernelError::RestartBound),
                "{what}"
            );
            assert_eq!(fx.row(bare), before, "{what}: the row unchanged");
            let id = fx.alert_at(bare, u64::from(RESTART_BOUND)).id().unwrap();
            assert!(fx.note(id).is_some(), "{what}: the stand's note");
            fx.rig.observer().advance(400 * LEASE_TERM_MS);
            fx.refused(bare, KernelError::RestartBound);
            let granted = fx.kernel.claim(below);
            assert!(granted.is_ok(), "{what}, one below the bound: {granted:?}");
        }

        #[test]
        fn a_count_at_its_greatest_value_moves_the_stand_s_token_with_a_high_token() {
            let name = "a_count_at_its_greatest_value_moves_the_stand_s_token_with_a_high_token";
            let fx = Fx::new(name);
            let max = u64::from(u32::MAX);
            let task = fx.forged(max, u32::MAX, false);
            let eight = fx.alert_at(task, 8);
            fx.rig.observer().advance(fx.draw(0, 1_000));
            assert_eq!(fx.kernel.claim(task), Err(KernelError::RestartBound));
            assert!(
                fx.note(eight.id().unwrap()).is_some(),
                "the note at token 8"
            );
            let (row, _) = fx.row(task);
            let end = row.lease_expires_at.unwrap().as_millis() + 320 * LEASE_TERM_MS;
            fx.rig.observer().set(Timestamp::from_millis(end + 1));
            let (granted, calls) = fx.measured(|| fx.kernel.claim(task));
            let lease = granted.expect("a grant behind the ceiling's rest");
            assert_eq!(
                (calls.puts, fx.notes()),
                (vec![], 1),
                "a grant writes no note"
            );
            let (row, _) = fx.row(task);
            let stored = (row.grants_since_step, row.fencing_token.get());
            assert_eq!(
                stored,
                (u32::MAX, max + 1),
                "the same count and the next token"
            );
            let nine = fx.alert_at(task, 9);
            let past = lease.expires_at.as_millis() + 1;
            fx.rig.observer().set(Timestamp::from_millis(past));
            let what = "the stand's token moves to 9";
            let unrecorded = vec![StandingAlert::new(nine.clone(), false)];
            assert_eq!(fx.restart_alerts(), unrecorded, "{what}");
            assert_eq!(fx.kernel.claim(task), Err(KernelError::RestartBound));
            let both = (fx.note(eight.id().unwrap()), fx.note(nine.id().unwrap()));
            assert!(both.0.is_some() && both.1.is_some(), "{what}: two notes");
            assert_eq!(fx.notes(), 2, "{what}: two notes");
            let recorded = vec![StandingAlert::new(nine, true)];
            assert_eq!(fx.restart_alerts(), recorded, "{what}: recorded");
        }
    }
}
