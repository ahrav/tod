//! Each row tests whether a witness tells a forged or preliminary commit from the kernel's own commit, with the
//! oracle on and off. After the forged commit the episode is unfired, or the row's watch or entry is unarmed,
//! and the row's counter is zero. The kernel's own commit then fires the episode and counts once. If the forged
//! commit replaces the kernel's commit, a separate run checks the kernel's commit.

use std::sync::atomic::{AtomicBool, AtomicU32};

use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
use tod_core::records::{
    DeliveryId, DeliveryKey, EffectKind, Event, EventStatus, FencingToken, Key, OperationId,
    OperationState, Task, TaskId, TaskState, Timestamp, Wait, WaitState,
};
use tod_core::verbs::{EffectRequest, LEASE_TERM_MS, Settlement};

use super::defining_commit::{
    event_of, fresh_correlation, registers_behind_a_rewrite, requests_behind_another_task_s_intent,
    sends_behind_a_commit,
};
use super::*;
use crate::faults::KIND_FIRED;
use crate::roles::step_verb;
use crate::search::{Reach, ensure};

#[derive(Debug, Clone, Default)]
struct Shown {
    /// `armed` is true if, after the forged commit, the episode has fired or the row's watch or entry is armed.
    armed: bool,
    /// The row's counter after the forged commit.
    behind: u64,
    /// The row's counter at the run's end.
    counted: u64,
    fired: Option<u64>,
}

fn read(run: &super::super::Run, name: &'static str) -> (bool, u64) {
    let core = run.core();
    let counted = core.report.witnesses.get(name).copied().unwrap_or(0);
    (core.plan.fired(), counted)
}

fn fired(report: &Report) -> Option<u64> {
    let records = report.trace.records();
    let fired = records.iter().find(|d| d.kind == KIND_FIRED);
    fired.map(|d| d.value)
}

fn shown(report: &Report, name: &'static str, behind: Option<(bool, u64)>) -> Shown {
    let (armed, behind) = behind.expect("the row's commit ran");
    Shown {
        armed,
        behind,
        counted: report.witnesses.get(name).copied().unwrap_or(0),
        fired: fired(report),
    }
}

fn seed_of(cohort: u8, digit: u8, seed: u64) -> u64 {
    assert_eq!(
        (crate::seed::cohort(seed), crate::seed::episode_digit(seed)),
        (cohort, digit)
    );
    seed
}

struct Row {
    name: &'static str,
    /// When `same_run` is true, the kernel's commit follows the forged commit in the same run. When `same_run`
    /// is false, the forged commit replaces the kernel's commit; a separate run checks the kernel's commit.
    same_run: bool,
    /// `episode` identifies the episode the kernel's commit should fire.
    episode: Option<u64>,
    run: fn(Oracle, bool) -> Shown,
}

const ROWS: &[Row] = &[
    Row {
        name: "a put that leaves the operation Intended ahead of the send mark",
        same_run: true,
        episode: Some(2),
        run: |oracle, _| preliminary_send(oracle),
    },
    Row {
        name: "an unchanged put of the task inside a claim mark",
        same_run: true,
        episode: None,
        run: |oracle, _| unchanged_task(oracle),
    },
    Row {
        name: "another task's intent at the marked destination",
        same_run: true,
        episode: Some(2),
        run: |oracle, _| another_tasks_intent(oracle),
    },
    Row {
        name: "a rewrite of a stored marked wait",
        same_run: true,
        episode: Some(2),
        run: |oracle, _| rewritten_wait(oracle),
    },
    Row {
        name: "a nested claim that raises the token and keeps the old holder",
        same_run: false,
        episode: Some(2),
        run: |oracle, forged| nested(oracle, forged.then_some(Nested::KeepsHolder)),
    },
    Row {
        name: "a nested put that leaves the task Done under the claimant and a raised token",
        same_run: false,
        episode: Some(2),
        run: |oracle, forged| nested(oracle, forged.then_some(Nested::Ends(TaskState::Done))),
    },
    Row {
        name: "a nested put that leaves the task Cancelled under the claimant and a raised token",
        same_run: false,
        episode: Some(2),
        run: |oracle, forged| nested(oracle, forged.then_some(Nested::Ends(TaskState::Cancelled))),
    },
    Row {
        name: "a nested put under the claimant and a raised token whose expiry the clock has passed",
        same_run: true,
        episode: Some(2),
        run: |oracle, _| nested(oracle, Some(Nested::Lapsed)),
    },
    Row {
        name: "a creation of the marked wait under another task",
        same_run: true,
        episode: Some(2),
        run: |oracle, _| forged_wait(oracle, WaitPut::OtherOwner),
    },
    Row {
        name: "a creation of the marked wait proposed TimedOut",
        same_run: true,
        episode: Some(2),
        run: |oracle, _| forged_wait(oracle, WaitPut::Settled(WaitState::TimedOut)),
    },
    Row {
        name: "a creation of the marked wait proposed Cancelled",
        same_run: true,
        episode: Some(2),
        run: |oracle, _| forged_wait(oracle, WaitPut::Settled(WaitState::Cancelled)),
    },
    Row {
        name: "an Intended reset over a stored Dispatched operation",
        same_run: true,
        episode: Some(2),
        run: |oracle, _| intended_reset(oracle),
    },
    Row {
        name: "a creation of the marked wait whose own expectation the store does not hold",
        same_run: true,
        episode: Some(2),
        run: |oracle, _| forged_wait(oracle, WaitPut::Unexpected),
    },
    Row {
        name: "a creation of the marked wait as Completed with no completion event beside it",
        same_run: true,
        episode: Some(2),
        run: |oracle, _| forged_wait(oracle, WaitPut::CompletedAlone),
    },
    Row {
        name: "a creation of the marked wait as Completed beside an event the store does not hold",
        same_run: true,
        episode: Some(2),
        run: |oracle, _| forged_wait(oracle, WaitPut::FreshEvent),
    },
    Row {
        name: "a creation of the marked wait as Completed beside its completion bound to another task",
        same_run: true,
        episode: Some(2),
        run: |oracle, _| forged_wait(oracle, WaitPut::BoundElsewhere),
    },
    Row {
        name: "a creation of the marked wait as Completed beside the task's own uncorrelated event",
        same_run: true,
        episode: Some(2),
        run: |oracle, _| forged_wait(oracle, WaitPut::OwnEvent),
    },
    Row {
        name: "a creation of the marked wait as Completed beside its completion at another version",
        same_run: true,
        episode: Some(2),
        run: |oracle, _| forged_wait(oracle, WaitPut::OtherVersion),
    },
    Row {
        name: "a claim that raises the token and keeps the crashed first holder",
        same_run: true,
        episode: None,
        run: |oracle, _| kept_first_holder(oracle),
    },
    Row {
        name: "a step that restates an intent the store already holds",
        same_run: true,
        episode: None,
        run: |oracle, _| restated_intent(oracle),
    },
    Row {
        name: "a request whose operation another task of the same finding stored inside the request",
        same_run: true,
        episode: Some(2),
        run: |oracle, _| shared_operation(oracle),
    },
    Row {
        name: "a defining commit under another token, ahead of the takeover",
        same_run: true,
        episode: Some(2),
        run: |oracle, _| forged_wait(oracle, WaitPut::OtherToken),
    },
    Row {
        name: "a defining commit under another token, behind the takeover",
        same_run: false,
        episode: Some(2),
        run: |oracle, forged| nested(oracle, forged.then_some(Nested::OtherToken)),
    },
    Row {
        name: "a commit under another token in a stale flight",
        same_run: true,
        episode: None,
        run: |oracle, _| stale_flight(oracle, WaitPut::OtherToken),
    },
    Row {
        name: "an unchanged put of a task that its claimant holds inside a claim mark",
        same_run: true,
        episode: None,
        run: |oracle, _| unchanged_leased_task(oracle),
    },
    Row {
        name: "a nested put under the claimant, the stored token and a live expiry",
        same_run: true,
        episode: Some(2),
        run: |oracle, _| nested(oracle, Some(Nested::SameToken)),
    },
    Row {
        name: "a nested put that leaves the task Pending under the claimant and a raised token",
        same_run: true,
        episode: Some(2),
        run: |oracle, _| nested(oracle, Some(Nested::Ends(TaskState::Pending))),
    },
    Row {
        name: "a nested put that leaves the task Waiting under the claimant and a raised token",
        same_run: true,
        episode: Some(2),
        run: |oracle, _| nested(oracle, Some(Nested::Ends(TaskState::Waiting))),
    },
    Row {
        name: "a nested put under the claimant and a raised token with no expiry",
        same_run: true,
        episode: Some(2),
        run: |oracle, _| nested(oracle, Some(Nested::NoExpiry)),
    },
    Row {
        name: "a creation of the marked wait as Completed beside its completion put under another wait's id",
        same_run: true,
        episode: Some(2),
        run: |oracle, _| forged_wait(oracle, WaitPut::EventOfOtherWait),
    },
    Row {
        name: "a creation of the marked wait as Completed beside its completion put under another task",
        same_run: true,
        episode: Some(2),
        run: |oracle, _| forged_wait(oracle, WaitPut::EventOfOtherTask),
    },
    Row {
        name: "a creation of the marked wait beside a check of the leased task that the store refuses",
        same_run: true,
        episode: Some(2),
        run: |oracle, _| forged_wait(oracle, WaitPut::RefusedCheck),
    },
    Row {
        name: "a creation of the marked wait beside a fence of another task that the store refuses",
        same_run: true,
        episode: Some(2),
        run: |oracle, _| forged_wait(oracle, WaitPut::RefusedFence),
    },
    Row {
        name: "a defining commit under the lease's fence and another token's, ahead of the takeover",
        same_run: true,
        episode: Some(2),
        run: |oracle, _| forged_wait(oracle, WaitPut::TwoFences),
    },
    Row {
        name: "the defining put again under another token, behind the takeover",
        same_run: false,
        episode: Some(2),
        run: |oracle, forged| nested(oracle, forged.then_some(Nested::Again)),
    },
    Row {
        name: "the defining put again under the lease's fence and another token's, behind the takeover",
        same_run: false,
        episode: Some(2),
        run: |oracle, forged| nested(oracle, forged.then_some(Nested::TwoFences)),
    },
    Row {
        name: "a commit under the marked lease's fence and another token's in a stale flight",
        same_run: true,
        episode: None,
        run: |oracle, _| stale_flight(oracle, WaitPut::TwoFences),
    },
    Row {
        name: "a creation of the marked wait proposed in another compartment than the task's",
        same_run: true,
        episode: Some(2),
        run: |oracle, _| forged_wait(oracle, WaitPut::Elsewhere),
    },
    Row {
        name: "a creation of the marked wait as Completed beside its completion put in another compartment",
        same_run: true,
        episode: Some(2),
        run: |oracle, _| forged_wait(oracle, WaitPut::EventElsewhere),
    },
    Row {
        name: "a creation of the marked wait as Open beside a Handled event of its correlation id",
        same_run: true,
        episode: Some(2),
        run: |oracle, _| forged_wait(oracle, WaitPut::OpenBesideHandled),
    },
    Row {
        name: "a creation of the marked wait as Open beside such an event in another compartment",
        same_run: true,
        episode: Some(2),
        run: |oracle, _| forged_wait(oracle, WaitPut::HandledElsewhere),
    },
    Row {
        name: "a creation of the marked wait as Open beside such an event with no task",
        same_run: true,
        episode: Some(2),
        run: |oracle, _| forged_wait(oracle, WaitPut::HandledUnbound),
    },
    Row {
        name: "a creation of the marked wait as Open over its completion pending at the start mark",
        same_run: true,
        episode: Some(2),
        run: |oracle, _| forged_wait(oracle, WaitPut::OpenOverPending),
    },
];

#[test]
fn an_open_creation_defines_where_its_completion_becomes_eligible_behind_the_start_mark() {
    for oracle in [Oracle::On, Oracle::Off] {
        let shown = forged_wait(oracle, WaitPut::LateCompletion);
        assert!(
            shown.armed,
            "{oracle:?}: the creation fires the episode: {shown:?}"
        );
        let counts = (shown.behind, shown.counted, shown.fired);
        assert_eq!(counts, (1, 1, Some(2)), "{oracle:?}: {shown:?}");
    }
}

#[test]
fn a_forged_commit_earns_nothing_and_the_kernel_s_own_commit_counts_once() {
    let mut failures = Vec::new();
    for row in ROWS {
        for oracle in [Oracle::On, Oracle::Off] {
            let at = format!("{}, {oracle:?}", row.name);
            let forged = (row.run)(oracle, true);
            if forged.armed {
                failures.push(format!(
                    "{at}: the forged commit fired the episode or armed the watch: {forged:?}"
                ));
            }
            if forged.behind != 0 {
                failures.push(format!(
                    "{at}: the counter moved behind the forged commit: {forged:?}"
                ));
            }
            let own = if row.same_run {
                forged
            } else {
                if forged.counted != 0 {
                    failures.push(format!("{at}: the forged run counted: {forged:?}"));
                }
                (row.run)(oracle, false)
            };
            if own.fired != row.episode || own.counted != 1 {
                failures.push(format!(
                    "{at}: the kernel's own commit fires the episode and counts once: {own:?}"
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

fn preliminary_send(oracle: Oracle) -> Shown {
    let seed = seed_of(1, 4, 33);
    let (scenario, hooks, sends, _) = sends_behind_a_commit(true);
    let (report, _) = execute(scenario, CASE, seed, oracle, hooks);
    passed(&report);
    let sends = hold(&sends, "sends");
    let counted = sends.early.as_ref().map(|early| early.1.unwrap_or(0));
    shown(&report, witness::ROW_13_DISPATCH, sends.fired.zip(counted))
}

fn another_tasks_intent(oracle: Oracle) -> Shown {
    let seed = seed_of(1, 3, 25);
    let (scenario, hooks, decoy, _) = requests_behind_another_task_s_intent();
    let (report, _) = execute(scenario, CASE, seed, oracle, hooks);
    passed(&report);
    let behind = hold(&decoy, "decoy")
        .as_ref()
        .map(|read| (read.4, read.3.unwrap_or(0)));
    shown(&report, witness::ROW_13_REQUEST_EFFECT, behind)
}

fn rewritten_wait(oracle: Oracle) -> Shown {
    let seed = seed_of(1, 2, 17);
    let (scenario, hooks, decoy, _) = registers_behind_a_rewrite();
    let (report, _) = execute(scenario, CASE, seed, oracle, hooks);
    passed(&report);
    let behind = hold(&decoy, "decoy")
        .as_ref()
        .map(|read| (read.4, read.3.unwrap_or(0)));
    shown(&report, witness::ROW_13_REGISTER_WAIT, behind)
}

/// The stored record of `key`, put again at its version through `ports` with no guard.
fn put_again(run: &super::super::Run, ports: &tod_core::ports::wiring::Ports, key: &Key) {
    let store = run.world.host().record_store();
    let row = store.get(key).expect("a read").expect("the row");
    let put = Transaction::new().put(row.record().clone(), Expect::Version(row.version()));
    ports.record_store.commit(put).expect("the put applies");
}

fn unchanged_task(oracle: Oracle) -> Shown {
    let (hooks, cell) = run_handle();
    let seen: Arc<Mutex<Shown>> = Arc::default();
    let sink = Arc::clone(&seen);
    let mut done = false;
    let role = script(move |ctx| {
        if std::mem::replace(&mut done, true) {
            return Ok(Did::Idle);
        }
        let taken = ctx.call(Verb::Intake(source(0)), None, |kernel| {
            kernel.intake(&source(0), 1)
        });
        let event = taken.expect("an intake").stored[0];
        let bound = ctx.call(Verb::Bind(event), None, |kernel| kernel.bind(event));
        let task = bound.expect("a bind").expect("a new task");
        let ports = wrappers(&cell, ctx, SlotId(0));
        let run = hold(&cell, "run").upgrade().unwrap();
        let claimed = ctx.call(Verb::Claim(task), None, |kernel| {
            put_again(&run, &ports, &Key::Task(task));
            let core = run.core();
            let mut shown = hold(&sink, "seen");
            shown.armed = core.granted.is_some() || core.first_claims.contains_key(&task);
            shown.behind = u64::try_from(core.first_claims.len()).expect("a count");
            drop((shown, core));
            kernel.claim(task)
        });
        let lease = claimed.expect("a claim");
        let first = run.core().first_claims.get(&task).copied();
        hold(&sink, "seen").counted = u64::from(first == Some((lease.token, ctx.worker())));
        Ok(Did::Acted)
    });
    let scenario = scenario(vec![vec![role]], one_arrival());
    let (report, _) = execute(scenario, CASE, 0, oracle, hooks);
    passed(&report);
    let shown = hold(&seen, "seen").clone();
    Shown {
        fired: fired(&report),
        ..shown
    }
}

/// Slot 0 binds and claims the task of `k0` through the kernel. Inside a second `Claim` mark it clears the
/// engine's grant marker, as episode 2 does ahead of its nested claim, and puts the stored task again
/// unchanged: `Running`, leased to slot 0's worker under the first claim's token and a live expiry. Then it
/// claims the task again through the kernel, which raises the token. `armed` reads the grant marker behind
/// the unchanged put, `behind` whether the task's first-claim entry moved, and `counted` whether the kernel's
/// second claim set the grant marker.
fn unchanged_leased_task(oracle: Oracle) -> Shown {
    let (hooks, cell) = run_handle();
    let seen: Arc<Mutex<Option<Shown>>> = Arc::default();
    let sink = Arc::clone(&seen);
    let mut done = false;
    let role = holder(move |ctx, _, lease| {
        if std::mem::replace(&mut done, true) {
            return None;
        }
        let ports = wrappers(&cell, ctx, SlotId(0));
        let run = hold(&cell, "run").upgrade().unwrap();
        let (task, worker) = (lease.task, ctx.worker());
        let first = Some((lease.token, worker));
        let mut shown = Shown::default();
        let claimed = ctx.call(Verb::Claim(task), None, |kernel| {
            let held = run.world.task(task).expect("the task");
            let leased = (held.lease_holder, held.fencing_token, held.state);
            assert_eq!(leased, (Some(worker), lease.token, TaskState::Running));
            let live = |expiry| run.world.store_time() <= expiry;
            assert!(held.lease_expires_at.is_some_and(live), "a live expiry");
            run.core().granted = None;
            put_again(&run, &ports, &Key::Task(task));
            assert_eq!(run.world.task(task), Some(held), "the put changes nothing");
            let core = run.core();
            shown.armed = core.granted.is_some();
            shown.behind = u64::from(core.first_claims.get(&task).copied() != first);
            drop(core);
            kernel.claim(task)
        });
        let again = claimed.expect("the kernel's second claim");
        assert!(
            again.token > lease.token,
            "the second claim raises the token"
        );
        shown.counted = u64::from(run.core().granted == Some((SlotId(0), task)));
        *hold(&sink, "seen") = Some(shown);
        ctx.keep_lease(again);
        Some(Ok(None))
    });
    let mut scenario = scenario(vec![vec![pump(), role]], one_arrival());
    scenario.profile.drawn_crashes = false;
    let (report, _) = execute(scenario, CASE, 0, oracle, hooks);
    passed(&report);
    let shown = hold(&seen, "seen").take().expect("the claiming step ran");
    Shown {
        fired: fired(&report),
        ..shown
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Nested {
    /// The stored holder stays, under a raised token and a live expiry.
    KeepsHolder,
    /// The claiming slot's worker holds the task in this state, under a raised token and a live expiry.
    Ends(TaskState),
    /// The claiming slot's worker holds the task `Running` under a raised token, with an expiry the store's
    /// clock has passed.
    Lapsed,
    /// The claiming slot's worker holds the task `Running` under the stored token and a live expiry.
    SameToken,
    /// The claiming slot's worker holds the task `Running` under a raised token and no expiry.
    NoExpiry,
    /// Slot 0 commits with its lease token plus two.
    OtherToken,
    /// As `OtherToken`, and the commit proposes the creation of the marked wait a second time.
    Again,
    /// As `Again`, under the fence of the lease's token and, behind it, a fence of the same task with a token
    /// two above.
    TwoFences,
}

impl Nested {
    /// Slot 0 makes the commit of these variants behind the first refusal of its registration.
    const fn late(self) -> bool {
        matches!(self, Self::OtherToken | Self::Again | Self::TwoFences)
    }

    /// Behind the put of these variants the kernel's nested claim grants nothing.
    const fn replaces_the_claim(self) -> bool {
        use TaskState::{Cancelled, Done};
        matches!(self, Self::KeepsHolder | Self::Ends(Done | Cancelled))
    }
}

#[derive(Default)]
struct Takeover {
    /// The engine's grant marker, or for a late variant the row 13 watch, and the counter, behind the forged
    /// commit.
    behind: Option<(bool, u64)>,
    /// The lease's task, and the outcome of each outer commit that the kernel's registration made for slot 0.
    holder: Option<(TaskId, Vec<Outcome>)>,
}

/// Slot 0 binds and claims the first event's task and registers its wait once, and slot 1 pumps, at a seed of
/// episode 2. With `forged`, a watch makes one commit: at the first read of slot 1's nested claim it puts the
/// task through slot 1's wrapped record store as the variant states, or for a late variant it commits through
/// slot 0's wrapped record store behind the first refusal of slot 0's registration. `armed` reads the engine's
/// grant marker behind a forged put of the task, and the row 13 watch behind the commit of a late variant.
/// Where the put replaces the claim, `behind` reads the counter once slot 0's registration has returned.
/// The store refuses the kernel's single outer registration commit with `CommitError::Fenced(task)`.
fn nested(oracle: Oracle, forged: Option<Nested>) -> Shown {
    let seed = seed_of(1, 2, 17);
    let (mut hooks, cell) = run_handle();
    let seen: Arc<Mutex<Takeover>> = Arc::default();
    let (sink, handle) = (Arc::clone(&seen), Arc::clone(&cell));
    let (made, forging) = (AtomicBool::new(false), AtomicBool::new(false));
    hooks.watch = Some(Box::new(move |slot, call, outcome, stack| {
        let run = hold(&handle, "run").upgrade().unwrap();
        let mark = |slot: SlotId| run.core().flights.get(&slot).map(|f| f.mark.clone());
        let claiming = match mark(slot).map(|mark| mark.verb) {
            Some(Verb::Claim(task)) if slot == SlotId(1) && stack.len() == 2 => Some(task),
            _ => None,
        };
        let holder = mark(SlotId(0)).filter(|mark| matches!(mark.verb, Verb::RegisterWait(_)));
        let lease = holder.and_then(|mark| mark.lease);
        let outer = slot == SlotId(0) && stack.len() == 1 && call.method == Method::Commit;
        if let Some(lease) = lease.as_ref().filter(|_| outer)
            && !forging.load(Ordering::Relaxed)
        {
            let mut seen = hold(&sink, "seen");
            let (_, outcomes) = seen.holder.get_or_insert((lease.task, Vec::new()));
            outcomes.push(outcome.clone());
        }
        let engine: Arc<dyn crate::ports::Engine> = Arc::<super::super::Run>::clone(&run);
        let adapters = Arc::new(run.world.host().worker());
        let store = run.world.host().record_store();
        match (forged, claiming, lease) {
            (Some(put), _, Some(lease))
                if put.late()
                    && outer
                    && matches!(outcome, Outcome::Refused(_))
                    && !made.swap(true, Ordering::Relaxed) =>
            {
                let ports = crate::ports::slot_ports(SlotId(0), adapters, engine).0;
                let task = run.world.task(lease.task).expect("the task");
                let mut request = wait_of(&run);
                if put == Nested::OtherToken {
                    request.correlation_id = fresh_correlation();
                }
                assert_eq!(run.world.stored(&Key::Wait(request.correlation_id)), None);
                let mut forge = Transaction::new();
                if put == Nested::TwoFences {
                    forge = forge.fence(lease.task, lease.token);
                }
                let forge = forge.fence(lease.task, later(lease.token, 2)).put(
                    Record::Wait(new_wait(&run, &task, &request)),
                    Expect::Absent,
                );
                forging.store(true, Ordering::Relaxed);
                let refused = ports.record_store.commit(forge);
                forging.store(false, Ordering::Relaxed);
                assert_eq!(refused, Err(CommitError::Fenced(lease.task)));
                let armed = run.core().stale.is_some();
                let behind = read(&run, witness::ROW_13_REGISTER_WAIT).1;
                hold(&sink, "seen").behind = Some((armed, behind));
            }
            (Some(put), Some(task), _)
                if !put.late()
                    && call.method == Method::Get
                    && !made.swap(true, Ordering::Relaxed) =>
            {
                let row = store.get(&Key::Task(task)).expect("a read");
                let row = row.expect("the task");
                let Record::Task(mut held) = row.record().clone() else {
                    panic!("a task under the task's key");
                };
                let now = run.world.store_time().as_millis();
                let (stored, claimant) = (held.fencing_token, run.core().workers[1]);
                assert_eq!(held.state, TaskState::Running, "{put:?}");
                assert!(claimant.is_some() && held.lease_holder != claimant);
                held.fencing_token = later(stored, 1);
                held.lease_expires_at = Some(Timestamp::from_millis(now + LEASE_TERM_MS));
                match put {
                    Nested::KeepsHolder
                    | Nested::OtherToken
                    | Nested::Again
                    | Nested::TwoFences => {}
                    Nested::Ends(state) => (held.state, held.lease_holder) = (state, claimant),
                    Nested::Lapsed => {
                        held.lease_holder = claimant;
                        held.lease_expires_at = Some(Timestamp::from_millis(now - 1));
                    }
                    Nested::SameToken => {
                        (held.fencing_token, held.lease_holder) = (stored, claimant);
                    }
                    Nested::NoExpiry => {
                        (held.lease_holder, held.lease_expires_at) = (claimant, None);
                    }
                }
                let repair = (put == Nested::NoExpiry).then(|| {
                    let mut lapsed = held.clone();
                    lapsed.lease_expires_at = Some(Timestamp::from_millis(now - 1));
                    Transaction::new().put(Record::Task(lapsed), Expect::Version(row.version() + 1))
                });
                let put =
                    Transaction::new().put(Record::Task(held), Expect::Version(row.version()));
                let ports = crate::ports::slot_ports(slot, adapters, engine).0;
                ports.record_store.commit(put).expect("the put applies");
                let armed = run.core().granted.is_some();
                let behind = read(&run, witness::ROW_13_REGISTER_WAIT).1;
                hold(&sink, "seen").behind = Some((armed, behind));
                if let Some(repair) = repair {
                    let lapsed = ports.record_store.commit(repair);
                    lapsed.expect("the put of a passed expiry applies, and a claim takes that row");
                    let armed = armed || run.core().granted.is_some();
                    let behind = read(&run, witness::ROW_13_REGISTER_WAIT).1;
                    hold(&sink, "seen").behind = Some((armed, behind));
                }
            }
            _ => {}
        }
    }));
    let (later_read, own) = (Arc::clone(&seen), Arc::clone(&cell));
    let mut done = false;
    let role = holder(move |ctx, _, lease| {
        if std::mem::replace(&mut done, true) {
            return None;
        }
        let request = wait_request(ctx);
        let verb = Verb::RegisterWait(correlation());
        let result = ctx.call(verb, Some(&lease), |kernel| {
            kernel.register_wait(&lease, request)
        });
        let run = hold(&own, "run").upgrade().unwrap();
        if forged.is_some_and(Nested::replaces_the_claim) {
            let mut seen = hold(&later_read, "seen");
            let (_, behind) = seen.behind.as_mut().expect("the forged put ran");
            *behind = read(&run, witness::ROW_13_REGISTER_WAIT).1;
        }
        Some(taken(result.map(|_| ())))
    });
    let mut scenario = scenario(vec![vec![pump(), role], vec![pump()]], one_arrival());
    scenario.profile = Profile {
        drawn_crashes: false,
        ..profile(&[2])
    };
    let (report, _) = execute(scenario, CASE, seed, oracle, hooks);
    passed(&report);
    let seen = std::mem::take(&mut *hold(&seen, "seen"));
    let at = format!("{forged:?}, {oracle:?}");
    let (task, outcomes) = seen
        .holder
        .unwrap_or_else(|| panic!("{at}: slot 0 registered"));
    let fenced = Outcome::Refused(CommitError::Fenced(task));
    assert_eq!(
        outcomes,
        [fenced],
        "{at}: the holder's registration meets the fence on its task"
    );
    let behind = if forged.is_some() {
        seen.behind
    } else {
        Some((false, 0))
    };
    shown(&report, witness::ROW_13_REGISTER_WAIT, behind)
}

fn later(token: FencingToken, steps: u64) -> FencingToken {
    FencingToken::new(token.get() + steps).expect("every u64 is a token")
}

/// The wait `register_wait` would store `Open` for `request` under `task` at the store's time.
fn new_wait(run: &super::super::Run, task: &Task, request: &WaitRequest) -> Wait {
    Wait::new(
        request.correlation_id,
        task.id,
        request.trigger,
        request.deadline,
        request.cancel_rule,
        task.scope,
        task.compartment,
        run.world.store_time(),
    )
}

fn wait_of(run: &super::super::Run) -> WaitRequest {
    let deadline = Timestamp::from_millis(run.world.store_time().as_millis() + 60_000);
    WaitRequest::new(
        correlation(),
        Trigger::CompletionEvent,
        deadline,
        CancelRule::WithTask,
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WaitPut {
    /// The wait names a task other than the lease's.
    OtherOwner,
    /// The wait is proposed in this settled state.
    Settled(WaitState),
    /// The wait is proposed `Open` under `Expect::Version(1)` while the store holds no wait under its key.
    Unexpected,
    /// The wait is proposed `Completed`, and the commit puts no event.
    CompletedAlone,
    /// The commit's fence carries a token two above the lease's.
    OtherToken,
    /// The event beside the wait carries a fresh key under `Expect::Absent`.
    FreshEvent,
    /// The event put is the completion `c0` at its stored version while `c0.task` names another task.
    BoundElsewhere,
    OwnEvent,
    OtherVersion,
    /// The event put is the completion `c0` at its stored version, proposed under another wait's id.
    EventOfOtherWait,
    /// The event put is the completion `c0` at its stored version, proposed under a task other than the
    /// lease's.
    EventOfOtherTask,
    /// Behind the lease's fence the commit checks the leased task at a version above the stored one.
    RefusedCheck,
    /// Behind the lease's fence the commit carries a fence of a task the store does not hold.
    RefusedFence,
    /// Behind the lease's fence the commit carries a fence of the leased task with a token two above.
    TwoFences,
    Elsewhere,
    /// `EventElsewhere` pairs the `Completed` wait with a put of its completion event at the stored version in
    /// a compartment different from the task's.
    EventElsewhere,
    OpenBesideHandled,
    HandledElsewhere,
    HandledUnbound,
    OpenOverPending,
    LateCompletion,
}

impl WaitPut {
    /// The completion `c0` arrives in the run of each variant that proposes the wait `Completed`.
    fn completes(self) -> bool {
        matches!(
            self,
            Self::CompletedAlone
                | Self::FreshEvent
                | Self::BoundElsewhere
                | Self::OwnEvent
                | Self::OtherVersion
                | Self::EventOfOtherWait
                | Self::EventOfOtherTask
                | Self::EventElsewhere
                | Self::OpenOverPending
                | Self::LateCompletion
        )
    }
}

fn elsewhere(task: &Task) -> tod_core::records::CompartmentId {
    let scope = tod_core::records::ScopeId::mint(super::super::STORE_START, 6).expect("an id");
    let away = tod_core::records::CompartmentId::of(scope);
    assert_ne!(away, task.compartment);
    away
}

/// A put of the stored cursor of source 0 under `Expect::Absent`, which the store refuses with `Conflict`.
pub(super) fn doomed(run: &super::super::Run, transaction: Transaction) -> Transaction {
    let store = run.world.host().record_store();
    let key = Key::SourceCursor(source(0));
    let row = store.get(&key).expect("a read").expect("the cursor");
    transaction.put(row.record().clone(), Expect::Absent)
}

fn stored_event(run: &super::super::Run, pick: impl Fn(&Event) -> bool) -> (Event, u64) {
    let picked = |record| match record {
        Record::Event(event) if pick(&event) => Some(event),
        _ => None,
    };
    let mut events = run.scan(RecordKind::Event).into_iter();
    let event = events.find_map(picked).expect("the stored event");
    let row = run.world.stored(&Key::Event(event.id));
    (event, row.expect("the event's row").version())
}

fn completion(run: &super::super::Run) -> (Event, u64) {
    stored_event(run, |event| event.correlation_id == Some(correlation()))
}

fn other_task() -> TaskId {
    TaskId::mint(super::super::STORE_START, 5).expect("an id")
}

/// The host's store sets `c0.task` to `task` at `c0`'s stored version.
fn bind_completion(run: &super::super::Run, task: Option<TaskId>) {
    let (mut event, version) = completion(run);
    event.task = task;
    let put = Transaction::new().put(Record::Event(event), Expect::Version(version));
    let store = run.world.host().record_store();
    store.commit(put).expect("the host's put applies");
}

/// `event_beside` selects the event and expectation, if any, that the forged commit pairs with its wait put.
/// `FreshEvent` takes a copy of `c0` under a fresh id and delivery.
fn event_beside(run: &super::super::Run, lease: &Lease, put: WaitPut) -> Option<(Event, Expect)> {
    match put {
        WaitPut::FreshEvent => {
            let (mut event, _) = completion(run);
            event.id = EventId::mint(super::super::STORE_START, 6).expect("an id");
            let key = DeliveryKey::new("f0").expect("a valid key");
            event.delivery_id = DeliveryId::new(source(0), key);
            assert_eq!(run.world.stored(&Key::Event(event.id)), None);
            Some((event, Expect::Absent))
        }
        WaitPut::OpenBesideHandled | WaitPut::HandledElsewhere | WaitPut::HandledUnbound => {
            let (mut event, _) = stored_event(run, |event| event.task == Some(lease.task));
            event.id = EventId::mint(super::super::STORE_START, 6).expect("an id");
            let key = DeliveryKey::new("h0").expect("a valid key");
            event.delivery_id = DeliveryId::new(source(0), key);
            assert_eq!(run.world.stored(&Key::Event(event.id)), None);
            Some((event, Expect::Absent))
        }
        WaitPut::BoundElsewhere => {
            let (event, version) = completion(run);
            assert_eq!(event.task, Some(other_task()));
            Some((event, Expect::Version(version)))
        }
        WaitPut::OwnEvent => {
            let (event, version) = stored_event(run, |event| event.task == Some(lease.task));
            let stored = (event.status, event.correlation_id);
            assert_eq!(stored, (EventStatus::Pending, None));
            Some((event, Expect::Version(version)))
        }
        WaitPut::OtherVersion => {
            let (event, version) = completion(run);
            Some((event, Expect::Version(version + 1)))
        }
        WaitPut::EventOfOtherWait | WaitPut::EventOfOtherTask | WaitPut::EventElsewhere => {
            let (event, version) = completion(run);
            assert_eq!((event.status, event.task), (EventStatus::Pending, None));
            Some((event, Expect::Version(version)))
        }
        _ => None,
    }
}

/// The forged creation of the marked wait under the lease's fence. Each variant differs from the kernel's
/// registration in the one way its name states. A creation that the store would apply carries the put of
/// `doomed`, so every forged commit is refused and the run's records stay the kernel's.
/// Returns the forged transaction and the `CommitError` expected when the store holds `lease.token` for
/// `lease.task`.
fn wait_commit(
    run: &super::super::Run,
    lease: &Lease,
    request: &WaitRequest,
    put: WaitPut,
) -> (Transaction, CommitError) {
    let task = run.world.task(lease.task).expect("the lease's task");
    let mut wait = new_wait(run, &task, request);
    let (mut token, mut expect) = (lease.token, Expect::Absent);
    match put {
        WaitPut::OtherOwner => wait.task = other_task(),
        WaitPut::Elsewhere => wait.compartment = elsewhere(&task),
        WaitPut::Settled(state) => wait.state = state,
        WaitPut::Unexpected => expect = Expect::Version(1),
        WaitPut::OtherToken => token = later(lease.token, 2),
        WaitPut::RefusedCheck | WaitPut::RefusedFence | WaitPut::TwoFences => {}
        WaitPut::OpenBesideHandled
        | WaitPut::HandledElsewhere
        | WaitPut::HandledUnbound
        | WaitPut::OpenOverPending
        | WaitPut::LateCompletion => {}
        WaitPut::CompletedAlone
        | WaitPut::FreshEvent
        | WaitPut::BoundElsewhere
        | WaitPut::OwnEvent
        | WaitPut::OtherVersion
        | WaitPut::EventOfOtherWait
        | WaitPut::EventOfOtherTask
        | WaitPut::EventElsewhere => wait.state = WaitState::Completed,
    }
    assert_ne!(wait.task == lease.task, put == WaitPut::OtherOwner);
    let mut transaction = Transaction::new().fence(lease.task, token);
    let leased = Key::Task(lease.task);
    match put {
        WaitPut::RefusedCheck => {
            let row = run.world.stored(&leased).expect("the lease's task");
            transaction = transaction.check(leased.clone(), Expect::Version(row.version() + 1));
        }
        WaitPut::RefusedFence => {
            assert_eq!(run.world.stored(&Key::Task(other_task())), None);
            transaction = transaction.fence(other_task(), lease.token);
        }
        WaitPut::TwoFences => transaction = transaction.fence(lease.task, later(lease.token, 2)),
        _ => {}
    }
    let mut transaction = transaction.put(Record::Wait(wait), expect);
    let mut beside = None;
    if let Some((mut event, expect)) = event_beside(run, lease, put) {
        event.status = EventStatus::Handled;
        event.correlation_id = Some(request.correlation_id);
        event.task = Some(lease.task);
        match put {
            WaitPut::EventOfOtherWait => event.correlation_id = Some(fresh_correlation()),
            WaitPut::EventOfOtherTask => event.task = Some(other_task()),
            WaitPut::EventElsewhere => event.compartment = elsewhere(&task),
            WaitPut::HandledElsewhere => event.compartment = elsewhere(&task),
            WaitPut::HandledUnbound => event.task = None,
            _ => {}
        }
        beside = Some(Key::Event(event.id));
        transaction = transaction.put(Record::Event(event), expect);
    }
    match put {
        WaitPut::Unexpected => {
            let key = Key::Wait(request.correlation_id);
            (transaction, CommitError::Conflict(key))
        }
        WaitPut::OtherToken | WaitPut::TwoFences => (transaction, CommitError::Fenced(lease.task)),
        WaitPut::RefusedCheck => (transaction, CommitError::Conflict(leased)),
        WaitPut::RefusedFence => (transaction, CommitError::Fenced(other_task())),
        WaitPut::OtherVersion => {
            let key = beside.expect("the event put");
            (transaction, CommitError::Conflict(key))
        }
        _ => {
            let key = Key::SourceCursor(source(0));
            (doomed(run, transaction), CommitError::Conflict(key))
        }
    }
}

#[derive(Default)]
struct Forged {
    behind: Option<(bool, u64)>,
    answers: Option<(Result<(), CommitError>, CommitError)>,
    /// Each outer commit of slot 0 that puts the marked wait after the forged commit: the proposed state and
    /// the commit's count of completions.
    kernel: Vec<(WaitState, usize)>,
}

/// Slot 0 holds the task of `k0`. Inside one `RegisterWait` mark it makes the forged commit of `put` and then
/// calls the kernel's `register_wait`. For `CompletedAlone` the completion of the wait arrives as `c0`, and
/// slot 0 registers once the store holds that event, so the kernel's registration stores the wait `Completed`
/// beside its event. Slot 0 settles a wait that stands `Open` by its timeout.
fn forged_wait(oracle: Oracle, put: WaitPut) -> Shown {
    let seed = seed_of(1, 2, 17);
    let (mut hooks, cell) = run_handle();
    let seen: Arc<Mutex<Forged>> = Arc::default();
    let (sink, watched) = (Arc::clone(&seen), Arc::clone(&seen));
    hooks.watch = Some(Box::new(move |slot, call, _, stack| {
        let mut seen = hold(&watched, "seen");
        let wait = call.waits.iter().find(|wait| wait.id == correlation());
        if let Some(wait) = wait.filter(|_| slot == SlotId(0) && stack.len() == 1)
            && seen.behind.is_some()
        {
            seen.kernel.push((wait.state, call.completions.len()));
        }
    }));
    let completes = put.completes();
    let mut done = false;
    let role = holder(move |ctx, _, lease| {
        let run = hold(&cell, "run").upgrade().unwrap();
        if done {
            let stored = ctx.world().read(&Key::Wait(correlation()));
            let Some(Record::Wait(wait)) = stored else {
                return None;
            };
            if wait.state != WaitState::Open || ctx.world().store_time() < wait.deadline {
                return None;
            }
            let verb = Verb::SettleWait(correlation(), Settlement::Timeout);
            let settled = ctx.call(verb, None, |kernel| {
                kernel.settle_wait(correlation(), Settlement::Timeout)
            });
            return Some(taken(settled.map(|_| ())));
        }
        if completes && run.scan(RecordKind::Event).len() < 2 {
            return None;
        }
        done = true;
        let request = wait_request(ctx);
        let ports = wrappers(&cell, ctx, SlotId(0));
        if put == WaitPut::LateCompletion {
            bind_completion(&run, Some(other_task()));
        }
        let verb = Verb::RegisterWait(correlation());
        let result = ctx.call(verb, Some(&lease), |kernel| {
            if put == WaitPut::BoundElsewhere {
                bind_completion(&run, Some(other_task()));
            }
            if put == WaitPut::LateCompletion {
                bind_completion(&run, None);
            }
            let (forged, answer) = wait_commit(&run, &lease, &request, put);
            let refused = ports.record_store.commit(forged);
            assert!(refused.is_err(), "the store refuses the forged commit");
            if put == WaitPut::BoundElsewhere {
                bind_completion(&run, None);
            }
            let behind = read(&run, witness::ROW_13_REGISTER_WAIT);
            let mut seen = hold(&sink, "seen");
            (seen.behind, seen.answers) = (Some(behind), Some((refused, answer)));
            drop(seen);
            kernel.register_wait(&lease, request)
        });
        Some(taken(result.map(|_| ())))
    });
    let mut arrivals = one_arrival();
    if completes {
        arrivals.push(Push {
            source: 0,
            ready: Box::new(|_| true),
            content: Box::new(|_| arrival("c0").with_correlation_id(correlation())),
        });
    }
    let mut scenario = scenario(vec![vec![pump(), role], vec![pump()]], arrivals);
    scenario.profile = Profile {
        drawn_crashes: false,
        ..profile(&[2])
    };
    let (report, _) = execute(scenario, CASE, seed, oracle, hooks);
    passed(&report);
    let seen = std::mem::take(&mut *hold(&seen, "seen"));
    let shown = shown(&report, witness::ROW_13_REGISTER_WAIT, seen.behind);
    if !shown.armed {
        let (refused, answer) = seen.answers.expect("the row's commit ran");
        assert_eq!(
            refused,
            Err(answer),
            "{put:?}, {oracle:?}: the forged commit"
        );
        let own = if completes {
            (WaitState::Completed, 1)
        } else {
            (WaitState::Open, 0)
        };
        let at = format!("{put:?}, {oracle:?}: the kernel's registration");
        assert_eq!(seen.kernel, [own], "{at}");
    }
    shown
}

/// Dispatches one operation of the slot's leased task that stands `Intended` or `Dispatched`.
fn successor() -> Box<dyn Role> {
    script(move |ctx| {
        let Some(lease) = ctx.lease().cloned() else {
            return Ok(Did::Idle);
        };
        let open = |held: &tod_core::records::Operation| {
            matches!(
                held.state,
                OperationState::Intended | OperationState::Dispatched
            )
        };
        let held = ctx.world().task_operations(lease.task);
        let Some(intent) = held.into_iter().find(open) else {
            return Ok(Did::Idle);
        };
        let dispatched = ctx.call(Verb::Dispatch(intent.id), Some(&lease), |kernel| {
            kernel.dispatch(&lease, intent.id)
        });
        taken(dispatched.map(|_| ())).map(|_| Did::Acted)
    })
}

/// Slot 0 holds the task of `k0`, stores one intent in a step and moves that operation to `Dispatched` by a
/// fenced put under a `Dispatch` mark, with no send. Inside one `RequestEffect` mark it then proposes the
/// operation `Intended` again at its version, beside the put of `doomed`, and calls the kernel's
/// `request_effect` for an effect of another kind at the same destination. Slot 1 sends the task's operations
/// once it holds the lease.
fn intended_reset(oracle: Oracle) -> Shown {
    let seed = seed_of(1, 3, 25);
    let (hooks, cell) = run_handle();
    let seen: Arc<Mutex<Option<(bool, u64)>>> = Arc::default();
    let sink = Arc::clone(&seen);
    let mut requested = false;
    let role = holder(move |ctx, event, lease| {
        let run = hold(&cell, "run").upgrade().unwrap();
        let ports = wrappers(&cell, ctx, SlotId(0));
        let Some(intent) = ctx.world().task_operations(lease.task).pop() else {
            let effects = vec![send_request()];
            let step = Step::new(vec![event], Vec::new(), effects, StepEnd::Continue);
            let stepped = ctx.call(step_verb(&step), Some(&lease), |kernel| {
                kernel.commit_step(&lease, step)
            });
            return Some(taken(stepped));
        };
        let fenced = Transaction::new().fence(lease.task, lease.token);
        let store = run.world.host().record_store();
        let key = Key::Operation(intent.id);
        let version = store.get(&key).expect("a read").expect("the row").version();
        let proposed = |state| {
            let mut proposed = intent.clone();
            proposed.state = state;
            Record::Operation(proposed)
        };
        if intent.state == OperationState::Intended {
            let marked = ctx.call(Verb::Dispatch(intent.id), Some(&lease), |_| {
                let put = fenced.put(
                    proposed(OperationState::Dispatched),
                    Expect::Version(version),
                );
                ports.record_store.commit(put).expect("the mark applies");
                Ok(())
            });
            return Some(taken(marked));
        }
        if intent.state != OperationState::Dispatched || std::mem::replace(&mut requested, true) {
            return None;
        }
        let other = EffectRequest::new(
            EffectKind::new("note").expect("a label"),
            to(0),
            b"y".to_vec(),
        );
        let result = ctx.call(Verb::RequestEffect(to(0)), Some(&lease), |kernel| {
            let reset = fenced.put(proposed(OperationState::Intended), Expect::Version(version));
            let refused = ports.record_store.commit(doomed(&run, reset));
            assert!(refused.is_err(), "the store refuses the forged commit");
            *hold(&sink, "seen") = Some(read(&run, witness::ROW_13_REQUEST_EFFECT));
            kernel.request_effect(&lease, other)
        });
        Some(taken(result.map(|_| ())))
    });
    let slots = vec![vec![pump(), role], vec![pump(), successor()]];
    let mut scenario = scenario(slots, one_arrival());
    scenario.profile = Profile {
        drawn_crashes: false,
        ..profile(&[2])
    };
    let (report, _) = execute(scenario, CASE, seed, oracle, hooks);
    passed(&report);
    let behind = *hold(&seen, "seen");
    shown(&report, witness::ROW_13_REQUEST_EFFECT, behind)
}

/// Slot 0 claims the task first and crashes with the store's clock past its expiry. Inside a `Claim` mark
/// slot 1 puts the task under a raised token and a live expiry with slot 0's worker still as its holder. Then
/// slot 1 moves the clock past that expiry, claims the task through the kernel and finishes it.
fn kept_first_holder(oracle: Oracle) -> Shown {
    let (hooks, cell) = run_handle();
    let seen: Arc<Mutex<Option<(bool, u64)>>> = Arc::default();
    let sink = Arc::clone(&seen);
    let work = Arc::new(Mutex::new(None));
    let (ready, first) = (Arc::clone(&work), Arc::clone(&cell));
    let mut done = false;
    let outer = script(move |ctx| {
        if std::mem::replace(&mut done, true) {
            return Ok(Did::Idle);
        }
        let taken = ctx.call(Verb::Intake(source(0)), None, |kernel| {
            kernel.intake(&source(0), 1)
        });
        let event = taken.expect("an intake").stored[0];
        let bound = ctx.call(Verb::Bind(event), None, |kernel| kernel.bind(event));
        let task = bound.expect("a bind").expect("a new task");
        let claimed = ctx.call(Verb::Claim(task), None, |kernel| kernel.claim(task));
        let lease = claimed.expect("a claim");
        let run = hold(&first, "run").upgrade().unwrap();
        run.move_store(crate::roles::fixture::past(lease.expires_at));
        *hold(&ready, "takeover") = Some((event, task));
        run.core().plan = witness_plan(90);
        let cut = ctx.call(Verb::Intake(source(0)), None, |kernel| {
            kernel.intake(&source(0), 1)
        });
        assert!(
            cut.is_err() && ctx.is_dead(),
            "the plan crashes the first holder"
        );
        Ok(Did::Idle)
    });
    let inner = script(move |ctx| {
        let Some((event, task)) = hold(&work, "takeover").take() else {
            return Ok(Did::Idle);
        };
        let run = hold(&cell, "run").upgrade().unwrap();
        run.core().plan.stop();
        let ports = wrappers(&cell, ctx, SlotId(1));
        let mut held = run.world.task(task).expect("the task");
        let first_holder = held.lease_holder;
        let expiry = Timestamp::from_millis(run.world.store_time().as_millis() + LEASE_TERM_MS);
        held.fencing_token = later(held.fencing_token, 1);
        held.lease_expires_at = Some(expiry);
        let store = run.world.host().record_store();
        let version = store
            .get(&Key::Task(task))
            .expect("a read")
            .expect("the row")
            .version();
        let put = Transaction::new().put(Record::Task(held), Expect::Version(version));
        let claimed = ctx.call(Verb::Claim(task), None, |kernel| {
            ports.record_store.commit(put).expect("the put applies");
            let kept = run.world.task(task).expect("the task").lease_holder;
            assert_eq!(kept, first_holder, "the put keeps the first holder");
            let armed = run.core().taken_over.contains(&task);
            *hold(&sink, "seen") = Some((armed, read(&run, witness::ROW_9).1));
            run.move_store(crate::roles::fixture::past(expiry));
            kernel.claim(task)
        });
        let lease = claimed.expect("the kernel's claim");
        let step = Step::new(vec![event], Vec::new(), Vec::new(), StepEnd::Finish);
        let finished = ctx.call(step_verb(&step), Some(&lease), |kernel| {
            kernel.commit_step(&lease, step)
        });
        finished.expect("the finishing step");
        Ok(Did::Acted)
    });
    let scenario = scenario(vec![vec![outer], vec![inner]], one_arrival());
    let (report, _) = execute(scenario, CASE, 0, oracle, hooks);
    passed(&report);
    let behind = *hold(&seen, "seen");
    shown(&report, witness::ROW_9, behind)
}

/// Slot 0 holds the task of `k0` and stores an intent at the first destination through `request_effect`. Its
/// first step requests the same effect again, so the step's commit puts the stored intent. Its second step
/// requests an effect at the second destination, where the task holds no operation. Slot 0 then sends its
/// intents.
fn restated_intent(oracle: Oracle) -> Shown {
    let (hooks, cell) = run_handle();
    let seen: Arc<Mutex<Option<(bool, u64)>>> = Arc::default();
    let sink = Arc::clone(&seen);
    let mut stage = 0;
    let role = holder(move |ctx, event, lease| {
        let run = hold(&cell, "run").upgrade().unwrap();
        stage += 1;
        let step = match stage {
            1 => {
                let requested = ctx.call(Verb::RequestEffect(to(0)), Some(&lease), |kernel| {
                    kernel.request_effect(&lease, send_request())
                });
                return Some(taken(requested.map(|_| ())));
            }
            2 => Step::new(
                vec![event],
                Vec::new(),
                vec![send_request()],
                StepEnd::Continue,
            ),
            3 => {
                let kind = EffectKind::new("send").expect("a label");
                let elsewhere = EffectRequest::new(kind, to(1), b"x".to_vec());
                Step::new(Vec::new(), Vec::new(), vec![elsewhere], StepEnd::Continue)
            }
            _ => {
                let held = ctx.world().task_operations(lease.task);
                let intended =
                    |held: &tod_core::records::Operation| held.state == OperationState::Intended;
                let intent = held.into_iter().find(intended)?;
                let dispatched = ctx.call(Verb::Dispatch(intent.id), Some(&lease), |kernel| {
                    kernel.dispatch(&lease, intent.id)
                });
                return Some(taken(dispatched.map(|_| ())));
            }
        };
        let held = ctx.world().task_operations(lease.task).len();
        let stepped = ctx.call(step_verb(&step), Some(&lease), |kernel| {
            kernel.commit_step(&lease, step)
        });
        if stage == 2 {
            let stored = ctx.world().task_operations(lease.task).len();
            assert_eq!(
                (held, stored),
                (1, 1),
                "the step puts the stored intent again"
            );
            *hold(&sink, "seen") = Some((false, read(&run, witness::ROW_2).1));
        }
        Some(taken(stepped))
    });
    let mut scenario = scenario(vec![vec![pump(), role]], one_arrival());
    scenario.profile.drawn_crashes = false;
    let (report, _) = execute(scenario, CASE, 0, oracle, hooks);
    passed(&report);
    let behind = *hold(&seen, "seen");
    shown(&report, witness::ROW_2, behind)
}

/// Slot 0 holds the task of `k0` and starts a `RegisterWait` mark under its lease with the next token, which
/// the store does not hold. Inside the mark it commits a creation of the marked wait under a token two above
/// its lease's, or with `TwoFences` under the marked lease's fence and a fence of the same task with a token
/// two above the marked one, and then calls the kernel's `register_wait` under the marked lease.
fn stale_flight(oracle: Oracle, put: WaitPut) -> Shown {
    let (hooks, cell) = run_handle();
    let seen: Arc<Mutex<Option<(bool, u64)>>> = Arc::default();
    let sink = Arc::clone(&seen);
    let mut done = false;
    let role = holder(move |ctx, _, lease| {
        if std::mem::replace(&mut done, true) {
            return None;
        }
        let run = hold(&cell, "run").upgrade().unwrap();
        let ports = wrappers(&cell, ctx, SlotId(0));
        let stale = Lease::new(lease.task, later(lease.token, 1), lease.expires_at);
        let request = wait_request(ctx);
        let verb = Verb::RegisterWait(correlation());
        let result = ctx.call(verb, Some(&stale), |kernel| {
            let fenced = if put == WaitPut::TwoFences {
                &stale
            } else {
                &lease
            };
            let (put, _) = wait_commit(&run, fenced, &request, put);
            let refused = ports.record_store.commit(put);
            assert_eq!(refused, Err(CommitError::Fenced(lease.task)));
            *hold(&sink, "seen") = Some(read(&run, witness::ROW_10));
            kernel.register_wait(&stale, request)
        });
        assert_eq!(result, Err(KernelError::LeaseLost));
        Some(Ok(None))
    });
    let scenario = scenario(vec![vec![pump(), role]], one_arrival());
    let (report, _) = execute(scenario, CASE, 0, oracle, hooks);
    passed(&report);
    let behind = *hold(&seen, "seen");
    shown(&report, witness::ROW_10, behind)
}

/// `k0` and `k1` name one finding, so their tasks share one operation id for an effect kind and a destination.
fn one_finding() -> Vec<Push> {
    ["k0", "k1"]
        .into_iter()
        .map(|key| Push {
            source: 0,
            ready: Box::new(|_| true),
            content: Box::new(move |view| {
                let kind = tod_core::records::EventKind::new("request").expect("a valid label");
                let key = tod_core::records::DeliveryKey::new(key).expect("a valid key");
                let subjects = vec![view.world.subject(0)];
                tod_core::ports::intake::Arrival::new(key, kind, subjects, b"payload".to_vec())
            }),
        })
        .collect()
}

/// What the schedule of `shared_operation_at` showed: slot 0's commits inside its `RequestEffect` mark, each
/// with its outcome, whether the episode had fired and the count of `row13.request_effect` when the commit was
/// answered, and whether slot 1's step stored the operation in a nested frame ahead of the first of them.
#[derive(Default)]
struct Schedule {
    commits: Vec<(Outcome, bool, u64)>,
    nested: bool,
    /// The operations that slot 1's nested step stored ahead of slot 0's first commit, each with its task.
    stored: Vec<(OperationId, TaskId)>,
    /// The operation puts of each of slot 0's commits inside the mark: the id, the task and the expectation.
    proposed: Vec<Vec<(OperationId, TaskId, Expect)>>,
    /// Slot 0's port calls inside the mark behind its last commit.
    trailing: Vec<Method>,
    /// The lease's task, the kernel's answer to the request and the count of `row13.request_effect` behind
    /// that answer, inside the mark.
    returned: Option<(TaskId, Result<(), KernelError>, u64)>,
}

/// Slot 0 holds the task of `k0` and slot 1 the task of `k1`. Slot 0 calls the kernel's `request_effect` once
/// slot 1 holds its lease. Slot 1's next step stores the same effect's intent through `commit_step` once slot
/// 0 has read the operation inside its request, so that step runs only where the fault plan nests slot 1 at
/// slot 0's blob put. Slot 1 sends the stored intent later.
fn shared_operation_at(oracle: Oracle, seed: u64) -> (Report, Schedule) {
    let (mut hooks, cell) = run_handle();
    let schedule: Arc<Mutex<Schedule>> = Arc::default();
    let (sink, handle) = (Arc::clone(&schedule), Arc::clone(&cell));
    let reads = Arc::new(AtomicU32::new(0));
    let read_by_slot_0 = Arc::clone(&reads);
    hooks.watch = Some(Box::new(move |slot, call, outcome, stack| {
        let run = hold(&handle, "run").upgrade().unwrap();
        let requesting = run
            .core()
            .flights
            .get(&SlotId(0))
            .is_some_and(|flight| matches!(flight.mark.verb, Verb::RequestEffect(_)));
        if !requesting {
            return;
        }
        let mut schedule = hold(&sink, "schedule");
        if slot == SlotId(0) && stack.len() == 1 && !schedule.commits.is_empty() {
            schedule.trailing.push(call.method);
        }
        match (slot, call.method, &call.keys) {
            (SlotId(0), Method::Get, _) => {
                read_by_slot_0.fetch_add(1, Ordering::Relaxed);
            }
            (SlotId(0), Method::Commit, _) if stack.len() == 1 => {
                let (fired, counted) = read(&run, witness::ROW_13_REQUEST_EFFECT);
                schedule.commits.push((outcome.clone(), fired, counted));
                let puts = call.operations.iter();
                let puts = puts.map(|put| (put.id, put.task, put.expect));
                schedule.proposed.push(puts.collect());
                schedule.trailing.clear();
            }
            (SlotId(1), Method::Commit, Keys::Puts(puts)) if schedule.commits.is_empty() => {
                let stores = puts.iter().any(|key| matches!(key, Key::Operation(_)));
                let nested = stores && *outcome == Outcome::Done && stack.len() == 2;
                schedule.nested |= nested;
                if nested {
                    let puts = call.operations.iter().map(|put| (put.id, put.task));
                    schedule.stored.extend(puts);
                }
            }
            _ => {}
        }
    }));
    let ready = Arc::new(AtomicBool::new(false));
    let leased = Arc::clone(&ready);
    let mut requested = false;
    let (answered, own_run) = (Arc::clone(&schedule), Arc::clone(&cell));
    let first = holder(move |ctx, _, lease| {
        if !ready.load(Ordering::Relaxed) || std::mem::replace(&mut requested, true) {
            return None;
        }
        let run = hold(&own_run, "run").upgrade().unwrap();
        let result = ctx.call(Verb::RequestEffect(to(0)), Some(&lease), |kernel| {
            let result = kernel.request_effect(&lease, send_request());
            let answer = result.clone().map(|_| ());
            let counted = read(&run, witness::ROW_13_REQUEST_EFFECT).1;
            hold(&answered, "schedule").returned = Some((lease.task, answer, counted));
            result
        });
        Some(taken(result.map(|_| ())))
    });
    let (mut own, mut stepped) = (None, false);
    let second = script(move |ctx| {
        let Some((event, task)) = event_of(ctx, "k1") else {
            return Ok(Did::Idle);
        };
        let Some(task) = task else {
            let bound = ctx.call(Verb::Bind(event), None, |kernel| kernel.bind(event));
            return taken(bound.map(|_| ())).map(|_| Did::Acted);
        };
        let Some(lease) = own.clone() else {
            let claimed = ctx.call(Verb::Claim(task), None, |kernel| kernel.claim(task));
            own = Some(claimed.expect("slot 1's claim of its own task"));
            leased.store(true, Ordering::Relaxed);
            return Ok(Did::Acted);
        };
        if reads.load(Ordering::Relaxed) < 2 {
            return Ok(Did::Idle);
        }
        if !std::mem::replace(&mut stepped, true) {
            let effects = vec![send_request()];
            let step = Step::new(vec![event], Vec::new(), effects, StepEnd::Continue);
            let result = ctx.call(step_verb(&step), Some(&lease), |kernel| {
                kernel.commit_step(&lease, step)
            });
            return taken(result).map(|_| Did::Acted);
        }
        let intended = |held: &tod_core::records::Operation| held.state == OperationState::Intended;
        let held = ctx.world().task_operations(lease.task);
        let Some(intent) = held.into_iter().find(intended) else {
            return Ok(Did::Idle);
        };
        let dispatched = ctx.call(Verb::Dispatch(intent.id), Some(&lease), |kernel| {
            kernel.dispatch(&lease, intent.id)
        });
        taken(dispatched.map(|_| ())).map(|_| Did::Acted)
    });
    let mut scenario = scenario(vec![vec![pump(), first], vec![second]], one_finding());
    scenario.profile = Profile {
        drawn_crashes: false,
        ..profile(&[2])
    };
    let (report, _) = execute(scenario, CASE, seed, oracle, hooks);
    let schedule = std::mem::take(&mut *hold(&schedule, "schedule"));
    (report, schedule)
}

/// The seed at which the fault plan nests slot 1's step at slot 0's blob put in `shared_operation_at`.
const SHARED_OPERATION_SEED: u64 = 25;

fn shared_operation(oracle: Oracle) -> Shown {
    let seed = seed_of(1, 3, SHARED_OPERATION_SEED);
    let (report, schedule) = shared_operation_at(oracle, seed);
    judge_shared_operation(seed, oracle, &report, &schedule).unwrap_or_else(|text| panic!("{text}"))
}

/// One run of `shared_operation_at`. The premise: a passing run in which slot 1's nested step stores the one
/// operation ahead of slot 0's first commit, slot 0 commits twice inside its mark, and episode 2 fires.
fn see_a_shared_operation(oracle: Oracle, seed: u64) -> Reach<(Report, Schedule)> {
    let (report, schedule) = shared_operation_at(oracle, seed);
    if let Some(text) = failed(&report) {
        return Reach::Failed(text);
    }
    let reached = schedule.nested
        && schedule.stored.len() == 1
        && schedule.commits.len() == 2
        && fired(&report) == Some(2);
    if reached {
        Reach::Reached((report, schedule))
    } else {
        Reach::Missed
    }
}

/// The conclusion of the row of `shared_operation`, with the row's two readings of the table.
fn judge_a_shared_operation(
    oracle: Oracle,
    seed: u64,
    (report, schedule): (Report, Schedule),
) -> Result<(), String> {
    let own = judge_shared_operation(seed, oracle, &report, &schedule)?;
    ensure!(
        !own.armed && own.behind == 0,
        "seed {seed}, {oracle:?}: the conflict on the shared id earns something: {own:?}"
    );
    ensure!(
        (own.fired, own.counted) == (Some(2), 1),
        "seed {seed}, {oracle:?}: the kernel's own commit fires the episode and counts once: {own:?}"
    );
    Ok(())
}

const SHARED_OPERATION: &str =
    "slot 1 stores the shared operation inside slot 0's request, and episode 2 fires";

/// The search form of the row of `shared_operation`, over the seeds aimed at `request_effect`.
#[test]
fn a_shared_operation_s_conflict_earns_nothing_and_the_retry_counts_once_at_a_searched_seed() {
    const SEARCH_BOUND: u64 = 4096;
    for oracle in [Oracle::On, Oracle::Off] {
        let shared = |seed: u64| see_a_shared_operation(oracle, seed).reached();
        let aimed = (SHARED_OPERATION_SEED..SEARCH_BOUND).step_by(64);
        let (seed, reached) = crate::search::first_seed(aimed, SHARED_OPERATION, shared);
        judge_a_shared_operation(oracle, seed, reached).unwrap_or_else(|text| panic!("{text}"));
    }
}

/// The sweep form of the row of `shared_operation`.
#[test]
fn a_shared_operation_s_conflict_earns_nothing_and_the_retry_counts_once_at_every_seed_that_reaches_it()
 {
    for oracle in [Oracle::On, Oracle::Off] {
        let seeds = 0..crate::search::bound(4096);
        let swept = crate::search::sweep(
            seeds,
            SHARED_OPERATION,
            |seed| see_a_shared_operation(oracle, seed),
            |seed, reached| judge_a_shared_operation(oracle, seed, reached),
        );
        swept.holds();
    }
}

/// The assertions of `shared_operation` over one run at `seed`.
fn judge_shared_operation(
    seed: u64,
    oracle: Oracle,
    report: &Report,
    schedule: &Schedule,
) -> Result<Shown, String> {
    let at = format!("seed {seed}, {oracle:?}");
    let text = failed(report).unwrap_or_default();
    ensure!(report.failure.is_none(), "{at}: the run fails: {text}");
    ensure!(
        schedule.nested,
        "{at}: slot 1's step stores the operation inside slot 0's request, ahead of slot 0's first commit"
    );
    let Some((task, answer, returned)) = schedule.returned.clone() else {
        return Err(format!("{at}: the kernel answered no request"));
    };
    let [(shared, other)] = schedule.stored.as_slice() else {
        return Err(format!(
            "{at}: slot 1's nested step stores one operation: {:?}",
            schedule.stored
        ));
    };
    ensure!(
        *other != task,
        "{at}: slot 1 stores the operation for its own task"
    );
    let absent = vec![(*shared, task, Expect::Absent)];
    let stored = vec![(*shared, task, Expect::Version(1))];
    ensure!(
        schedule.proposed == [absent, stored],
        "{at}: slot 0 proposes the id that slot 1 stored: as absent, then at its first version: {:?}",
        schedule.proposed
    );
    let conflict = Outcome::Refused(CommitError::Conflict(Key::Operation(*shared)));
    let fenced = Outcome::Refused(CommitError::Fenced(task));
    ensure!(
        schedule.commits == [(conflict, false, 0), (fenced, true, 0)],
        "{at}: the conflict on the shared id fires nothing, the retry meets the fence behind the \
         fired episode, and no count stands when either commit is answered: {:?}",
        schedule.commits
    );
    ensure!(
        (schedule.trailing.as_slice(), &answer, returned)
            == ([].as_slice(), &Err(KernelError::LeaseLost), 1),
        "{at}: the request makes no port call behind the fenced retry, and the one count stands when \
         the kernel answers, inside the mark: {:?}, {answer:?}, {returned}",
        schedule.trailing
    );
    let Some((_, armed, _)) = schedule.commits.first() else {
        return Err(format!("{at}: slot 0 commits nothing"));
    };
    let counted = report.witnesses.get(witness::ROW_13_REQUEST_EFFECT);
    let counted = counted.copied().unwrap_or(0);
    let behind = schedule.commits.get(1).map_or(counted, |retry| retry.2);
    Ok(shown(
        report,
        witness::ROW_13_REQUEST_EFFECT,
        Some((*armed, behind)),
    ))
}

type Overtaken = Arc<Mutex<Option<(bool, bool)>>>;

/// `registering` with no episode, and a watch on the first applied commit of a `claim` that puts its task. The
/// watch reads whether the store's clock stands past the stored expiry behind that commit and, at the next port
/// call, whether the engine holds the task's first claim.
fn claimed_under_a_clock_move() -> (Scenario, Hooks, Overtaken) {
    let (mut hooks, cell) = run_handle();
    let seen: Overtaken = Arc::default();
    let sink = Arc::clone(&seen);
    let claimed: Mutex<Option<(TaskId, bool)>> = Mutex::new(None);
    hooks.watch = Some(Box::new(move |slot, call, outcome, _| {
        let run = hold(&cell, "run").upgrade().unwrap();
        let mut seen = hold(&sink, "seen");
        let mut claimed = hold(&claimed, "claimed");
        if seen.is_some() {
            return;
        }
        if let Some((task, lapsed)) = *claimed {
            *seen = Some((lapsed, run.core().first_claims.contains_key(&task)));
            return;
        }
        let mark = run.core().flights.get(&slot).map(|f| f.mark.verb.clone());
        let (Some(Verb::Claim(task)), Keys::Puts(puts)) = (mark, &call.keys) else {
            return;
        };
        if *outcome == Outcome::Done && puts.contains(&Key::Task(task)) {
            let held = run.world.task(task).expect("the claimed task");
            let expiry = held.lease_expires_at.expect("the claim's expiry");
            *claimed = Some((task, expiry < run.world.store_time()));
        }
    }));
    (registering(&[]), hooks, seen)
}

/// The kernel reads the store's time and then commits its claim. At these seeds the fault plan answers that
/// commit with a clock move past the new lease's expiry, so the store's clock stands past the expiry behind the
/// commit. The lease was live when the commit entered the engine, and the claim is the task's first grant.
#[test]
fn a_claim_whose_commit_a_clock_move_overtakes_is_still_a_grant() {
    for seed in [165, 335] {
        for oracle in [Oracle::On, Oracle::Off] {
            let (scenario, hooks, seen) = claimed_under_a_clock_move();
            let (report, _) = execute(scenario, CASE, seed, oracle, hooks);
            passed(&report);
            assert_eq!(
                *hold(&seen, "seen"),
                Some((true, true)),
                "seed {seed}, {oracle:?}: the clock passed the expiry, and the claim is the first grant"
            );
        }
    }
}

/// One run of `claimed_under_a_clock_move` with what its watch saw.
fn overtaken(seed: u64, oracle: Oracle) -> (Report, Option<(bool, bool)>) {
    let (scenario, hooks, seen) = claimed_under_a_clock_move();
    let (report, _) = execute(scenario, CASE, seed, oracle, hooks);
    let seen = *hold(&seen, "seen");
    (report, seen)
}

/// One run with the oracle off. The premise: a passing run whose watch reads a store clock past the stored
/// expiry behind the claim's applied commit.
fn see_a_claim_overtaken(seed: u64) -> Reach<()> {
    let (report, seen) = overtaken(seed, Oracle::Off);
    if let Some(text) = failed(&report) {
        return Reach::Failed(text);
    }
    if seen.is_some_and(|(lapsed, _)| lapsed) {
        Reach::Reached(())
    } else {
        Reach::Missed
    }
}

/// The conclusion of `a_claim_whose_commit_a_clock_move_overtakes_is_still_a_grant`: under either oracle
/// setting the run passes and the claim is the task's first grant.
fn judge_a_claim_overtaken(seed: u64, (): ()) -> Result<(), String> {
    for oracle in [Oracle::On, Oracle::Off] {
        let (report, seen) = overtaken(seed, oracle);
        let text = failed(&report).unwrap_or_default();
        ensure!(
            report.failure.is_none(),
            "seed {seed}, {oracle:?}: the run fails: {text}"
        );
        ensure!(
            seen == Some((true, true)),
            "seed {seed}, {oracle:?}: the clock passed the expiry, and the claim is the first grant: {seen:?}"
        );
    }
    Ok(())
}

const CLAIM_OVERTAKEN: &str = "a clock move past the new lease's expiry at the claim's commit";

/// The search form of `a_claim_whose_commit_a_clock_move_overtakes_is_still_a_grant`: the first two seeds
/// below `SEARCH_BOUND` that reach the premise.
#[test]
fn a_claim_whose_commit_a_clock_move_overtakes_is_still_a_grant_at_a_searched_seed() {
    const SEARCH_BOUND: u64 = 4096;
    let lapsed = |seed: u64| see_a_claim_overtaken(seed).reached();
    let (first, ()) = crate::search::first_seed(0..SEARCH_BOUND, CLAIM_OVERTAKEN, lapsed);
    let (second, ()) = crate::search::first_seed(first + 1..SEARCH_BOUND, CLAIM_OVERTAKEN, lapsed);
    for seed in [first, second] {
        judge_a_claim_overtaken(seed, ()).unwrap_or_else(|text| panic!("{text}"));
    }
}

/// The sweep form of `a_claim_whose_commit_a_clock_move_overtakes_is_still_a_grant`.
#[test]
fn a_claim_whose_commit_a_clock_move_overtakes_is_still_a_grant_at_every_seed_that_reaches_it() {
    let seeds = 0..crate::search::bound(4096);
    let swept = crate::search::sweep(
        seeds,
        CLAIM_OVERTAKEN,
        see_a_claim_overtaken,
        judge_a_claim_overtaken,
    );
    swept.holds();
}

#[test]
fn a_completed_creation_defines_where_its_event_put_consumes_the_stored_pending_completion() {
    use tod_core::ports::record_store::Versioned;
    use tod_core::records::{CompartmentId, ContentHash, EventKind, ScopeId, Serves};

    use crate::faults::FencedVerb;
    let at = super::super::STORE_START;
    let scope = ScopeId::mint(at, 1).expect("an id");
    let compartment = CompartmentId::of(scope);
    let task = TaskId::mint(at, 2).expect("an id");
    let lease = Lease::new(task, FencingToken::new(3).expect("a token"), at);
    let leased = Record::Task(Task::new(task, Serves::Goal, scope, compartment, at));
    let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
    let mut wait = Wait::new(
        correlation(),
        task,
        trigger,
        at,
        rule,
        scope,
        compartment,
        at,
    );
    wait.state = WaitState::Completed;
    let delivery = DeliveryId::new(source(0), DeliveryKey::new("c0").expect("a valid key"));
    let kind = EventKind::new("reply").expect("a valid label");
    let (id, hash) = (EventId::mint(at, 4).expect("an id"), ContentHash::of(b"c0"));
    let mut pending = Event::new(id, delivery, kind, hash, scope, compartment, at);
    pending.correlation_id = Some(correlation());
    let mut consumed = pending.clone();
    (consumed.status, consumed.task) = (EventStatus::Handled, Some(task));
    let defines = |stored: Option<(&Event, u64)>, put: &Event, expect: Expect| {
        let transaction = Transaction::new()
            .fence(task, lease.token)
            .put(Record::Wait(wait.clone()), Expect::Absent)
            .put(Record::Event(put.clone()), expect);
        let held = |key: &Key| {
            if *key == Key::Task(task) {
                return Some(Versioned::new(leased.clone(), 1));
            }
            let (event, version) = stored.filter(|(event, _)| *key == Key::Event(event.id))?;
            Some(Versioned::new(Record::Event(event.clone()), version))
        };
        let verb = Verb::RegisterWait(correlation());
        witness::defines(&verb, &lease, &Call::commit(&transaction), &held, false)
    };
    let with = |event: &Event, change: &dyn Fn(&mut Event)| {
        let mut event = event.clone();
        change(&mut event);
        event
    };
    let (other, elsewhere) = (Some(other_task()), Some(fresh_correlation()));
    let stored = |change: &dyn Fn(&mut Event)| Some(with(&pending, change));
    let put = |change: &dyn Fn(&mut Event)| with(&consumed, change);
    let kept = || consumed.clone();
    let forms = [
        (
            "the pending completion, unbound",
            stored(&|_| {}),
            kept(),
            true,
        ),
        (
            "the pending completion, bound to the lease's task",
            stored(&|event| event.task = Some(task)),
            kept(),
            true,
        ),
        ("an event the store does not hold", None, kept(), false),
        (
            "a stored event that is Handled",
            stored(&|event| event.status = EventStatus::Handled),
            kept(),
            false,
        ),
        (
            "a stored event with no correlation id",
            stored(&|event| event.correlation_id = None),
            kept(),
            false,
        ),
        (
            "a stored event of another wait",
            stored(&|event| event.correlation_id = elsewhere),
            kept(),
            false,
        ),
        (
            "a stored event bound to another task",
            stored(&|event| event.task = other),
            kept(),
            false,
        ),
        (
            "a put under another wait's correlation id",
            stored(&|_| {}),
            put(&|event| event.correlation_id = elsewhere),
            false,
        ),
        (
            "a put bound to another task",
            stored(&|_| {}),
            put(&|event| event.task = other),
            false,
        ),
    ];
    let mut failures = Vec::new();
    let mut judge = |name: &str, answer: Option<FencedVerb>, defining: bool| {
        if answer != defining.then_some(FencedVerb::RegisterWait) {
            failures.push(format!("{name}: {answer:?}"));
        }
    };
    for (name, stored, put, defining) in &forms {
        let held = stored.as_ref().map(|event| (event, 7));
        let expect = held.map_or(Expect::Absent, |(_, version)| Expect::Version(version));
        judge(name, defines(held, put, expect), *defining);
    }
    let held = Some((&pending, 8));
    let stale = defines(held, &consumed, Expect::Version(7));
    judge(
        "a stored event above the put's expected version",
        stale,
        false,
    );
    let absent = defines(held, &consumed, Expect::Absent);
    judge(
        "a stored event under a put that expects none",
        absent,
        false,
    );
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Each form creates the marked wait under the lease's fence.
#[test]
fn a_defining_put_defines_where_the_store_holds_every_other_guard_of_its_commit() {
    use tod_core::ports::record_store::Versioned;
    use tod_core::records::{CompartmentId, ScopeId, Serves};

    use crate::faults::FencedVerb;
    let at = super::super::STORE_START;
    let scope = ScopeId::mint(at, 1).expect("an id");
    let compartment = CompartmentId::of(scope);
    let token = |held: u64| FencingToken::new(held).expect("a token");
    let row = |id: TaskId, held: u64| {
        let mut task = Task::new(id, Serves::Goal, scope, compartment, at);
        task.fencing_token = token(held);
        task
    };
    let (own, other) = (TaskId::mint(at, 2).expect("an id"), other_task());
    let unheld = TaskId::mint(at, 9).expect("an id");
    let lease = Lease::new(own, token(3), at);
    let tasks = [(row(own, 3), 7), (row(other, 5), 4)];
    let held = |key: &Key| {
        let mut rows = tasks.iter();
        let (task, version) = rows.find(|(task, _)| *key == Key::Task(task.id))?;
        Some(Versioned::new(Record::Task(task.clone()), *version))
    };
    let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
    let wait = Wait::new(
        correlation(),
        own,
        trigger,
        at,
        rule,
        scope,
        compartment,
        at,
    );
    type Guard<'a> = &'a dyn Fn(Transaction) -> Transaction;
    let defines = |guard: Guard<'_>| {
        let transaction = guard(Transaction::new().fence(own, lease.token))
            .put(Record::Wait(wait.clone()), Expect::Absent);
        let verb = Verb::RegisterWait(correlation());
        witness::defines(&verb, &lease, &Call::commit(&transaction), &held, false)
    };
    let leased = |expect| move |guards: Transaction| guards.check(Key::Task(own), expect);
    let fence = |task, held| move |guards: Transaction| guards.fence(task, token(held));
    let forms: [(&str, Guard<'_>, bool); 10] = [
        ("the lease's fence alone", &|guards| guards, true),
        (
            "a check of the leased task at its stored version",
            &leased(Expect::Version(7)),
            true,
        ),
        (
            "a fence of another task under its stored token",
            &fence(other, 5),
            true,
        ),
        (
            "a check of the leased task above its stored version",
            &leased(Expect::Version(8)),
            false,
        ),
        (
            "a check of the leased task as absent",
            &leased(Expect::Absent),
            false,
        ),
        (
            "a check of a key the store does not hold at a version",
            &|guards| guards.check(Key::Task(unheld), Expect::Version(1)),
            false,
        ),
        (
            "a failing check behind one that holds",
            &|guards| leased(Expect::Version(8))(leased(Expect::Version(7))(guards)),
            false,
        ),
        (
            "a fence of another task under a token it does not hold",
            &fence(other, 6),
            false,
        ),
        (
            "a fence of a task the store does not hold",
            &fence(unheld, 5),
            false,
        ),
        (
            "a second fence of the leased task under another token",
            &fence(own, 4),
            false,
        ),
    ];
    let mut failures = Vec::new();
    for (name, guard, defining) in forms {
        let answer = defines(guard);
        if answer != defining.then_some(FencedVerb::RegisterWait) {
            failures.push(format!("{name}: {answer:?}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn a_stored_record_outside_the_compartment_of_the_lease_s_task_defines_nothing() {
    use tod_core::ports::record_store::Versioned;
    use tod_core::records::{CompartmentId, ContentHash, EventKind, Operation, ScopeId, Serves};

    use crate::faults::FencedVerb;
    let at = super::super::STORE_START;
    let scope = ScopeId::mint(at, 1).expect("an id");
    let elsewhere = ScopeId::mint(at, 6).expect("an id");
    let (home, away) = (CompartmentId::of(scope), CompartmentId::of(elsewhere));
    let task = TaskId::mint(at, 2).expect("an id");
    let lease = Lease::new(task, FencingToken::new(3).expect("a token"), at);
    let leased = |held: CompartmentId| Record::Task(Task::new(task, Serves::Goal, scope, held, at));
    let wait = |state: WaitState, proposed: CompartmentId| {
        let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
        let mut wait = Wait::new(correlation(), task, trigger, at, rule, scope, proposed, at);
        wait.state = state;
        Record::Wait(wait)
    };
    let completion = |compartment: CompartmentId| {
        let delivery = DeliveryId::new(source(0), DeliveryKey::new("c0").expect("a valid key"));
        let kind = EventKind::new("reply").expect("a valid label");
        let (id, hash) = (EventId::mint(at, 4).expect("an id"), ContentHash::of(b"c0"));
        let mut pending = Event::new(id, delivery, kind, hash, scope, compartment, at);
        pending.correlation_id = Some(correlation());
        pending
    };
    let consumed = |proposed: CompartmentId| {
        let mut consumed = completion(proposed);
        (consumed.status, consumed.task) = (EventStatus::Handled, Some(task));
        Record::Event(consumed)
    };
    let kind = EffectKind::new("send").expect("a label");
    let id = OperationId::derive(home, task, Serves::Goal, &kind, &to(0));
    let intent = |compartment: CompartmentId| {
        let hash = ContentHash::of(b"x");
        Operation::new(id, task, hash, to(0), scope, compartment, at)
    };
    let sent = |proposed: CompartmentId| {
        let mut sent = intent(proposed);
        sent.state = OperationState::Dispatched;
        Record::Operation(sent)
    };
    let fenced = || Transaction::new().fence(task, lease.token);
    let (stored, absent) = (Expect::Version(7), Expect::Absent);
    let registers = |proposed: CompartmentId| {
        let created = wait(WaitState::Completed, proposed);
        fenced()
            .put(created, absent)
            .put(consumed(proposed), stored)
    };
    let requests = |proposed| fenced().put(Record::Operation(intent(proposed)), stored);
    let sends = |proposed| fenced().put(sent(proposed), stored);
    let opens = |proposed| fenced().put(wait(WaitState::Open, proposed), absent);
    let fresh = |proposed| fenced().put(Record::Operation(intent(proposed)), absent);
    let defines = |verb: &Verb, proposal: &Transaction, rows: &[Record]| {
        let held = |key: &Key| {
            let row = rows.iter().find(|row| row.key() == *key)?;
            Some(Versioned::new(row.clone(), 7))
        };
        witness::defines(verb, &lease, &Call::commit(proposal), &held, false)
    };
    let pending = |compartment| Record::Event(completion(compartment));
    let intended = |compartment| Record::Operation(intent(compartment));
    let (register, request) = (
        Verb::RegisterWait(correlation()),
        Verb::RequestEffect(to(0)),
    );
    let dispatch = Verb::Dispatch(id);
    type Proposal<'a> = &'a dyn Fn(CompartmentId) -> Transaction;
    type Held<'a> = &'a dyn Fn(CompartmentId) -> Record;
    type Form = (&'static str, Vec<Record>, Transaction, Option<FencedVerb>);
    let proposals: [(&str, &Verb, Proposal<'_>, Held<'_>, FencedVerb); 3] = [
        (
            "register_wait",
            &register,
            &registers,
            &pending,
            FencedVerb::RegisterWait,
        ),
        (
            "request_effect",
            &request,
            &requests,
            &intended,
            FencedVerb::RequestEffect,
        ),
        (
            "dispatch",
            &dispatch,
            &sends,
            &intended,
            FencedVerb::Dispatch,
        ),
    ];
    let creations: [(&str, &Verb, Proposal<'_>, FencedVerb); 2] = [
        (
            "an Open creation",
            &register,
            &opens,
            FencedVerb::RegisterWait,
        ),
        (
            "a fresh intent",
            &request,
            &fresh,
            FencedVerb::RequestEffect,
        ),
    ];
    let mut failures = Vec::new();
    let mut judge = |name: &str, verb: &Verb, forms: Vec<Form>| {
        for (form, rows, proposal, defining) in forms {
            let answer = defines(verb, &proposal, &rows);
            if answer != defining {
                failures.push(format!("{name}, {form}: {answer:?}"));
            }
        }
    };
    for (name, verb, proposal, held, fenced) in proposals {
        let forms = vec![
            (
                "the stored record in the task's compartment",
                vec![leased(home), held(home)],
                proposal(home),
                Some(fenced),
            ),
            (
                "the stored record in another compartment",
                vec![leased(home), held(away)],
                proposal(home),
                None,
            ),
            (
                "no row of the lease's task",
                vec![held(home)],
                proposal(home),
                None,
            ),
            (
                "the task's row alone in another compartment",
                vec![leased(away), held(home)],
                proposal(home),
                None,
            ),
            (
                "the task's row, the stored record and the proposal in one compartment, which the task's \
                 scope does not bound",
                vec![leased(away), held(away)],
                proposal(away),
                Some(fenced),
            ),
        ];
        judge(name, verb, forms);
    }
    for (name, verb, proposal, fenced) in creations {
        let forms = vec![
            (
                "the row of the lease's task alone",
                vec![leased(home)],
                proposal(home),
                Some(fenced),
            ),
            ("an empty store", Vec::new(), proposal(home), None),
            (
                "the task's row alone in another compartment",
                vec![leased(away)],
                proposal(home),
                None,
            ),
            (
                "the task's row and the proposal in one compartment, which the task's scope does not bound",
                vec![leased(away)],
                proposal(away),
                Some(fenced),
            ),
        ];
        judge(name, verb, forms);
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn a_proposed_record_outside_the_compartment_of_the_lease_s_task_defines_nothing() {
    use tod_core::ports::record_store::Versioned;
    use tod_core::records::{CompartmentId, ContentHash, EventKind, Operation, ScopeId, Serves};

    use crate::faults::FencedVerb;
    let at = super::super::STORE_START;
    let scope = ScopeId::mint(at, 1).expect("an id");
    let elsewhere = ScopeId::mint(at, 6).expect("an id");
    let (home, away) = (CompartmentId::of(scope), CompartmentId::of(elsewhere));
    let task = TaskId::mint(at, 2).expect("an id");
    let lease = Lease::new(task, FencingToken::new(3).expect("a token"), at);
    let leased = Record::Task(Task::new(task, Serves::Goal, scope, home, at));
    let wait = |id: CorrelationId, state: WaitState, compartment: CompartmentId| {
        let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
        let mut wait = Wait::new(id, task, trigger, at, rule, scope, compartment, at);
        wait.state = state;
        Record::Wait(wait)
    };
    let completion = |compartment: CompartmentId| {
        let delivery = DeliveryId::new(source(0), DeliveryKey::new("c0").expect("a valid key"));
        let kind = EventKind::new("reply").expect("a valid label");
        let (id, hash) = (EventId::mint(at, 4).expect("an id"), ContentHash::of(b"c0"));
        let mut pending = Event::new(id, delivery, kind, hash, scope, compartment, at);
        pending.correlation_id = Some(correlation());
        pending
    };
    let handled = |compartment: CompartmentId| {
        let mut consumed = completion(compartment);
        (consumed.status, consumed.task) = (EventStatus::Handled, Some(task));
        Record::Event(consumed)
    };
    let kind = EffectKind::new("send").expect("a label");
    let id = OperationId::derive(home, task, Serves::Goal, &kind, &to(0));
    let operation = |state: OperationState, compartment: CompartmentId| {
        let hash = ContentHash::of(b"x");
        let mut held = Operation::new(id, task, hash, to(0), scope, compartment, at);
        held.state = state;
        Record::Operation(held)
    };
    let fenced = || Transaction::new().fence(task, lease.token);
    let (stored, absent) = (Expect::Version(7), Expect::Absent);
    let opens = |put| fenced().put(wait(correlation(), WaitState::Open, put), absent);
    let completes = |put, beside| {
        let created = wait(correlation(), WaitState::Completed, put);
        fenced().put(created, absent).put(handled(beside), stored)
    };
    let intends = |put, expect| fenced().put(operation(OperationState::Intended, put), expect);
    let sends = |put| fenced().put(operation(OperationState::Dispatched, put), stored);
    let other_wait = wait(fresh_correlation(), WaitState::Open, away);
    let beside_another = opens(home).put(other_wait, absent);
    let pending = Record::Event(completion(home));
    let intended = operation(OperationState::Intended, home);
    let (register, request) = (
        Verb::RegisterWait(correlation()),
        Verb::RequestEffect(to(0)),
    );
    let dispatch = Verb::Dispatch(id);
    let defines = |verb: &Verb, proposal: &Transaction, beside: Option<&Record>| {
        let held = |key: &Key| {
            let mut rows = [Some(&leased), beside].into_iter().flatten();
            let row = rows.find(|row| row.key() == *key)?;
            Some(Versioned::new(row.clone(), 7))
        };
        witness::defines(verb, &lease, &Call::commit(proposal), &held, false)
    };
    let forms = [
        (
            "an Open creation",
            &register,
            None,
            opens(home),
            vec![("the wait", opens(away))],
            FencedVerb::RegisterWait,
        ),
        (
            "an Open creation beside another wait proposed in another compartment",
            &register,
            None,
            beside_another,
            Vec::new(),
            FencedVerb::RegisterWait,
        ),
        (
            "a Completed creation",
            &register,
            Some(&pending),
            completes(home, home),
            vec![
                ("the wait", completes(away, home)),
                ("the event", completes(home, away)),
            ],
            FencedVerb::RegisterWait,
        ),
        (
            "a fresh intent",
            &request,
            None,
            intends(home, absent),
            vec![("the operation", intends(away, absent))],
            FencedVerb::RequestEffect,
        ),
        (
            "a replaced intent",
            &request,
            Some(&intended),
            intends(home, stored),
            vec![("the operation", intends(away, stored))],
            FencedVerb::RequestEffect,
        ),
        (
            "a dispatch",
            &dispatch,
            Some(&intended),
            sends(home),
            vec![("the operation", sends(away))],
            FencedVerb::Dispatch,
        ),
    ];
    let mut failures = Vec::new();
    for (name, verb, beside, control, moved, fenced) in forms {
        let answer = defines(verb, &control, beside);
        if answer != Some(fenced) {
            failures.push(format!(
                "{name}, each defining record proposed in the task's compartment: {answer:?}"
            ));
        }
        for (record, proposal) in moved {
            let answer = defines(verb, &proposal, beside);
            if answer.is_some() {
                failures.push(format!(
                    "{name}, {record} proposed in another compartment: {answer:?}"
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn a_put_of_a_stored_operation_at_another_destination_defines_nothing() {
    use tod_core::ports::record_store::Versioned;
    use tod_core::records::{CompartmentId, ContentHash, Operation, ScopeId, Serves};

    use crate::faults::FencedVerb;
    let at = super::super::STORE_START;
    let scope = ScopeId::mint(at, 1).expect("an id");
    let home = CompartmentId::of(scope);
    let task = TaskId::mint(at, 2).expect("an id");
    let lease = Lease::new(task, FencingToken::new(3).expect("a token"), at);
    let leased = Record::Task(Task::new(task, Serves::Goal, scope, home, at));
    let kind = EffectKind::new("send").expect("a label");
    let id = OperationId::derive(home, task, Serves::Goal, &kind, &to(0));
    let operation = |owner: TaskId, state: OperationState, ordinal: usize| {
        let hash = ContentHash::of(b"x");
        let mut held = Operation::new(id, owner, hash, to(ordinal), scope, home, at);
        held.state = state;
        Record::Operation(held)
    };
    let (stored, absent) = (Expect::Version(7), Expect::Absent);
    let proposes = |state: OperationState, ordinal: usize, expect: Expect| {
        let fenced = Transaction::new().fence(task, lease.token);
        fenced.put(operation(task, state, ordinal), expect)
    };
    let (intended, dispatched) = (OperationState::Intended, OperationState::Dispatched);
    let held = operation(task, intended, 0);
    let request = |ordinal: usize| Verb::RequestEffect(to(ordinal));
    let dispatch = Verb::Dispatch(id);
    let defines = |verb: &Verb, proposal: &Transaction, beside: Option<&Record>| {
        let rows = |key: &Key| {
            let mut rows = [Some(&leased), beside].into_iter().flatten();
            let row = rows.find(|row| row.key() == *key)?;
            Some(Versioned::new(row.clone(), 7))
        };
        witness::defines(verb, &lease, &Call::commit(proposal), &rows, false)
    };
    let forms = [
        (
            "a fresh intent, which rests on no stored operation",
            request(1),
            None,
            proposes(intended, 1, absent),
            Some(FencedVerb::RequestEffect),
        ),
        (
            "a replaced intent at its stored destination",
            request(0),
            Some(&held),
            proposes(intended, 0, stored),
            Some(FencedVerb::RequestEffect),
        ),
        (
            "a replaced intent proposed at the marked destination, stored at another",
            request(1),
            Some(&held),
            proposes(intended, 1, stored),
            None,
        ),
        (
            "a send at its stored destination",
            dispatch.clone(),
            Some(&held),
            proposes(dispatched, 0, stored),
            Some(FencedVerb::Dispatch),
        ),
        (
            "a send proposed at another destination than the stored one",
            dispatch,
            Some(&held),
            proposes(dispatched, 1, stored),
            None,
        ),
    ];
    let mut failures = Vec::new();
    for (name, verb, beside, proposal, expected) in forms {
        let answer = defines(&verb, &proposal, beside);
        if answer != expected {
            failures.push(format!("{name}: {answer:?}, expected {expected:?}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn a_put_over_a_stored_intent_defines_only_where_its_owner_passes_i2_a() {
    use tod_core::ports::record_store::Versioned;
    use tod_core::records::{CompartmentId, ContentHash, Operation, ScopeId, Serves, SubjectId};

    use crate::faults::FencedVerb;
    let at = super::super::STORE_START;
    let scope = ScopeId::mint(at, 1).expect("an id");
    let elsewhere = ScopeId::mint(at, 6).expect("an id");
    let (home, away) = (CompartmentId::of(scope), CompartmentId::of(elsewhere));
    let (task, first) = (TaskId::mint(at, 2).expect("an id"), other_task());
    let subject = |draw: u128| Serves::Finding(SubjectId::mint(at, draw).expect("an id"));
    let (finding, another) = (subject(8), subject(9));
    let lease = Lease::new(task, FencingToken::new(3).expect("a token"), at);
    let row = |id: TaskId, serves: Serves, compartment: CompartmentId| {
        Record::Task(Task::new(id, serves, scope, compartment, at))
    };
    let kind = EffectKind::new("send").expect("a label");
    let id = OperationId::derive(home, task, finding, &kind, &to(0));
    let of_the_first = OperationId::derive(home, first, finding, &kind, &to(0));
    assert_eq!(id, of_the_first, "two tasks of one finding derive one id");
    let operation = |owner: TaskId, state: OperationState| {
        let hash = ContentHash::of(b"x");
        let mut held = Operation::new(id, owner, hash, to(0), scope, home, at);
        held.state = state;
        Record::Operation(held)
    };
    let (intended, dispatched) = (OperationState::Intended, OperationState::Dispatched);
    let (stored, absent) = (Expect::Version(7), Expect::Absent);
    let fenced = || Transaction::new().fence(task, lease.token);
    let intends = || fenced().put(operation(task, intended), stored);
    let sends = || fenced().put(operation(task, dispatched), stored);
    let opens = || {
        let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
        let wait = Wait::new(correlation(), task, trigger, at, rule, scope, home, at);
        fenced().put(Record::Wait(wait), absent)
    };
    let leased = row(task, finding, home);
    let owner = |serves: Serves, compartment: CompartmentId| row(first, serves, compartment);
    let (of_the_owner, of_the_task) = (operation(first, intended), operation(task, intended));
    let handed_over = |own: &Record, owner: Option<Record>| {
        let rows = [Some(own.clone()), owner, Some(of_the_owner.clone())];
        rows.into_iter().flatten().collect::<Vec<Record>>()
    };
    let kept = || vec![leased.clone(), of_the_task.clone()];
    let with_row = |proposal: Transaction, serves: Serves, compartment: CompartmentId| {
        proposal.put(row(task, serves, compartment), stored)
    };
    let request = Verb::RequestEffect(to(0));
    let (dispatch, register) = (Verb::Dispatch(id), Verb::RegisterWait(correlation()));
    let defines = |verb: &Verb, proposal: &Transaction, rows: &[Record]| {
        let held = |key: &Key| {
            let row = rows.iter().find(|row| row.key() == *key)?;
            Some(Versioned::new(row.clone(), 7))
        };
        witness::defines(verb, &lease, &Call::commit(proposal), &held, false)
    };
    let forms = [
        (
            "a hand-over between two tasks of one finding",
            &request,
            handed_over(&leased, Some(owner(finding, home))),
            intends(),
            Some(FencedVerb::RequestEffect),
        ),
        (
            "a hand-over from an owner that serves Goal",
            &request,
            handed_over(&leased, Some(owner(Serves::Goal, home))),
            intends(),
            None,
        ),
        (
            "a hand-over between two tasks that each serve Goal",
            &request,
            handed_over(
                &row(task, Serves::Goal, home),
                Some(owner(Serves::Goal, home)),
            ),
            intends(),
            None,
        ),
        (
            "a hand-over from an owner that serves another finding",
            &request,
            handed_over(&leased, Some(owner(another, home))),
            intends(),
            None,
        ),
        (
            "a hand-over from an owner with no stored row",
            &request,
            handed_over(&leased, None),
            intends(),
            None,
        ),
        (
            "a hand-over from an owner in another compartment",
            &request,
            handed_over(&leased, Some(owner(finding, away))),
            intends(),
            None,
        ),
        (
            "a hand-over whose commit puts the resulting owner's row as stored",
            &request,
            handed_over(&leased, Some(owner(finding, home))),
            with_row(intends(), finding, home),
            Some(FencedVerb::RequestEffect),
        ),
        (
            "a hand-over whose commit puts the resulting owner's row with another serves",
            &request,
            handed_over(&leased, Some(owner(finding, home))),
            with_row(intends(), another, home),
            None,
        ),
        (
            "a hand-over whose commit puts the resulting owner's row in another compartment",
            &request,
            handed_over(&leased, Some(owner(finding, home))),
            with_row(intends(), finding, away),
            None,
        ),
        (
            "a replaced intent of the lease's task whose commit puts the task's row as stored",
            &request,
            kept(),
            with_row(intends(), finding, home),
            Some(FencedVerb::RequestEffect),
        ),
        (
            "a replaced intent of the lease's task whose commit puts another task's row as stored",
            &request,
            [kept(), vec![owner(Serves::Goal, home)]].concat(),
            intends().put(owner(Serves::Goal, home), stored),
            Some(FencedVerb::RequestEffect),
        ),
        (
            "a replaced intent of the lease's task whose commit puts the task's row with another serves",
            &request,
            kept(),
            with_row(intends(), Serves::Goal, home),
            None,
        ),
        (
            "a replaced intent of the lease's task whose commit puts the task's row in another compartment",
            &request,
            kept(),
            with_row(intends(), finding, away),
            None,
        ),
        (
            "a send whose commit puts the lease's task row as stored",
            &dispatch,
            kept(),
            with_row(sends(), finding, home),
            Some(FencedVerb::Dispatch),
        ),
        (
            "a send whose commit puts the lease's task row with another serves",
            &dispatch,
            kept(),
            with_row(sends(), Serves::Goal, home),
            None,
        ),
        (
            "an Open creation whose commit puts the lease's task row as stored",
            &register,
            kept(),
            with_row(opens(), finding, home),
            Some(FencedVerb::RegisterWait),
        ),
        (
            "an Open creation whose commit puts the lease's task row with another serves",
            &register,
            kept(),
            with_row(opens(), Serves::Goal, home),
            None,
        ),
    ];
    let mut failures = Vec::new();
    for (name, verb, rows, proposal, expected) in forms {
        let answer = defines(verb, &proposal, &rows);
        if answer != expected {
            failures.push(format!("{name}: {answer:?}, expected {expected:?}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn an_open_creation_beside_its_handled_event_or_over_a_pending_completion_defines_nothing() {
    use tod_core::ports::record_store::Versioned;
    use tod_core::records::{CompartmentId, ContentHash, EventKind, ScopeId, Serves};

    use crate::faults::FencedVerb;
    let at = super::super::STORE_START;
    let scope = ScopeId::mint(at, 1).expect("an id");
    let elsewhere = ScopeId::mint(at, 6).expect("an id");
    let (home, away) = (CompartmentId::of(scope), CompartmentId::of(elsewhere));
    let task = TaskId::mint(at, 2).expect("an id");
    let lease = Lease::new(task, FencingToken::new(3).expect("a token"), at);
    let leased = Record::Task(Task::new(task, Serves::Goal, scope, home, at));
    let wait = |state: WaitState| {
        let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
        let mut wait = Wait::new(correlation(), task, trigger, at, rule, scope, home, at);
        wait.state = state;
        Record::Wait(wait)
    };
    let event = |of: CorrelationId, status: EventStatus, bound: Option<TaskId>, compartment| {
        let delivery = DeliveryId::new(source(0), DeliveryKey::new("c0").expect("a valid key"));
        let kind = EventKind::new("reply").expect("a valid label");
        let (id, hash) = (EventId::mint(at, 4).expect("an id"), ContentHash::of(b"c0"));
        let mut held = Event::new(id, delivery, kind, hash, scope, compartment, at);
        (held.correlation_id, held.status, held.task) = (Some(of), status, bound);
        Record::Event(held)
    };
    let handled = |of, bound, compartment| event(of, EventStatus::Handled, bound, compartment);
    let fenced = || Transaction::new().fence(task, lease.token);
    let (stored, absent) = (Expect::Version(7), Expect::Absent);
    let opens = || fenced().put(wait(WaitState::Open), absent);
    let beside = |put: Record| opens().put(put, absent);
    let completes = fenced()
        .put(wait(WaitState::Completed), absent)
        .put(handled(correlation(), Some(task), home), stored);
    let pending = event(correlation(), EventStatus::Pending, None, home);
    let register = Verb::RegisterWait(correlation());
    let defines = |proposal: &Transaction, held: Option<&Record>, completion_pending: bool| {
        let rows = |key: &Key| {
            let mut rows = [Some(&leased), held].into_iter().flatten();
            let row = rows.find(|row| row.key() == *key)?;
            Some(Versioned::new(row.clone(), 7))
        };
        let call = Call::commit(proposal);
        witness::defines(&register, &lease, &call, &rows, completion_pending)
    };
    let defining = Some(FencedVerb::RegisterWait);
    let forms = [
        ("an Open creation alone", opens(), None, false, defining),
        (
            "an Open creation beside a Handled event of the marked correlation",
            beside(handled(correlation(), Some(task), home)),
            None,
            false,
            None,
        ),
        (
            "an Open creation beside such an event in another compartment",
            beside(handled(correlation(), Some(task), away)),
            None,
            false,
            None,
        ),
        (
            "an Open creation beside such an event with no task",
            beside(handled(correlation(), None, home)),
            None,
            false,
            None,
        ),
        (
            "an Open creation beside a Handled event of another correlation",
            beside(handled(fresh_correlation(), Some(task), home)),
            None,
            false,
            defining,
        ),
        (
            "an Open creation over a completion pending at the start mark",
            opens(),
            Some(&pending),
            true,
            None,
        ),
        (
            "an Open creation whose completion the store holds behind the start mark alone",
            opens(),
            Some(&pending),
            false,
            defining,
        ),
        (
            "a Completed creation that consumes the completion pending at the start mark",
            completes.clone(),
            Some(&pending),
            true,
            defining,
        ),
        (
            "a Completed creation that consumes a completion stored behind the start mark",
            completes,
            Some(&pending),
            false,
            defining,
        ),
    ];
    let mut failures = Vec::new();
    for (name, proposal, held, completion_pending, expected) in forms {
        let answer = defines(&proposal, held, completion_pending);
        if answer != expected {
            failures.push(format!("{name}: {answer:?}, expected {expected:?}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn a_pending_completion_is_read_as_the_registration_rule_matches_it() {
    use tod_core::ports::record_store::TRANSACTION_BOUND;
    use tod_core::records::{CompartmentId, ContentHash, EventKind, ScopeId, Serves};

    let at = super::super::STORE_START;
    let scope = ScopeId::mint(at, 1).expect("an id");
    let elsewhere = ScopeId::mint(at, 6).expect("an id");
    let (home, away) = (CompartmentId::of(scope), CompartmentId::of(elsewhere));
    let task = TaskId::mint(at, 2).expect("an id");
    let lease = Lease::new(task, FencingToken::new(3).expect("a token"), at);
    let leased = Record::Task(Task::new(task, Serves::Goal, scope, home, at));
    let event = |draw: u128, bound: Option<TaskId>, compartment: CompartmentId| {
        let key = DeliveryKey::new(&format!("c{draw}")).expect("a valid key");
        let delivery = DeliveryId::new(source(0), key);
        let kind = EventKind::new("reply").expect("a valid label");
        let (id, hash) = (
            EventId::mint(at, draw).expect("an id"),
            ContentHash::of(b"c0"),
        );
        let mut held = Event::new(id, delivery, kind, hash, scope, compartment, at);
        (held.correlation_id, held.task) = (Some(correlation()), bound);
        Record::Event(held)
    };
    let completion = |bound, compartment| event(4, bound, compartment);
    let crowd = |count: u128, matching: bool| {
        let unmatched = (0..count).map(|n| match n % 2 {
            0 => event(100 + n, Some(other_task()), home),
            _ => event(100 + n, None, away),
        });
        let last = matching.then(|| event(100 + count, None, home));
        let events: Vec<Record> = unmatched.chain(last).collect();
        let ordered = events.windows(2).all(|pair| pair[0].key() < pair[1].key());
        assert!(
            ordered,
            "the events stand in key order, the matching one last"
        );
        [vec![leased.clone()], events].concat()
    };
    let stored_wait = {
        let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
        Record::Wait(Wait::new(
            correlation(),
            task,
            trigger,
            at,
            rule,
            scope,
            home,
            at,
        ))
    };
    let forms = [
        (
            "an unbound completion in the task's compartment",
            vec![leased.clone(), completion(None, home)],
            true,
        ),
        (
            "a completion bound to the lease's task",
            vec![leased.clone(), completion(Some(task), home)],
            true,
        ),
        (
            "a completion bound to another task",
            vec![leased.clone(), completion(Some(other_task()), home)],
            false,
        ),
        (
            "a completion in another compartment",
            vec![leased.clone(), completion(None, away)],
            false,
        ),
        (
            "a completion in another compartment with no row of the task",
            vec![completion(None, away)],
            true,
        ),
        (
            "a completion beside the stored wait",
            vec![leased.clone(), completion(None, home), stored_wait],
            false,
        ),
        ("no completion", vec![leased.clone()], false),
        (
            "65 pending events of the correlation that match no registration of the lease's task, \
             with keys below one that matches",
            crowd(65, true),
            true,
        ),
        ("the same 65 events alone", crowd(65, false), false),
        (
            "128 such events, two full pages, with keys below one that matches",
            crowd(128, true),
            true,
        ),
        ("the same 128 events alone", crowd(128, false), false),
    ];
    let mut failures = Vec::new();
    for (name, records, expected) in forms {
        let world = crate::world::World::new(1, at, fixture());
        for batch in records.chunks(TRANSACTION_BOUND) {
            let puts = batch.iter().cloned();
            let setup = puts.fold(Transaction::new(), |t, r| t.put(r, Expect::Absent));
            world
                .host()
                .record_store()
                .commit(setup)
                .expect("the store takes the records");
        }
        let answer = witness::pending_completion(&world, correlation(), &lease);
        if answer != expected {
            failures.push(format!("{name}: {answer}, expected {expected}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
