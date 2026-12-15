//! These tests exercise the store pause and the `RESTART_BOUND` limit on `claim`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::record_store::{
    CommitError, Expect, Guard, PageLimit, Record, RecordStore, Transaction,
};
use tod_core::ports::wiring::Ports;
use tod_core::records::{
    Alert, AlertKind, CompartmentId, ContentHash, EffectKind, FencingToken, Key, Note, NoteId,
    Scope, ScopeId, Serves, Task, TaskId, TaskState, Timestamp, WorkerId,
};
use tod_core::verbs::{
    EffectRequest, LEASE_TERM_MS, Lease, RESTART_BOUND, SettleOutcome, Settlement, Step, StepEnd,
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

    fn store_row(&self) -> Option<(Scope, u64)> {
        let row = self
            .rig
            .observer()
            .get(&Key::Scope(ScopeId::STORE))
            .unwrap()?;
        let version = row.version();
        match row.into_record() {
            Record::Scope(scope) => Some((scope, version)),
            other => panic!("{other:?} under the store's scope key"),
        }
    }

    /// The store's row as `pause` and `resume` write it: its fields, or `Scope::store`'s, with `paused_at`.
    fn store_paused(&self, paused_at: Option<Timestamp>) -> Scope {
        let fields = self.store_row().map(|(row, _)| row);
        let mut row = fields.unwrap_or_else(|| Scope::store(self.now()));
        row.paused_at = paused_at;
        row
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

    fn note(&self, id: NoteId) -> Option<Note> {
        let row = self.rig.observer().get(&Key::Note(id)).unwrap()?;
        match row.into_record() {
            Record::Note(note) => Some(note),
            other => panic!("{other:?} under a note key"),
        }
    }

    fn notes(&self) -> usize {
        let rows = self
            .rig
            .observer()
            .scan(tod_core::ports::record_store::RecordKind::Note);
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
        let alerts = self.kernel.status().unwrap().alerts;
        let restarts = |standing: &StandingAlert| standing.alert.kind() == AlertKind::RestartBound;
        let first = alerts.iter().position(restarts).unwrap_or(alerts.len());
        let behind = &alerts[first..];
        assert!(
            behind.iter().all(restarts),
            "restart alerts last: {alerts:?}"
        );
        behind.to_vec()
    }

    /// A task row of the rig's scope, stored as given: `Running` under another worker's lease that expired one
    /// millisecond ago, at `token` and `count`, with no lease expiry where `half` is set.
    fn forged(&self, token: u64, count: u32, half: bool) -> TaskId {
        let id = self.task();
        let mut row = self.row(id).0;
        row.state = TaskState::Running;
        row.lease_holder = Some(WorkerId::mint(self.rig.at(), self.rig.draw()).unwrap());
        let expired = Timestamp::from_millis(self.now().as_millis() - 1);
        row.lease_expires_at = (!half).then_some(expired);
        row.fencing_token = FencingToken::new(token).unwrap();
        row.grants_since_step = count;
        self.rig.put(Record::Task(row));
        id
    }
}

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

mod acceptance {
    mod claim_bound {
        use super::super::*;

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
                let expect = fx
                    .store_row()
                    .map_or(Expect::Absent, |(_, v)| Expect::Version(v));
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
            let paused = |id: ScopeId, paused_at: Option<Timestamp>| {
                let mut scope = match fx.rig.row(&Key::Scope(id)).into_record() {
                    Record::Scope(scope) => scope,
                    other => panic!("{other:?} under a scope key"),
                };
                scope.paused_at = paused_at;
                fx.rig.put(Record::Scope(scope));
            };
            for (scope, pauses) in [
                (root, vec![root]),
                (child, vec![child]),
                (child, vec![root]),
            ] {
                for &id in &pauses {
                    paused(id, Some(at));
                }
                let task = fx.task_in(scope);
                let (answer, calls) = fx.measured(|| fx.kernel.claim(task));
                assert!(answer.is_ok(), "{scope:?} under {pauses:?}: {answer:?}");
                let reads = vec![Key::Scope(ScopeId::STORE), Key::Task(task)];
                assert_eq!(
                    calls.gets, reads,
                    "{scope:?}: the store's row alone of the scopes"
                );
                assert_eq!(fx.store_row(), None, "the store's row stays unwritten");
                for &id in &pauses {
                    paused(id, None);
                }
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
            }
            fx.rig.put(Record::Scope(Scope::store(fx.now())));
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
            let put = vec![(Key::Note(id), Expect::Absent)];
            let what = "the note, expected absent, under checks of the store's row and the task";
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
            let standing = vec![StandingAlert::new(fx.alert(task), true)];
            assert_eq!(fx.restart_alerts(), standing, "listed at the bound");
            let stepped = fx.kernel.commit_step(&lease, continuing());
            assert_eq!(stepped, Ok(()), "a step under the last grant's token");
            assert_eq!(fx.row(task).0.grants_since_step, 0);
            assert_eq!(fx.restart_alerts(), vec![], "the step ends the listing");
            let again = fx.kernel.claim(task).expect("a grant behind the step");
            assert!(again.token > lease.token);
            assert_eq!(fx.row(task).0.grants_since_step, 1);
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
                (8, bound, true, KernelError::NotLeased),
                (last, bound, false, KernelError::RestartBound),
                (last, bound - 1, false, KernelError::OutOfRange),
                (8, bound + 1, false, KernelError::RestartBound),
                (8, u32::MAX, false, KernelError::RestartBound),
            ];
            for (token, count, half, want) in rows {
                let forged = fx.forged(token, count, half);
                let id = fx.alert(forged).id().unwrap();
                let before = fx.row(forged);
                let answer = fx.kernel.claim(forged);
                assert_eq!(fx.row(forged), before, "a refusal writes no task row");
                let row = format!("token {token}, count {count}, half lease {half}");
                assert_eq!(answer, Err(want.clone()), "{row}");
                let noted = fx.note(id).is_some();
                assert_eq!(noted, want == KernelError::RestartBound, "{row}: the note");
            }
            assert!(
                fx.note(id).is_some(),
                "the holder's refusal writes the note"
            );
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
            for reading in 0..2 {
                let before = snapshot(fx.rig.observer());
                let (status, calls) = fx.measured(|| fx.kernel.status().unwrap());
                let kinds: Vec<_> = status.alerts.iter().map(|one| one.alert.kind()).collect();
                let others = [AlertKind::StaleIntake, AlertKind::OldWork];
                let what = "the source's alerts, then the task at the bound";
                assert_eq!(kinds.last(), Some(&AlertKind::RestartBound), "{what}");
                assert!(others.contains(&kinds[0]), "{what}: {kinds:?}");
                let (writes, puts) = (calls.commits, calls.puts);
                assert_eq!(
                    (writes, puts),
                    (vec![], vec![]),
                    "reading {reading} writes nothing"
                );
                assert_eq!(snapshot(fx.rig.observer()), before, "reading {reading}");
                let listed = vec![standing(expired, false)];
                assert_eq!(fx.restart_alerts(), listed, "reading {reading}: unrecorded");
            }
            let id = fx.alert(expired).id().unwrap();
            assert_eq!(fx.note(id), None, "status writes no note");
            assert_eq!(fx.kernel.claim(expired), Err(KernelError::RestartBound));
            let recorded = vec![standing(expired, true)];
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
            fx.refused(expired, KernelError::IllegalTransition);
            assert_eq!(fx.kernel.cancel_task(live), Ok(()));

            let counts = [RESTART_BOUND, RESTART_BOUND + 1, u32::MAX];
            let mut walked = Vec::new();
            for n in 0..=PageLimit::MAX.get() {
                if n == 1 {
                    fx.forged(8, RESTART_BOUND - 1, false);
                }
                let forged = fx.forged(8, counts[n % counts.len()], false);
                walked.push(standing(forged, false));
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
        }
    }
}
