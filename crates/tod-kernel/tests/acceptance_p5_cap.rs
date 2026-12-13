use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::record_store::{
    CommitError, Expect, Record, RecordKind, RecordStore, Transaction, Versioned,
};
use tod_core::records::{
    CompartmentId, ContentHash, CorrelationId, Cost, EffectKind, FencingToken, Hold, Key, ScopeId,
    Serves, Spend, Task, TaskId, TaskState, Timestamp, WorkerId,
};
use tod_core::verbs::{EffectRequest, LEASE_TERM_MS, Lease};
use tod_kernel::{DenialKind, KernelError};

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

struct Case {
    rig: Rig,
    observer: Observer,
    stream: RefCell<Stream>,
}

impl Case {
    fn new(label: &str) -> Self {
        let seed = tod_seed();
        Self {
            rig: Rig::new(),
            observer: Observer::default(),
            stream: RefCell::new(Stream::new(seed, label)),
        }
    }

    fn between(&self, low: u64, high: u64) -> u64 {
        self.stream.borrow_mut().between(low, high)
    }

    fn worker(&self) -> Worker {
        Worker::new(&self.rig, &self.observer)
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
}

fn pairs(holds: &[Hold]) -> Vec<(CorrelationId, u64)> {
    let pair = |hold: &Hold| (hold.correlation, hold.amount.billionths());
    holds.iter().map(pair).collect()
}

struct FailFirst {
    inner: Arc<dyn BlobStore>,
    failed: AtomicBool,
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

fn first_attempt(store: &support::Hooked, from: usize) -> Result<(), CommitError> {
    let attempts = store.commit_attempts();
    attempts
        .get(from)
        .cloned()
        .expect("the verb attempted a commit")
}

fn race(case: &Case, present: bool) -> usize {
    let rig = &case.rig;
    let cap = case.between(2, 1_000);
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
    let amount_a = case.between(cap / 2 + 1, cap);
    let amount_b = case.between(cap - amount_a + 1, cap);
    let (id_a, id_b) = (rig.correlation(), rig.correlation());
    let fired = Arc::new(AtomicBool::new(false));
    let (peer, flag, lease) = (b.kernel.clone(), fired.clone(), lease_b.clone());
    a.hooked().before_commit(move || {
        assert_eq!(peer.reserve_spend(&lease, id_b, cost(amount_b)), Ok(()));
        flag.store(true, Ordering::SeqCst);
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
    assert!(fired.load(Ordering::SeqCst), "the hook ran B's reservation");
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
    let applied: Vec<Expect> = case
        .observer
        .applied()
        .iter()
        .flat_map(|transaction| transaction.puts().to_vec())
        .filter(|put| match put.record() {
            Record::Spend(row) => row.holds.iter().any(|hold| hold.correlation == id_b),
            _ => false,
        })
        .map(|put| put.expect())
        .collect();
    let rule = "the applied put expects the version its read returned";
    assert_eq!(applied, [expect], "{rule}");
    runs + 1
}

mod acceptance {
    mod p5 {
        use super::super::*;

        #[test]
        fn cap_holds_with_holds_in_flight_on_two_workers() {
            let case = Case::new("cap_holds_with_holds_in_flight_on_two_workers");
            let rig = &case.rig;
            let unit = case.between(1, 1_000);
            let fits = case.between(4, 8);
            let cap = unit * fits + case.between(0, unit - 1);
            let scope = new_scope(rig, &case.observer, cap);
            let (a, b) = (case.worker(), case.worker());
            let (lease_a, lease_b) = (a.lease(rig, scope), b.lease(rig, scope));
            let first = (rig.correlation(), case.between(unit, 2 * unit));
            let answer = a.kernel.reserve_spend(&lease_a, first.0, cost(first.1));
            assert_eq!(answer, Ok(()), "A reserves and does not settle");
            let (mut held, mut sum) = (vec![first], first.1);
            let mut ids: Vec<CorrelationId> = (0..16).map(|_| rig.correlation()).collect();
            while sum + 2 * unit <= cap {
                let id = ids.pop().expect("an id for each request that fits");
                let request = (id, case.between(unit, 2 * unit));
                let answer = b.kernel.reserve_spend(&lease_b, request.0, cost(request.1));
                assert_eq!(answer, Ok(()), "B's request fits beside A's hold");
                sum += request.1;
                held.push(request);
            }
            assert!(held.len() > 1, "B holds a hold beside A's");
            let room = cap - sum;
            let refused = (rig.correlation(), case.between(room + 1, room + first.1));
            let before = case.spend(scope);
            let answer = b.kernel.reserve_spend(&lease_b, refused.0, cost(refused.1));
            assert_eq!(
                answer,
                Err(DENIED),
                "B's request fits only without A's hold"
            );
            let rule = "A's hold and B's holds stand in commit order";
            assert_eq!(pairs(&before.holds), held, "{rule}");
            assert_eq!(case.spend(scope), before, "the refusal puts no hold");
            let mut order = held.clone();
            case.stream.borrow_mut().shuffle(&mut order);
            let mut charges = 0;
            for (n, (id, amount)) in order.into_iter().enumerate() {
                let charge = case.between(0, amount);
                let settler = if n % 2 == 0 { &a } else { &b };
                assert_eq!(settler.kernel.settle_spend(scope, id, cost(charge)), Ok(()));
                charges += charge;
            }
            let end = case.spend(scope);
            assert!(end.holds.is_empty(), "every hold is settled");
            assert_eq!(
                end.settled,
                cost(charges),
                "settled is the sum of the charges"
            );
            assert_eq!(case.observer.runs(), 2 * held.len());
        }

        #[test]
        fn racing_reserves_are_ordered_by_the_row() {
            let case = Case::new("racing_reserves_are_ordered_by_the_row");
            let runs = race(&case, true) + race(&case, false);
            assert_eq!(case.observer.runs(), runs);
        }

        #[test]
        fn over_cap_is_refused_and_puts_no_hold() {
            let case = Case::new("over_cap_is_refused_and_puts_no_hold");
            let rig = &case.rig;
            let cap = case.between(1, 1_000);
            let first = new_scope(rig, &case.observer, cap);
            let w = case.worker();
            let lease = w.lease(rig, first);
            let before = snapshot(rig.observer());
            let over = cost(case.between(cap + 1, 2 * cap));
            let answer = w.kernel.reserve_spend(&lease, rig.correlation(), over);
            assert_eq!(answer, Err(DENIED), "a first request above the cap");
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
            let fit = case.between(1, cap);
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
            let id = rig.correlation();
            let call = || w.kernel.reserve_spend(&lease, id, over);
            let caller = w.hooked().records();
            assert_refused(rig.observer(), caller, &rig.destination, DENIED, call);

            let room = case.between(2, 1_000);
            let third = new_scope(rig, &case.observer, room);
            let dying = case.worker();
            let lease = dying.lease(rig, third);
            let (dead, dead_id) = (case.between(1, room - 1), rig.correlation());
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
            rig.observer()
                .advance(case.between(LEASE_TERM_MS + 1, 1 << 40));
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
            let fired = Arc::new(AtomicBool::new(false));
            let flag = fired.clone();
            racer.hooked().before_commit(move || {
                clock.advance(LEASE_TERM_MS + 1);
                assert!(peer.claim(task).is_ok(), "a claim lands before the commit");
                flag.store(true, Ordering::SeqCst);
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
            assert!(fired.load(Ordering::SeqCst), "the hook ran the claim");
            assert_eq!(
                spend_of(rig, fourth),
                None,
                "the fenced commit puts no hold"
            );

            let late = ScopeId::mint(rig.at(), rig.draw()).unwrap();
            let mut scope = rig.scope_record(late, None, &[late]);
            scope.created_at = Timestamp::from_millis(1 << 48);
            rig.put(Record::Scope(scope));
            let lease = w.lease(rig, late);
            let call = || w.kernel.reserve_spend(&lease, rig.correlation(), cost(2));
            let (caller, want) = (w.hooked().records(), KernelError::OutOfRange);
            assert_refused(rig.observer(), caller, &rig.destination, want, call);
            assert_eq!(case.observer.runs(), 3);
        }

        #[test]
        fn settle_charges_the_answer_and_an_unknown_outcome_in_full() {
            let case = Case::new("settle_charges_the_answer_and_an_unknown_outcome_in_full");
            let rig = &case.rig;
            let cap = case.between(1_000, 1_000_000);
            let own = CompartmentId::of(ScopeId::mint(rig.at(), rig.draw()).unwrap());
            let scope = new_scope_in(rig, &case.observer, cap, Some(own));
            let (w, other) = (case.worker(), case.worker());
            let lease = w.lease(rig, scope);
            let reserve = |id, amount| {
                assert_eq!(w.kernel.reserve_spend(&lease, id, cost(amount)), Ok(()));
            };
            let (one, amount) = (rig.correlation(), case.between(2, cap / 4));
            reserve(one, amount);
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
            assert_eq!(
                row.holds[0].reserved_at, now,
                "the hold's time is the store's"
            );
            let (sum, below) = (case.sum(scope), case.between(0, amount - 1));
            assert_eq!(w.kernel.settle_spend(scope, one, cost(below)), Ok(()));
            assert_eq!(
                case.sum(scope),
                sum - amount + below,
                "a charge below its hold"
            );
            let (two, amount) = (rig.correlation(), case.between(1, cap / 4));
            reserve(two, amount);
            let sum = case.sum(scope);
            assert_eq!(w.kernel.settle_spend(scope, two, cost(amount)), Ok(()));
            assert_eq!(
                case.sum(scope),
                sum,
                "a charge of the hold's amount keeps the sum"
            );

            let (commits, row) = (w.commits(), spend_of(rig, scope));
            let bare = new_scope(rig, &case.observer, cap);
            let settles = [
                (scope, two, amount),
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

            let (three, amount) = (rig.correlation(), case.between(1, cap / 4));
            assert_eq!(w.kernel.reserve_spend(&lease, three, cost(amount)), Ok(()));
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
            let (settled, charge) = (case.spend(scope).settled, case.between(0, amount));
            assert_eq!(w.kernel.settle_spend(scope, three, cost(charge)), Ok(()));
            let after = case.spend(scope);
            assert!(
                after.holds.is_empty(),
                "the first handle's settle removes its hold"
            );
            assert_eq!(after.settled.billionths(), settled.billionths() + charge);

            let (four, amount) = (rig.correlation(), case.between(0, cap / 4));
            assert_eq!(
                other.kernel.reserve_spend(&taken, four, cost(amount)),
                Ok(())
            );
            let call = || other.kernel.reserve_spend(&taken, four, cost(amount));
            let (caller, want) = (other.hooked().records(), KernelError::IllegalTransition);
            assert_refused(rig.observer(), caller, &rig.destination, want, call);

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
            let waiting = task_in(scope, |task| {
                task.state = TaskState::Waiting;
                task.lease_holder = Some(WorkerId::mint(task.created_at, 7).unwrap());
                task.lease_expires_at = Some(task.created_at);
            });
            let waiting = Lease::new(waiting, FencingToken::INITIAL, at);
            refuse(&waiting, KernelError::IllegalTransition);
            let orphan = ScopeId::mint(at, rig.draw()).unwrap();
            let orphaned = other.kernel.claim(task_in(orphan, |_| {})).unwrap();
            refuse(&orphaned, KernelError::NotFound(Key::Scope(orphan)));
            assert_eq!(case.observer.runs(), 8);
        }

        #[test]
        fn a_refusal_at_the_cap_alerts_once_a_scope_version() {
            let case = Case::new("a_refusal_at_the_cap_alerts_once_a_scope_version");
            let rig = &case.rig;
            let (scope, cap) = (rig.scope, case.between(10, 1_000));
            let first_version = set_cap(rig, &case.observer, scope, cap);
            let (a, b) = (case.worker(), case.worker());
            let (lease_a, lease_b) = (a.lease(rig, scope), b.lease(rig, scope));
            let failing = Worker::with_blobs(rig, &case.observer, |inner| {
                Arc::new(FailFirst {
                    inner,
                    failed: AtomicBool::new(false),
                })
            });
            let lease_c = failing.lease(rig, scope);
            let fill = case.between(1, cap - 1);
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
            let refused_at = rig.observer().now().unwrap();
            let answer = failing
                .kernel
                .reserve_spend(&lease_c, rig.correlation(), over);
            assert_eq!(answer, Err(DENIED), "the next refusal records the note");
            rig.observer().advance(case.between(1, 1_000));
            let answer = a.kernel.reserve_spend(&lease_a, rig.correlation(), over);
            assert_eq!(answer, Err(DENIED), "A is refused at the cap");
            rig.observer().advance(case.between(1, 1_000));
            a.ports.clock().advance(case.between(1, 1_000));
            b.ports.clock().advance(case.between(1, 1_000));
            let answer = b.kernel.reserve_spend(&lease_b, rig.correlation(), over);
            assert_eq!(answer, Err(DENIED), "B is refused at the cap");
            let first = budget_note(rig, scope, first_version);
            let rule = "two refusals leave one note";
            assert_eq!(case.budget_notes(), std::slice::from_ref(&first), "{rule}");
            let compartment = scope_of(rig, scope).0.compartment;
            assert_eq!(compartment, CompartmentId::of(scope));
            let blobs = rig.ports.ports().blob_store;
            let text = blobs.get(compartment, &ContentHash::of(TEXT.as_bytes()));
            assert_eq!(text, Ok(Some(TEXT.as_bytes().to_vec())), "the text stands");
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

            let raised = cap + case.between(1, 1_000);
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
                assert_eq!((note.scope, note.compartment), (scope, compartment));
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
            let effect = EffectRequest::new(kind, tracker(), b"after".to_vec());
            let id = rig.kernel.request_effect(&lease, effect).unwrap();
            assert!(
                rig.kernel.dispatch(&lease, id).is_ok(),
                "a dispatch after the refusals"
            );
            assert_eq!(case.observer.runs(), 3);
        }

        #[test]
        fn a_lowered_cap_racing_a_reserve_wins() {
            let case = Case::new("a_lowered_cap_racing_a_reserve_wins");
            let rig = &case.rig;
            let cap = case.between(10, 1_000);
            let scope = new_scope(rig, &case.observer, cap);
            let w = case.worker();
            let lease = w.lease(rig, scope);
            let (standing, held) = (rig.correlation(), case.between(2, cap / 2));
            assert_eq!(w.kernel.reserve_spend(&lease, standing, cost(held)), Ok(()));
            let lowered = case.between(0, held - 1);
            let commit = cap_commit(rig, &case.observer, scope, lowered);
            let fired = Arc::new(AtomicBool::new(false));
            let flag = fired.clone();
            w.hooked().before_commit(move || {
                commit();
                flag.store(true, Ordering::SeqCst);
            });
            let from = w.hooked().commit_attempts().len();
            let version = scope_of(rig, scope).1;
            w.store.clear();
            let amount = cost(case.between(1, cap - held));
            let answer = w.kernel.reserve_spend(&lease, rig.correlation(), amount);
            assert_eq!(answer, Err(DENIED), "the next plan reads the lowered cap");
            assert!(fired.load(Ordering::SeqCst), "the hook lowered the cap");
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
            let sum = case.sum(scope);
            assert!(sum > lowered, "the sum stands above the lowered cap");
            let charge = case.between(0, held - 1);
            assert_eq!(w.kernel.settle_spend(scope, standing, cost(charge)), Ok(()));
            assert!(case.sum(scope) < sum, "the settle lowers the sum");
            assert_eq!(case.observer.runs(), 2);
        }
    }
}
