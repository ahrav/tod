//! Each row tests whether a witness tells a forged or preliminary commit from the kernel's own commit, with the
//! oracle on and off. After the forged commit the episode is unfired, or the row's watch or entry is unarmed,
//! and the row's counter is zero. The kernel's own commit then fires the episode and counts once. If the forged
//! commit replaces the kernel's commit, a separate run checks the kernel's commit.

use std::sync::atomic::{AtomicBool, AtomicU32};

use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
use tod_core::records::{
    DeliveryId, DeliveryKey, EffectKind, Event, EventStatus, FencingToken, Key, OperationState,
    Task, TaskId, TaskState, Timestamp, Wait, WaitState,
};
use tod_core::verbs::{EffectRequest, LEASE_TERM_MS, Settlement};

use super::defining_commit::{
    event_of, fresh_correlation, registers_behind_a_rewrite, requests_behind_another_task_s_intent,
    sends_behind_a_commit,
};
use super::*;
use crate::faults::KIND_FIRED;
use crate::roles::step_verb;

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
        run: |oracle, _| stale_flight(oracle),
    },
];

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Nested {
    /// The stored holder stays, under a raised token and a live expiry.
    KeepsHolder,
    /// The claiming slot's worker holds the task in this state, under a raised token and a live expiry.
    Ends(TaskState),
    /// The claiming slot's worker holds the task `Running` under a raised token, with an expiry the store's
    /// clock has passed.
    Lapsed,
    /// Slot 0 commits under a token two above its lease's once its registration met the conflict on its task.
    OtherToken,
}

/// Slot 0 binds and claims the first event's task and registers its wait once, and slot 1 pumps, at a seed of
/// episode 2. With `forged`, a watch makes one commit: at the first read of slot 1's nested claim it puts the
/// task through slot 1's wrapped record store as the variant states, or for `OtherToken` it commits through
/// slot 0's wrapped record store behind the first refusal of slot 0's registration. `armed` reads the engine's
/// grant marker behind a forged put of the task, and the row 13 watch behind the commit of `OtherToken`. For
/// `KeepsHolder` and `Ends`, `behind` reads the counter once slot 0's registration has returned.
fn nested(oracle: Oracle, forged: Option<Nested>) -> Shown {
    let seed = seed_of(1, 2, 17);
    let (mut hooks, cell) = run_handle();
    let seen: Arc<Mutex<Shown>> = Arc::default();
    let (sink, handle) = (Arc::clone(&seen), Arc::clone(&cell));
    let made = AtomicBool::new(false);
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
        let engine: Arc<dyn crate::ports::Engine> = Arc::<super::super::Run>::clone(&run);
        let adapters = Arc::new(run.world.host().worker());
        let store = run.world.host().record_store();
        match (forged, claiming, lease) {
            (Some(Nested::OtherToken), _, Some(lease))
                if outer
                    && matches!(outcome, Outcome::Refused(_))
                    && !made.swap(true, Ordering::Relaxed) =>
            {
                let ports = crate::ports::slot_ports(SlotId(0), adapters, engine).0;
                let task = run.world.task(lease.task).expect("the task");
                let request = WaitRequest {
                    correlation_id: fresh_correlation(),
                    ..wait_of(&run)
                };
                let put = Transaction::new()
                    .fence(lease.task, later(lease.token, 2))
                    .put(
                        Record::Wait(new_wait(&run, &task, &request)),
                        Expect::Absent,
                    );
                let refused = ports.record_store.commit(put);
                assert_eq!(refused, Err(CommitError::Fenced(lease.task)));
                let mut shown = hold(&sink, "seen");
                shown.armed = run.core().stale.is_some();
                shown.behind = read(&run, witness::ROW_13_REGISTER_WAIT).1;
            }
            (Some(put), Some(task), _)
                if put != Nested::OtherToken
                    && call.method == Method::Get
                    && !made.swap(true, Ordering::Relaxed) =>
            {
                let row = store.get(&Key::Task(task)).expect("a read");
                let row = row.expect("the task");
                let Record::Task(mut held) = row.record().clone() else {
                    panic!("a task under the task's key");
                };
                let now = run.world.store_time().as_millis();
                held.fencing_token = later(held.fencing_token, 1);
                held.lease_expires_at = Some(Timestamp::from_millis(now + LEASE_TERM_MS));
                match put {
                    Nested::KeepsHolder | Nested::OtherToken => {}
                    Nested::Ends(state) => {
                        (held.state, held.lease_holder) = (state, run.core().workers[1]);
                    }
                    Nested::Lapsed => {
                        held.lease_holder = run.core().workers[1];
                        held.lease_expires_at = Some(Timestamp::from_millis(now - 1));
                    }
                }
                let put =
                    Transaction::new().put(Record::Task(held), Expect::Version(row.version()));
                let ports = crate::ports::slot_ports(slot, adapters, engine).0;
                ports.record_store.commit(put).expect("the put applies");
                let mut shown = hold(&sink, "seen");
                shown.armed = run.core().granted.is_some();
                shown.behind = read(&run, witness::ROW_13_REGISTER_WAIT).1;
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
        if matches!(forged, Some(Nested::KeepsHolder | Nested::Ends(_))) {
            hold(&later_read, "seen").behind = read(&run, witness::ROW_13_REGISTER_WAIT).1;
        }
        Some(taken(result.map(|_| ())))
    });
    let mut scenario = scenario(vec![vec![pump(), role], vec![pump()]], one_arrival());
    scenario.profile = Profile {
        drawn_crashes: false,
        ..profile(&[2])
    };
    let (report, _) = execute(scenario, CASE, seed, oracle, hooks);
    let shown = hold(&seen, "seen").clone();
    Shown {
        counted: report
            .witnesses
            .get(witness::ROW_13_REGISTER_WAIT)
            .copied()
            .unwrap_or(0),
        fired: fired(&report),
        ..shown
    }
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
}

impl WaitPut {
    /// The completion `c0` arrives in the run of each variant that proposes the wait `Completed`.
    fn completes(self) -> bool {
        !matches!(
            self,
            Self::OtherOwner | Self::Settled(_) | Self::Unexpected | Self::OtherToken
        )
    }
}

/// A put of the stored cursor of source 0 under `Expect::Absent`, which the store refuses with `Conflict`.
fn doomed(run: &super::super::Run, transaction: Transaction) -> Transaction {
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
        WaitPut::Settled(state) => wait.state = state,
        WaitPut::Unexpected => expect = Expect::Version(1),
        WaitPut::OtherToken => token = later(lease.token, 2),
        WaitPut::CompletedAlone
        | WaitPut::FreshEvent
        | WaitPut::BoundElsewhere
        | WaitPut::OwnEvent
        | WaitPut::OtherVersion => wait.state = WaitState::Completed,
    }
    assert_ne!(wait.task == lease.task, put == WaitPut::OtherOwner);
    let mut transaction = Transaction::new()
        .fence(lease.task, token)
        .put(Record::Wait(wait), expect);
    let mut beside = None;
    if let Some((mut event, expect)) = event_beside(run, lease, put) {
        event.status = EventStatus::Handled;
        event.correlation_id = Some(request.correlation_id);
        event.task = Some(lease.task);
        beside = Some(Key::Event(event.id));
        transaction = transaction.put(Record::Event(event), expect);
    }
    match put {
        WaitPut::Unexpected => {
            let key = Key::Wait(request.correlation_id);
            (transaction, CommitError::Conflict(key))
        }
        WaitPut::OtherToken => (transaction, CommitError::Fenced(lease.task)),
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
        let verb = Verb::RegisterWait(correlation());
        let result = ctx.call(verb, Some(&lease), |kernel| {
            if put == WaitPut::BoundElsewhere {
                bind_completion(&run, Some(other_task()));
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
/// its lease's, and then calls the kernel's `register_wait` under the marked lease.
fn stale_flight(oracle: Oracle) -> Shown {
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
            let (put, _) = wait_commit(&run, &lease, &request, WaitPut::OtherToken);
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
        match (slot, call.method, &call.keys) {
            (SlotId(0), Method::Get, _) => {
                read_by_slot_0.fetch_add(1, Ordering::Relaxed);
            }
            (SlotId(0), Method::Commit, _) if stack.len() == 1 => {
                let (fired, counted) = read(&run, witness::ROW_13_REQUEST_EFFECT);
                schedule.commits.push((outcome.clone(), fired, counted));
            }
            (SlotId(1), Method::Commit, Keys::Puts(puts)) if schedule.commits.is_empty() => {
                let stores = puts.iter().any(|key| matches!(key, Key::Operation(_)));
                schedule.nested |= stores && *outcome == Outcome::Done && stack.len() == 2;
            }
            _ => {}
        }
    }));
    let ready = Arc::new(AtomicBool::new(false));
    let leased = Arc::clone(&ready);
    let mut requested = false;
    let first = holder(move |ctx, _, lease| {
        if !ready.load(Ordering::Relaxed) || std::mem::replace(&mut requested, true) {
            return None;
        }
        let result = ctx.call(Verb::RequestEffect(to(0)), Some(&lease), |kernel| {
            kernel.request_effect(&lease, send_request())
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
const SHARED_OPERATION_SEED: u64 = 217;

fn shared_operation(oracle: Oracle) -> Shown {
    let seed = seed_of(1, 3, SHARED_OPERATION_SEED);
    let (report, schedule) = shared_operation_at(oracle, seed);
    passed(&report);
    assert!(
        schedule.nested,
        "slot 1's step stores the operation inside slot 0's request, ahead of slot 0's first commit"
    );
    let (_, armed, _) = schedule.commits.first().expect("slot 0's first commit");
    let counted = report.witnesses.get(witness::ROW_13_REQUEST_EFFECT);
    let counted = counted.copied().unwrap_or(0);
    let behind = schedule.commits.get(1).map_or(counted, |retry| retry.2);
    shown(
        &report,
        witness::ROW_13_REQUEST_EFFECT,
        Some((*armed, behind)),
    )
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
    for seed in [3, 42] {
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

#[test]
fn a_completed_creation_defines_where_its_event_put_consumes_the_stored_pending_completion() {
    use tod_core::ports::record_store::Versioned;
    use tod_core::records::{CompartmentId, ContentHash, EventKind, ScopeId};

    use crate::faults::FencedVerb;
    let at = super::super::STORE_START;
    let scope = ScopeId::mint(at, 1).expect("an id");
    let compartment = CompartmentId::of(scope);
    let task = TaskId::mint(at, 2).expect("an id");
    let lease = Lease::new(task, FencingToken::new(3).expect("a token"), at);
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
            let (event, version) = stored.filter(|(event, _)| *key == Key::Event(event.id))?;
            Some(Versioned::new(Record::Event(event.clone()), version))
        };
        let verb = Verb::RegisterWait(correlation());
        witness::defines(&verb, &lease, &Call::commit(&transaction), &held)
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
