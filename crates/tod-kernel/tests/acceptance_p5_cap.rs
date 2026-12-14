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
    runs + 1
}

fn raised_between_reads(case: &Case, plan: &Over, peer: u64) -> usize {
    let rig = &case.rig;
    let scope = new_scope(rig, &case.observer, plan.cap);
    let (a, b) = (case.worker(), case.worker());
    let (lease_a, lease_b) = (a.lease(rig, scope), b.lease(rig, scope));
    let fill = a
        .kernel
        .reserve_spend(&lease_a, rig.correlation(), cost(plan.fill));
    assert_eq!(fill, Ok(()), "A fills the cap but for its room");
    let id = rig.correlation();
    let refusal = a
        .kernel
        .reserve_spend(&lease_a, rig.correlation(), cost(plan.over));
    assert_eq!(refusal, Err(DENIED), "a first refusal records its note");
    let version = scope_of(rig, scope).1;
    assert!(
        rig.observer()
            .get(&budget_note(rig, scope, version))
            .unwrap()
            .is_some()
    );
    let raised = plan.fill + peer + plan.over + plan.extra;
    let commit = cap_commit(rig, &case.observer, scope, raised);
    let other = b.kernel.clone();
    a.hooked().after_get(Key::Scope(scope), move || {
        commit();
        assert_eq!(other.reserve_spend(&lease_b, id, cost(peer)), Ok(()));
    });
    a.store.clear();
    let mine = rig.correlation();
    let answer = a.kernel.reserve_spend(&lease_a, mine, cost(plan.over));
    let rule = "a refusal judged on a cap that moved before the spend read plans again";
    assert_eq!(answer, Ok(()), "{rule}");
    assert_eq!(a.hooked().ran().after_get, 1, "the hook raised the cap");
    let reads = a.store.reads_of(&Key::Scope(scope));
    let (was, now) = (Some(version), Some(version + 1));
    assert_eq!(
        reads,
        [was, now, now],
        "the refusal reads the scope row again"
    );
    let holds = pairs(&case.spend(scope).holds);
    assert_eq!(
        holds[1..],
        [(id, peer), (mine, plan.over)],
        "the request holds"
    );
    3
}

fn raised_before_note(case: &Case, plan: &Over) -> usize {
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
    w.hooked().before_commit(commit);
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
    assert_eq!(pairs(&case.spend(scope).holds)[1..], [(id, plan.over)]);
    2
}

fn renewed_before_commit(case: &Case, amount: u64) -> usize {
    let rig = &case.rig;
    let scope = new_scope(rig, &case.observer, amount);
    let (w, peer) = (case.worker(), case.worker());
    let lease = w.lease(rig, scope);
    let (before, renewing) = (rig.task(lease.task), lease.clone());
    let other = peer.kernel.clone();
    w.hooked().before_commit(move || {
        let renewed = other.renew(&renewing).expect("the lease renews");
        assert_eq!(renewed.token, renewing.token, "a renewal keeps the token");
    });
    let from = w.hooked().commit_attempts().len();
    let answer = w
        .kernel
        .reserve_spend(&lease, rig.correlation(), cost(amount));
    assert_eq!(answer, Ok(()), "a renewal beside a reservation");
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
            let held: Vec<(CorrelationId, u64)> = amounts
                .iter()
                .map(|&amount| (rig.correlation(), amount))
                .collect();
            let answer = a.kernel.reserve_spend(&lease_a, held[0].0, cost(held[0].1));
            assert_eq!(answer, Ok(()), "A reserves and does not settle");
            for &(id, amount) in &held[1..] {
                let answer = b.kernel.reserve_spend(&lease_b, id, cost(amount));
                assert_eq!(answer, Ok(()), "B's request fits beside A's hold");
            }
            assert!(held.len() > 1, "B holds a hold beside A's");
            let before = case.spend(scope);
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
            let (between, peer) = (draw_over(&mut draws), draws.between(1, 1_000));
            let (before_note, renewal) = (draw_over(&mut draws), draws.between(0, 1_000));

            let case = Case::new();
            let runs = race(&case, present, true)
                + race(&case, absent, false)
                + raised_between_reads(&case, &between, peer)
                + raised_before_note(&case, &before_note)
                + renewed_before_commit(&case, renewal);
            assert_eq!(case.observer.runs(), runs);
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
            let (fresh, failed) = case.failing();
            let repeat = fresh.lease(rig, second);
            let (id, tried) = (rig.correlation(), fresh.hooked().commit_attempts().len());
            let call = || fresh.kernel.reserve_spend(&repeat, id, over);
            let caller = fresh.hooked().records();
            assert_refused(rig.observer(), caller, &rig.destination, DENIED, call);
            assert!(!failed.load(Ordering::SeqCst), "a repeat puts no blob");
            let rule = "a repeat attempts no commit";
            assert_eq!(fresh.hooked().commit_attempts().len(), tried, "{rule}");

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

            let late = ScopeId::mint(rig.at(), rig.draw()).unwrap();
            let mut scope = rig.scope_record(late, None, &[late]);
            scope.created_at = Timestamp::from_millis(1 << 48);
            rig.put(Record::Scope(scope));
            let (fresh, failed) = case.failing();
            let lease = fresh.lease(rig, late);
            let tried = fresh.hooked().commit_attempts().len();
            let call = || {
                fresh
                    .kernel
                    .reserve_spend(&lease, rig.correlation(), cost(2))
            };
            let (caller, want) = (fresh.hooked().records(), KernelError::OutOfRange);
            assert_refused(rig.observer(), caller, &rig.destination, want, call);
            assert!(
                !failed.load(Ordering::SeqCst),
                "an onset with no id puts no blob"
            );
            assert_eq!(
                case.text_in(CompartmentId::of(late)),
                None,
                "no text stands"
            );
            let rule = "an onset with no id attempts no commit";
            assert_eq!(fresh.hooked().commit_attempts().len(), tried, "{rule}");

            let bent = ScopeId::mint(rig.at(), rig.draw()).unwrap();
            let mut scope = rig.scope_record(bent, None, &[bent]);
            scope.scope = late;
            assert!(!scope.is_well_formed(), "the row names another scope");
            rig.put(Record::Scope(scope));
            let (fresh, failed) = case.failing();
            let lease = fresh.lease(rig, bent);
            let caller = fresh.hooked().records();
            for amount in [0, 2] {
                let call = || {
                    fresh
                        .kernel
                        .reserve_spend(&lease, rig.correlation(), cost(amount))
                };
                let want = KernelError::Unavailable;
                assert_refused(rig.observer(), caller, &rig.destination, want, call);
            }
            assert!(
                !failed.load(Ordering::SeqCst),
                "an ill-formed scope puts no blob"
            );
            assert_eq!(
                spend_of(rig, bent),
                None,
                "an ill-formed scope gains no row"
            );
            assert_eq!(case.observer.runs(), 3);
        }

        #[test]
        fn settle_charges_the_answer_and_an_unknown_outcome_in_full() {
            let mut draws = stream("settle_charges_the_answer_and_an_unknown_outcome_in_full");
            let cap = draws.between(1_000, 1_000_000);
            let mut quarter = |low| draws.between(low, cap / 4);
            let (first, second, third, fourth) = (quarter(2), quarter(1), quarter(1), quarter(0));
            let (raced, beside) = (quarter(1), quarter(1));
            let below = draws.between(0, first - 1);
            let charge = draws.between(0, third);
            let raced_charge = draws.between(0, raced);

            let case = Case::new();
            let rig = &case.rig;
            let own = CompartmentId::of(ScopeId::mint(rig.at(), rig.draw()).unwrap());
            let scope = new_scope_in(rig, &case.observer, cap, Some(own));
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
            let waiting = task_in(orphan, |task| {
                task.state = TaskState::Waiting;
                task.fencing_token = FencingToken::INITIAL.successor().unwrap();
                task.lease_holder = Some(WorkerId::mint(task.created_at, 7).unwrap());
                task.lease_expires_at = Some(task.created_at);
            });
            let waiting = Lease::new(waiting, FencingToken::INITIAL.successor().unwrap(), at);
            refuse(&waiting, KernelError::IllegalTransition);
            let orphaned = other.kernel.claim(task_in(orphan, |_| {})).unwrap();
            refuse(&orphaned, KernelError::NotFound(Key::Scope(orphan)));
            assert_eq!(case.observer.runs(), 11);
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
            let (mut row, version) = scope_of(rig, scope);
            row.compartment = own;
            let moved = Transaction::new().put(Record::Scope(row), Expect::Version(version));
            assert_eq!(
                rig.observer().commit(moved),
                Ok(()),
                "the scope's compartment"
            );
            let first_version = set_cap(rig, &case.observer, scope, cap);
            let (a, b) = (case.worker(), case.worker());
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
            let (failing, _) = case.failing();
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
            let refused_at = rig.observer().now().unwrap();
            let answer = failing
                .kernel
                .reserve_spend(&lease_c, rig.correlation(), over);
            assert_eq!(answer, Err(DENIED), "the next refusal records the note");
            rig.observer().advance(moves.pop().unwrap());
            let tried = a.hooked().commit_attempts().len();
            let answer = a.kernel.reserve_spend(&lease_a, rig.correlation(), over);
            assert_eq!(answer, Err(DENIED), "A is refused at the cap");
            assert_eq!(
                a.hooked().commit_attempts().len(),
                tried,
                "A attempts no commit"
            );
            rig.observer().advance(moves.pop().unwrap());
            a.ports.clock().advance(moves.pop().unwrap());
            b.ports.clock().advance(moves.pop().unwrap());
            let tried = b.hooked().commit_attempts().len();
            let answer = b.kernel.reserve_spend(&lease_b, rig.correlation(), over);
            assert_eq!(answer, Err(DENIED), "B is refused at the cap");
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
            assert!(
                b.kernel.dispatch(&lease_b, id).is_ok(),
                "a worker's dispatch"
            );
            let rule = "the rig's log holds a worker's destination call";
            let log = rig.destination.log();
            assert!(log.iter().any(|call| call.handle == "worker"), "{rule}");
            assert!(!b.destination.calls().is_empty(), "{rule}");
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

            let case = Case::new();
            let rig = &case.rig;
            let scope = new_scope(rig, &case.observer, cap);
            let w = case.worker();
            let lease = w.lease(rig, scope);
            let standing = rig.correlation();
            assert_eq!(w.kernel.reserve_spend(&lease, standing, cost(held)), Ok(()));
            let commit = cap_commit(rig, &case.observer, scope, lowered);
            w.hooked().before_commit(commit);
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
            let sum = case.sum(scope);
            assert!(sum > lowered, "the sum stands above the lowered cap");
            assert_eq!(w.kernel.settle_spend(scope, standing, cost(charge)), Ok(()));
            assert!(case.sum(scope) < sum, "the settle lowers the sum");
            assert_eq!(case.observer.runs(), 2);
        }
    }
}
