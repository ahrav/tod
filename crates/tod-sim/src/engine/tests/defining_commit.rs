//! A verb's defining commit is the one that makes the verb's change to the record the verb names: the put that
//! proposes `Dispatched` for the operation of a `dispatch`, and the put that raises the token of a `claim`'s task
//! under the slot's worker.

use tod_core::ports::record_store::{Expect, Record, Transaction};
use tod_core::records::{
    EffectKind, FencingToken, Key, OperationId, OperationState, TaskId, TaskState, WaitState,
    WorkerId,
};
use tod_core::verbs::EffectRequest;

use super::*;
use crate::roles::step_verb;

/// `Commit` records the calling slot, outcome, stack, and put keys of one answered commit.
type Commit = (SlotId, Outcome, Vec<SlotId>, Vec<Key>);
type Commits = Arc<Mutex<Vec<Commit>>>;

/// The watch records each commit answered while `of` matches slot 0's marked verb.
fn commits_during(
    cell: &Arc<Mutex<std::sync::Weak<super::super::Run>>>,
    of: fn(&Verb) -> bool,
) -> (super::super::TestWatch, Commits) {
    let commits = Arc::new(Mutex::new(Vec::new()));
    let (sink, handle) = (Arc::clone(&commits), Arc::clone(cell));
    let watch: super::super::TestWatch = Box::new(move |slot, call, outcome, stack| {
        let Keys::Puts(puts) = &call.keys else {
            return;
        };
        let run = hold(&handle, "run").upgrade().unwrap();
        let marked = run
            .core()
            .flights
            .get(&SlotId(0))
            .is_some_and(|flight| of(&flight.mark.verb));
        if marked {
            let commit = (slot, outcome.clone(), stack.to_vec(), puts.clone());
            hold(&sink, "commits").push(commit);
        }
    });
    (watch, commits)
}

/// `Ahead` records the lease's task, the dispatched operation, the cursor commit's result, and whether the
/// task's fencing token matched `lease.token` after that commit.
type Ahead = (TaskId, OperationId, Result<(), CommitError>, bool);

#[derive(Default)]
struct Sends {
    ahead: Option<Ahead>,
    /// The stored state of the operation and the count of `row13.dispatch` after the commit ahead of the send.
    early: Option<(Option<OperationState>, Option<u64>)>,
    successor: Option<Result<OperationState, KernelError>>,
}

/// Slot 0 binds and claims the first event's task, stores one intent in a step and dispatches it in a later
/// step. Inside the `Dispatch` mark, before the kernel's call, it makes one commit through the slot's wrapped
/// record store whose only put is a stored row at its version: source 0's cursor, or with `rewrites` the
/// `Intended` operation under the lease's fence. Slot 1 pumps and dispatches the intent when slot 1 holds the
/// task's lease and the operation is `Intended`.
fn sends_behind_a_commit(rewrites: bool) -> (Scenario, Hooks, Arc<Mutex<Sends>>, Commits) {
    let (mut hooks, cell) = run_handle();
    let sends: Arc<Mutex<Sends>> = Arc::default();
    let (recorded, later) = (Arc::clone(&sends), Arc::clone(&sends));
    let (watch, commits) = commits_during(&cell, |verb| matches!(verb, Verb::Dispatch(_)));
    hooks.watch = Some(watch);
    let mut sent = false;
    let role = holder(move |ctx, event, lease| {
        let Some(intent) = ctx.world().task_operations(lease.task).pop() else {
            let step = Step::new(
                vec![event],
                Vec::new(),
                vec![send_request()],
                StepEnd::Continue,
            );
            let stepped = ctx.call(step_verb(&step), Some(&lease), |kernel| {
                kernel.commit_step(&lease, step)
            });
            return Some(taken(stepped));
        };
        if intent.state != OperationState::Intended || std::mem::replace(&mut sent, true) {
            return None;
        }
        let ports = wrappers(&cell, ctx, SlotId(0));
        let run = hold(&cell, "run").upgrade().unwrap();
        let key = if rewrites {
            Key::Operation(intent.id)
        } else {
            Key::SourceCursor(source(0))
        };
        let dispatched = ctx.call(Verb::Dispatch(intent.id), Some(&lease), |kernel| {
            let store = run.world.host().record_store();
            let row = store.get(&key).expect("a read").expect("the row");
            let mut put =
                Transaction::new().put(row.record().clone(), Expect::Version(row.version()));
            if rewrites {
                put = put.fence(lease.task, lease.token);
            }
            let answer = ports.record_store.commit(put);
            let token = run.world.task(lease.task).map(|held| held.fencing_token);
            let held = token == Some(lease.token);
            let state = match run.world.read(&Key::Operation(intent.id)) {
                Some(Record::Operation(stored)) => Some(stored.state),
                _ => None,
            };
            let counted = run
                .core()
                .report
                .witnesses
                .get(witness::ROW_13_DISPATCH)
                .copied();
            let mut sends = hold(&recorded, "sends");
            sends.early = Some((state, counted));
            sends.ahead = Some((lease.task, intent.id, answer, held));
            drop(sends);
            kernel.dispatch(&lease, intent.id)
        });
        Some(taken(dispatched.map(|_| ())))
    });
    let successor = script(move |ctx| {
        let Some(lease) = ctx.lease().cloned() else {
            return Ok(Did::Idle);
        };
        let intended = |held: &tod_core::records::Operation| held.state == OperationState::Intended;
        let held = ctx.world().task_operations(lease.task).pop();
        let Some(intent) = held.filter(intended) else {
            return Ok(Did::Idle);
        };
        let dispatched = ctx.call(Verb::Dispatch(intent.id), Some(&lease), |kernel| {
            kernel.dispatch(&lease, intent.id)
        });
        hold(&later, "sends").successor = Some(dispatched.clone());
        taken(dispatched.map(|_| ())).map(|_| Did::Acted)
    });
    let slots = vec![vec![pump(), role], vec![pump(), successor]];
    let mut scenario = scenario(slots, one_arrival());
    scenario.profile = Profile {
        drawn_crashes: false,
        ..profile(&[2])
    };
    (scenario, hooks, sends, commits)
}

/// The scenario selects episode 2. The hook records commit responses in observation order during slot 0's
/// `Dispatch` mark.
#[test]
fn episode_2_passes_a_commit_without_the_operation_and_fires_at_the_send_mark() {
    let seed = 33;
    assert_eq!(
        (crate::seed::cohort(seed), crate::seed::episode_digit(seed)),
        (1, 4)
    );
    for oracle in [Oracle::On, Oracle::Off] {
        let (scenario, hooks, sends, commits) = sends_behind_a_commit(false);
        let (report, _) = execute(scenario, CASE, seed, oracle, hooks);
        let commits = hold(&commits, "commits").clone();
        let ahead = hold(&sends, "sends").ahead.clone();
        let (task, operation, answer, held) = ahead.expect("the dispatching step ran");
        let cursor = Key::SourceCursor(source(0));
        assert_eq!(
            commits.first(),
            Some(&(SlotId(0), Outcome::Done, vec![SlotId(0)], vec![cursor])),
            "{oracle:?}: the commit without the operation comes first: {commits:?}"
        );
        let [_, claim, send, ..] = commits.as_slice() else {
            panic!("{oracle:?}: three commits inside the mark: {commits:?}");
        };
        assert_eq!(
            (answer, held),
            (Ok(()), true),
            "{oracle:?}: it applies under the holder's lease"
        );
        let (slot, outcome, stack, puts) = claim;
        assert_eq!(
            (*slot, outcome, stack.as_slice()),
            (SlotId(1), &Outcome::Done, [SlotId(0), SlotId(1)].as_slice()),
            "{oracle:?}: the other slot's claim applies in a nested frame: {commits:?}"
        );
        assert!(puts.contains(&Key::Task(task)), "{oracle:?}: {commits:?}");
        let (slot, outcome, stack, puts) = send;
        assert_eq!(
            (*slot, stack.as_slice()),
            (SlotId(0), [SlotId(0)].as_slice()),
            "{oracle:?}: {commits:?}"
        );
        assert!(
            puts.contains(&Key::Operation(operation)),
            "{oracle:?}: the send mark follows the claim: {commits:?}"
        );
        let refused = matches!(
            outcome,
            Outcome::Refused(CommitError::Conflict(Key::Task(id)) | CommitError::Fenced(id)) if *id == task
        );
        assert!(refused, "{oracle:?}: the send mark is refused: {commits:?}");
        assert_eq!(
            hold(&sends, "sends").successor,
            Some(Ok(OperationState::Confirmed)),
            "{oracle:?}: the successor sends the intent"
        );
        passed(&report);
        assert_eq!(
            report.witnesses.get(witness::ROW_13_DISPATCH),
            Some(&1),
            "{oracle:?}: {}",
            report.line()
        );
    }
}

/// The commit ahead of the send puts the marked operation again as `Intended` under the lease's fence. Episode 2
/// passes it: the other slot's claim nests at the kernel's send mark, and `row13.dispatch` counts once, behind
/// that mark's refusal.
#[test]
fn episode_2_passes_a_fenced_put_that_leaves_the_operation_intended() {
    let seed = 33;
    assert_eq!(
        (crate::seed::cohort(seed), crate::seed::episode_digit(seed)),
        (1, 4)
    );
    for oracle in [Oracle::On, Oracle::Off] {
        let (scenario, hooks, sends, commits) = sends_behind_a_commit(true);
        let (report, _) = execute(scenario, CASE, seed, oracle, hooks);
        let commits = hold(&commits, "commits").clone();
        let ahead = hold(&sends, "sends").ahead.clone();
        let (task, operation, answer, held) = ahead.expect("the dispatching step ran");
        let rewritten = vec![Key::Operation(operation)];
        assert_eq!(
            commits.first(),
            Some(&(SlotId(0), Outcome::Done, vec![SlotId(0)], rewritten)),
            "{oracle:?}: the put that leaves the operation Intended comes first: {commits:?}"
        );
        assert_eq!(
            (answer, held),
            (Ok(()), true),
            "{oracle:?}: it applies under the holder's lease, ahead of any claim"
        );
        assert_eq!(
            hold(&sends, "sends").early,
            Some((Some(OperationState::Intended), None)),
            "{oracle:?}: it leaves the operation Intended and earns no count"
        );
        let [_, claim, send, ..] = commits.as_slice() else {
            panic!("{oracle:?}: three commits inside the mark: {commits:?}");
        };
        let (slot, outcome, stack, puts) = claim;
        assert_eq!(
            (*slot, outcome, stack.as_slice()),
            (SlotId(1), &Outcome::Done, [SlotId(0), SlotId(1)].as_slice()),
            "{oracle:?}: the other slot's claim applies in a nested frame: {commits:?}"
        );
        assert!(puts.contains(&Key::Task(task)), "{oracle:?}: {commits:?}");
        let (slot, outcome, stack, puts) = send;
        assert_eq!(
            (*slot, stack.as_slice()),
            (SlotId(0), [SlotId(0)].as_slice()),
            "{oracle:?}: {commits:?}"
        );
        assert!(
            puts.contains(&Key::Operation(operation)),
            "{oracle:?}: the claim nests at the send mark: {commits:?}"
        );
        let refused = matches!(
            outcome,
            Outcome::Refused(CommitError::Conflict(Key::Task(id)) | CommitError::Fenced(id)) if *id == task
        );
        assert!(refused, "{oracle:?}: the send mark is refused: {commits:?}");
        let fenced = Outcome::Refused(CommitError::Fenced(task));
        let refusals = commits.iter().filter(|commit| commit.1 == fenced).count();
        assert_eq!(
            refusals, 1,
            "{oracle:?}: one commit meets the fence: {commits:?}"
        );
        assert_eq!(
            hold(&sends, "sends").successor,
            Some(Ok(OperationState::Confirmed)),
            "{oracle:?}: the successor sends the intent"
        );
        passed(&report);
        assert_eq!(
            report.witnesses.get(witness::ROW_13_DISPATCH),
            Some(&1),
            "{oracle:?}: {}",
            report.line()
        );
    }
}

/// `Claims` records the engine's first-claim entry for the task after the cursor commit, after the commit that
/// puts the stored task again unchanged, and after the claim, with the lease's token and the slot's worker.
type Claims = (
    Option<(FencingToken, WorkerId)>,
    Option<(FencingToken, WorkerId)>,
    Option<(FencingToken, WorkerId)>,
    FencingToken,
    WorkerId,
);

#[test]
fn a_claim_s_first_token_is_read_at_the_commit_that_puts_the_task() {
    for oracle in [Oracle::On, Oracle::Off] {
        let (hooks, cell) = run_handle();
        let claims: Arc<Mutex<Option<Claims>>> = Arc::default();
        let recorded = Arc::clone(&claims);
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
            let (mut early, mut unchanged) = (None, None);
            let claimed = ctx.call(Verb::Claim(task), None, |kernel| {
                let store = run.world.host().record_store();
                let again = |key: Key| {
                    let row = store.get(&key).expect("a read").expect("the row");
                    let put = Transaction::new()
                        .put(row.record().clone(), Expect::Version(row.version()));
                    ports.record_store.commit(put).expect("the commit applies");
                    run.core().first_claims.get(&task).copied()
                };
                early = again(Key::SourceCursor(source(0)));
                unchanged = again(Key::Task(task));
                let held = run.world.task(task).expect("the stored task");
                assert_eq!(held.lease_holder, None, "the put leaves the task unleased");
                kernel.claim(task)
            });
            let lease = claimed.expect("a claim");
            let first = run.core().first_claims.get(&task).copied();
            let claims = (early, unchanged, first, lease.token, ctx.worker());
            *hold(&recorded, "claims") = Some(claims);
            Ok(Did::Acted)
        });
        let (report, _) = execute(
            scenario(vec![vec![role]], one_arrival()),
            CASE,
            0,
            oracle,
            hooks,
        );
        passed(&report);
        let claims = hold(&claims, "claims").take();
        let (early, unchanged, first, token, worker) = claims.expect("the claiming step ran");
        assert_eq!(early, None, "{oracle:?}: the cursor commit is no claim");
        assert_eq!(
            unchanged, None,
            "{oracle:?}: a put that leaves the task's token and holder as stored is no claim"
        );
        assert_eq!(first, Some((token, worker)), "{oracle:?}");
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FirstPut {
    Cursor,
    LiveTask,
    CancelledTask,
}

#[test]
fn row_14_needs_a_put_of_the_marked_task_that_moves_it_to_cancelled() {
    for form in [
        FirstPut::Cursor,
        FirstPut::LiveTask,
        FirstPut::CancelledTask,
    ] {
        let (hooks, cell) = run_handle();
        let mut done = false;
        let role = script(move |ctx| {
            if std::mem::replace(&mut done, true) {
                return Ok(Did::Idle);
            }
            let ports = wrappers(&cell, ctx, SlotId(0));
            let run = hold(&cell, "run").upgrade().unwrap();
            let (host, task) = bound_by_the_host(&run.world);
            if form == FirstPut::CancelledTask {
                host.cancel_task(task).expect("the host's cancel");
            }
            let key = match form {
                FirstPut::Cursor => Key::SourceCursor(source(0)),
                FirstPut::LiveTask | FirstPut::CancelledTask => Key::Task(task),
            };
            let store = run.world.host().record_store();
            let row = store.get(&key).expect("a read").expect("the record");
            let put = Transaction::new().put(row.record().clone(), Expect::Version(row.version()));
            let committed = ctx.call(Verb::CancelTask(task), None, |_| {
                let answer = ports.record_store.commit(put);
                answer.map_err(|_| KernelError::Unavailable)
            });
            committed.expect("the commit applies");
            let state = run.world.task(task).map(|held| held.state);
            assert_eq!(
                state == Some(TaskState::Cancelled),
                form == FirstPut::CancelledTask,
                "{form:?}"
            );
            Ok(Did::Acted)
        });
        let scenario = scenario(vec![vec![role]], Vec::new());
        let (report, _) = execute(scenario, CASE, 0, Oracle::Off, hooks);
        passed(&report);
        assert_eq!(
            report.witnesses.get(witness::ROW_14),
            None,
            "{form:?}: {}",
            report.line()
        );
    }
}

#[test]
fn row_14_counts_no_retry_that_only_closes_the_cancelled_task_s_waits() {
    let (hooks, cell) = run_handle();
    let mut done = false;
    let role = script(move |ctx| {
        if std::mem::replace(&mut done, true) {
            return Ok(Did::Idle);
        }
        let ports = wrappers(&cell, ctx, SlotId(0));
        let run = hold(&cell, "run").upgrade().unwrap();
        let (host, task) = bound_by_the_host(&run.world);
        let lease = host.claim(task).expect("the host's claim");
        let registered = host.register_wait(&lease, wait_request(ctx));
        assert_eq!(registered, Ok(WaitState::Open));
        let store = run.world.host().record_store();
        let row = store.get(&Key::Task(task)).expect("a read");
        let row = row.expect("the task");
        let Record::Task(mut cancelled) = row.record().clone() else {
            panic!("a task under the task's key");
        };
        cancelled.state = TaskState::Cancelled;
        cancelled.fencing_token = cancelled.fencing_token.successor().expect("a later token");
        let put = Transaction::new().put(Record::Task(cancelled), Expect::Version(row.version()));
        let first = ctx.call(Verb::CancelTask(task), None, |_| {
            let answer = ports.record_store.commit(put);
            answer.map_err(|_| KernelError::Unavailable)
        });
        first.expect("the task's put applies");
        let retried = ctx.call(Verb::CancelTask(task), None, |kernel| {
            kernel.cancel_task(task)
        });
        retried.expect("the retry");
        let wait = run.world.read(&Key::Wait(correlation()));
        let closed = matches!(wait, Some(Record::Wait(wait)) if wait.state == WaitState::Cancelled);
        assert!(closed, "the retry's commit closes the wait");
        Ok(Did::Acted)
    });
    let scenario = scenario(vec![vec![role]], Vec::new());
    let (report, _) = execute(scenario, CASE, 0, Oracle::Off, hooks);
    passed(&report);
    assert_eq!(
        report.witnesses.get(witness::ROW_14),
        Some(&1),
        "{}",
        report.line()
    );
}

#[test]
fn row_14_counts_the_kernel_s_cancel_of_a_stored_task() {
    for oracle in [Oracle::On, Oracle::Off] {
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
            let cancelled = ctx.call(Verb::CancelTask(task), None, |kernel| {
                kernel.cancel_task(task)
            });
            cancelled.expect("a cancel");
            Ok(Did::Acted)
        });
        let report = run(scenario(vec![vec![role]], one_arrival()), CASE, 0, oracle);
        passed(&report);
        assert_eq!(
            report.witnesses.get(witness::ROW_14),
            Some(&1),
            "{oracle:?}: {}",
            report.line()
        );
    }
}

/// With `ahead`, slot 0 stores that request's intent through `request_effect` before the step, which requests
/// `send_request()`. The last value holds the id of the operation stored ahead, as the stepping call reads it.
fn steps_over_an_intent(
    ahead: Option<EffectRequest>,
) -> (Scenario, Hooks, Commits, Arc<Mutex<Option<OperationId>>>) {
    let (mut hooks, cell) = run_handle();
    let stepping = |verb: &Verb| matches!(verb, Verb::CommitStep { .. });
    let (watch, commits) = commits_during(&cell, stepping);
    hooks.watch = Some(watch);
    let stored: Arc<Mutex<Option<OperationId>>> = Arc::default();
    let seen = Arc::clone(&stored);
    let mut stepped = false;
    let role = holder(move |ctx, event, lease| {
        let held = ctx.world().task_operations(lease.task);
        if let Some(request) = ahead.clone().filter(|_| held.is_empty()) {
            let requested = ctx.call(Verb::RequestEffect(to(0)), Some(&lease), |kernel| {
                kernel.request_effect(&lease, request)
            });
            return Some(taken(requested.map(|_| ())));
        }
        if !std::mem::replace(&mut stepped, true) {
            *hold(&seen, "stored") = held.first().map(|intent| intent.id);
            let step = Step::new(
                vec![event],
                Vec::new(),
                vec![send_request()],
                StepEnd::Continue,
            );
            let result = ctx.call(step_verb(&step), Some(&lease), |kernel| {
                kernel.commit_step(&lease, step)
            });
            return Some(taken(result));
        }
        let intended = |held: &tod_core::records::Operation| held.state == OperationState::Intended;
        let intent = held.into_iter().find(intended)?;
        let dispatched = ctx.call(Verb::Dispatch(intent.id), Some(&lease), |kernel| {
            kernel.dispatch(&lease, intent.id)
        });
        Some(taken(dispatched.map(|_| ())))
    });
    let mut scenario = scenario(vec![vec![pump(), role]], one_arrival());
    scenario.profile.drawn_crashes = false;
    (scenario, hooks, commits, stored)
}

/// Row 2 reads a destination: a step counts where its intent lands at a marked destination at which the lease's
/// task held no operation before the commit. The second row puts again the intent stored ahead, and the third
/// puts a new operation where the task already holds one of another effect kind.
#[test]
fn row_2_counts_a_step_whose_intent_the_store_first_holds_after_its_commit() {
    let other_kind = EffectRequest::new(
        EffectKind::new("note").expect("a label"),
        to(0),
        b"y".to_vec(),
    );
    for (ahead, count) in [
        (None, Some(&1)),
        (Some(send_request()), None),
        (Some(other_kind), None),
    ] {
        for oracle in [Oracle::On, Oracle::Off] {
            let row = format!("{:?} {oracle:?}", ahead.as_ref().map(|held| &held.kind));
            let (scenario, hooks, commits, stored) = steps_over_an_intent(ahead.clone());
            let (report, _) = execute(scenario, CASE, 0, oracle, hooks);
            passed(&report);
            let commits = hold(&commits, "commits").clone();
            let [(SlotId(0), Outcome::Done, _, puts)] = commits.as_slice() else {
                panic!("{row}: the step's one commit applies: {commits:?}");
            };
            let put: Vec<&Key> = puts
                .iter()
                .filter(|key| matches!(key, Key::Operation(_)))
                .collect();
            assert_eq!(put.len(), 1, "{row}: the step puts one intent: {puts:?}");
            let stored = hold(&stored, "stored").map(Key::Operation);
            assert_eq!(stored.is_some(), ahead.is_some(), "{row}");
            let again = stored.as_ref() == Some(put[0]);
            let same_kind = ahead
                .as_ref()
                .is_some_and(|held| held.kind == send_request().kind);
            assert_eq!(again, same_kind, "{row}: {stored:?} {puts:?}");
            assert_eq!(
                report.witnesses.get(witness::ROW_2),
                count,
                "{row}: {}",
                report.line()
            );
        }
    }
}
