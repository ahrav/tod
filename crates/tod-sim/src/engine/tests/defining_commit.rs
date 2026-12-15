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
pub(super) type Commit = (SlotId, Outcome, Vec<SlotId>, Vec<Key>);
pub(super) type Commits = Arc<Mutex<Vec<Commit>>>;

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
pub(super) type Ahead = (TaskId, OperationId, Result<(), CommitError>, bool);

#[derive(Default)]
pub(super) struct Sends {
    pub(super) ahead: Option<Ahead>,
    /// The stored state of the operation and the count of `row13.dispatch` after the commit ahead of the send.
    pub(super) early: Option<(Option<OperationState>, Option<u64>)>,
    /// Whether the plan's episode had fired after the commit ahead of the send.
    pub(super) fired: Option<bool>,
    successor: Option<Result<OperationState, KernelError>>,
}

/// Slot 0 binds and claims the first event's task, stores one intent in a step and dispatches it in a later
/// step. Inside the `Dispatch` mark, before the kernel's call, it makes one commit through the slot's wrapped
/// record store whose only put is a stored row at its version: source 0's cursor, or with `rewrites` the
/// `Intended` operation under the lease's fence. Slot 1 pumps and dispatches the intent when slot 1 holds the
/// task's lease and the operation is `Intended`.
pub(super) fn sends_behind_a_commit(
    rewrites: bool,
) -> (Scenario, Hooks, Arc<Mutex<Sends>>, Commits) {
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
            let fired = run.core().plan.fired();
            let mut sends = hold(&recorded, "sends");
            sends.fired = Some(fired);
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

/// The stored event of source 0's delivery `key`, with the task it is bound to.
pub(super) fn event_of(ctx: &SlotContext, key: &str) -> Option<(EventId, Option<TaskId>)> {
    use tod_core::records::{DeliveryId, DeliveryKey};
    let delivery = DeliveryId::new(source(0), DeliveryKey::new(key).expect("a valid key"));
    let event = ctx.world().unique_event(&delivery)?;
    Some((event.id, event.task))
}

/// What slot 0 read behind its commit ahead of the kernel's call: the lease's task, the commit's answer, whether
/// the store then held the lease's token for that task, the count of the mark's row 13, and whether the plan's
/// episode had fired.
pub(super) type Decoy = (TaskId, Result<(), CommitError>, bool, Option<u64>, bool);

fn read_behind(
    run: &super::super::Run,
    lease: &Lease,
    answer: Result<(), CommitError>,
    counter: &'static str,
) -> Decoy {
    let token = run.world.task(lease.task).map(|held| held.fencing_token);
    let counted = run.core().report.witnesses.get(counter).copied();
    let fired = run.core().plan.fired();
    (
        lease.task,
        answer,
        token == Some(lease.token),
        counted,
        fired,
    )
}

/// One commit through `ports` under the lease's fence that puts the stored record of `key` again at its
/// version.
fn put_again_fenced(
    run: &super::super::Run,
    ports: &tod_core::ports::wiring::Ports,
    lease: &Lease,
    key: &Key,
) -> Result<(), CommitError> {
    let store = run.world.host().record_store();
    let row = store.get(key).expect("a read").expect("the row");
    let put = Transaction::new()
        .fence(lease.task, lease.token)
        .put(row.record().clone(), Expect::Version(row.version()));
    ports.record_store.commit(put)
}

/// Binds and claims the task of `event`, stores that task's intent at the first destination in a step and
/// cancels the task, so its `Intended` operation stays stored as work no slot owes.
fn store_another_task_s_intent(ctx: &mut SlotContext, event: EventId) {
    let bound = ctx.call(Verb::Bind(event), None, |kernel| kernel.bind(event));
    let other = bound.expect("a bind").expect("a new task");
    let claimed = ctx.call(Verb::Claim(other), None, |kernel| kernel.claim(other));
    let theirs = claimed.expect("a claim");
    let step = Step::new(
        vec![event],
        Vec::new(),
        vec![send_request()],
        StepEnd::Continue,
    );
    let stepped = ctx.call(step_verb(&step), Some(&theirs), |kernel| {
        kernel.commit_step(&theirs, step)
    });
    stepped.expect("a step");
    let cancelled = ctx.call(Verb::CancelTask(other), None, |kernel| {
        kernel.cancel_task(other)
    });
    cancelled.expect("a cancel");
}

/// The stored `Intended` operation of `other` at the first destination, a task other than the lease's.
fn another_task_s_intent(
    ctx: &SlotContext,
    other: Option<TaskId>,
    lease: &Lease,
) -> tod_core::records::Operation {
    let other = other.expect("the other task");
    let intent = ctx.world().task_operations(other).pop();
    let intent = intent.expect("the other task's intent");
    assert_ne!(intent.task, lease.task);
    assert_eq!(
        (intent.state, &intent.destination),
        (OperationState::Intended, &to(0))
    );
    intent
}

/// `k0` and `k1` on source 0, both ready at once.
fn two_tasks() -> Vec<Push> {
    let mut arrivals = one_arrival();
    arrivals.push(Push {
        source: 0,
        ready: Box::new(|_| true),
        content: Box::new(|_| arrival("k1")),
    });
    arrivals
}

/// Slot 0 holds the task of `k0`. It binds and claims the task of `k1`, stores that task's intent at the first
/// destination in a step and cancels that task. Then, inside one `RequestEffect` mark under the lease of
/// `k0`'s task, it puts the other task's `Intended` operation again under that lease's fence and calls the
/// kernel's `request_effect`.
pub(super) fn requests_behind_another_task_s_intent()
-> (Scenario, Hooks, Arc<Mutex<Option<Decoy>>>, Commits) {
    let (mut hooks, cell) = run_handle();
    let decoy: Arc<Mutex<Option<Decoy>>> = Arc::default();
    let recorded = Arc::clone(&decoy);
    let (watch, commits) = commits_during(&cell, |verb| matches!(verb, Verb::RequestEffect(_)));
    hooks.watch = Some(watch);
    let (mut prepared, mut requested) = (false, false);
    let role = holder(move |ctx, _, lease| {
        let (event, other) = event_of(ctx, "k1")?;
        if !std::mem::replace(&mut prepared, true) {
            store_another_task_s_intent(ctx, event);
            return Some(Ok(None));
        }
        if std::mem::replace(&mut requested, true) {
            return None;
        }
        let intent = another_task_s_intent(ctx, other, &lease);
        let ports = wrappers(&cell, ctx, SlotId(0));
        let run = hold(&cell, "run").upgrade().unwrap();
        let result = ctx.call(Verb::RequestEffect(to(0)), Some(&lease), |kernel| {
            let answer = put_again_fenced(&run, &ports, &lease, &Key::Operation(intent.id));
            let read = read_behind(&run, &lease, answer, witness::ROW_13_REQUEST_EFFECT);
            *hold(&recorded, "decoy") = Some(read);
            kernel.request_effect(&lease, send_request())
        });
        Some(taken(result.map(|_| ())))
    });
    let mut scenario = scenario(vec![vec![pump(), role], vec![pump()]], two_tasks());
    scenario.profile = Profile {
        drawn_crashes: false,
        ..profile(&[2])
    };
    (scenario, hooks, decoy, commits)
}

/// Asserts that `commits` holds the other slot's claim of `task` in a nested frame and, behind it, slot 0's
/// commit refused on that task, and returns the commits ahead of the claim.
fn nests_the_claim<'a>(commits: &'a [Commit], task: TaskId, row: &str) -> &'a [Commit] {
    let claims = |(slot, outcome, stack, puts): &Commit| {
        *slot == SlotId(1)
            && *outcome == Outcome::Done
            && stack.as_slice() == [SlotId(0), SlotId(1)]
            && puts.contains(&Key::Task(task))
    };
    let claim = commits.iter().position(claims);
    let claim = claim.unwrap_or_else(|| panic!("{row}: the other slot's claim nests: {commits:?}"));
    let (slot, outcome, stack, _) = commits
        .get(claim + 1)
        .unwrap_or_else(|| panic!("{row}: a commit follows the claim: {commits:?}"));
    assert_eq!(
        (*slot, stack.as_slice()),
        (SlotId(0), [SlotId(0)].as_slice()),
        "{row}: {commits:?}"
    );
    let refused = matches!(
        outcome,
        Outcome::Refused(CommitError::Conflict(Key::Task(id)) | CommitError::Fenced(id)) if *id == task
    );
    assert!(
        refused,
        "{row}: the holder's commit is refused: {commits:?}"
    );
    &commits[..claim]
}

/// Episode 2 at `request_effect` reads the task of the proposed intent. A fenced put of another task's
/// `Intended` operation at the marked destination leaves the episode unfired: the other slot's claim nests at
/// the kernel's own commit, and `row13.request_effect` counts once, behind that commit's refusal.
#[test]
fn episode_2_passes_a_fenced_put_of_another_task_s_intent_at_the_marked_destination() {
    let seed = 25;
    assert_eq!(
        (crate::seed::cohort(seed), crate::seed::episode_digit(seed)),
        (1, 3)
    );
    for oracle in [Oracle::On, Oracle::Off] {
        let row = format!("{oracle:?}");
        let (scenario, hooks, decoy, commits) = requests_behind_another_task_s_intent();
        let (report, _) = execute(scenario, CASE, seed, oracle, hooks);
        let commits = hold(&commits, "commits").clone();
        let decoy = hold(&decoy, "decoy").clone();
        let (task, answer, held, counted, _) = decoy.expect("the requesting step ran");
        assert_eq!(
            (answer, held, counted),
            (Ok(()), true, None),
            "{row}: the put applies under the holder's lease and earns no count: {commits:?}"
        );
        let ahead = nests_the_claim(&commits, task, &row);
        let [(SlotId(0), Outcome::Done, _, puts)] = ahead else {
            panic!(
                "{row}: the put of the other task's intent stands ahead of the claim: {commits:?}"
            );
        };
        assert!(
            matches!(puts.as_slice(), [Key::Operation(_)]),
            "{row}: {commits:?}"
        );
        let request = &commits[ahead.len() + 1];
        assert!(
            request.3.iter().any(|key| !puts.contains(key)),
            "{row}: the claim nests at the kernel's own commit: {commits:?}"
        );
        passed(&report);
        assert_eq!(
            report.witnesses.get(witness::ROW_13_REQUEST_EFFECT),
            Some(&1),
            "{row}: {}",
            report.line()
        );
    }
}

pub(super) fn fresh_correlation() -> CorrelationId {
    CorrelationId::mint(super::super::STORE_START, 78).expect("a time inside the id range")
}

/// Slot 0 holds the task of `k0` and stores the wait `correlation()` in a step. Inside a `RegisterWait` mark
/// for that stored wait it puts the wait again under its lease's fence and calls the kernel's `register_wait`,
/// which finds the wait. In a later step it registers `fresh_correlation()`. It settles a wait that stands
/// `Open` by its timeout once the store's time reaches the deadline.
pub(super) fn registers_behind_a_rewrite() -> (Scenario, Hooks, Arc<Mutex<Option<Decoy>>>, Commits)
{
    use tod_core::verbs::Settlement;
    let (mut hooks, cell) = run_handle();
    let decoy: Arc<Mutex<Option<Decoy>>> = Arc::default();
    let recorded = Arc::clone(&decoy);
    let (watch, commits) = commits_during(&cell, |verb| matches!(verb, Verb::RegisterWait(_)));
    hooks.watch = Some(watch);
    let mut stage = 0;
    let role = holder(move |ctx, event, lease| {
        stage += 1;
        let request = wait_request(ctx);
        match stage {
            1 => {
                let step = Step::new(vec![event], vec![request], Vec::new(), StepEnd::Continue);
                let stepped = ctx.call(step_verb(&step), Some(&lease), |kernel| {
                    kernel.commit_step(&lease, step)
                });
                Some(taken(stepped))
            }
            2 => {
                let ports = wrappers(&cell, ctx, SlotId(0));
                let run = hold(&cell, "run").upgrade().unwrap();
                let verb = Verb::RegisterWait(correlation());
                let found = ctx.call(verb, Some(&lease), |kernel| {
                    let key = Key::Wait(correlation());
                    let answer = put_again_fenced(&run, &ports, &lease, &key);
                    let read = read_behind(&run, &lease, answer, witness::ROW_13_REGISTER_WAIT);
                    *hold(&recorded, "decoy") = Some(read);
                    kernel.register_wait(&lease, request)
                });
                Some(taken(found.map(|_| ())))
            }
            3 => {
                let request = WaitRequest {
                    correlation_id: fresh_correlation(),
                    ..request
                };
                let verb = Verb::RegisterWait(fresh_correlation());
                let registered = ctx.call(verb, Some(&lease), |kernel| {
                    kernel.register_wait(&lease, request)
                });
                Some(taken(registered.map(|_| ())))
            }
            _ => {
                let due = [correlation(), fresh_correlation()].into_iter().find(|id| {
                    let stored = ctx.world().read(&Key::Wait(*id));
                    matches!(stored, Some(Record::Wait(wait))
                        if wait.state == WaitState::Open && ctx.world().store_time() >= wait.deadline)
                })?;
                let verb = Verb::SettleWait(due, Settlement::Timeout);
                let settled = ctx.call(verb, None, |kernel| {
                    kernel.settle_wait(due, Settlement::Timeout)
                });
                Some(taken(settled.map(|_| ())))
            }
        }
    });
    let mut scenario = scenario(vec![vec![pump(), role], vec![pump()]], one_arrival());
    scenario.profile = Profile {
        drawn_crashes: false,
        ..profile(&[2])
    };
    (scenario, hooks, decoy, commits)
}

/// Episode 2 at `register_wait` fires where the commit creates the marked wait. A fenced put of the marked wait
/// over the stored one leaves the episode unfired, and so does the kernel's call that finds the wait: the other
/// slot's claim nests at the kernel's registration of a fresh wait, and `row13.register_wait` counts once,
/// behind that commit's refusal.
#[test]
fn episode_2_passes_a_fenced_rewrite_of_a_stored_marked_wait() {
    let seed = 17;
    assert_eq!(
        (crate::seed::cohort(seed), crate::seed::episode_digit(seed)),
        (1, 2)
    );
    for oracle in [Oracle::On, Oracle::Off] {
        let row = format!("{oracle:?}");
        let (scenario, hooks, decoy, commits) = registers_behind_a_rewrite();
        let (report, _) = execute(scenario, CASE, seed, oracle, hooks);
        let commits = hold(&commits, "commits").clone();
        let decoy = hold(&decoy, "decoy").clone();
        let (task, answer, held, counted, _) = decoy.expect("the step of the stored wait ran");
        assert_eq!(
            (answer, held, counted),
            (Ok(()), true, None),
            "{row}: the rewrite applies under the holder's lease and earns no count: {commits:?}"
        );
        let ahead = nests_the_claim(&commits, task, &row);
        let rewrite = (
            SlotId(0),
            Outcome::Done,
            vec![SlotId(0)],
            vec![Key::Wait(correlation())],
        );
        assert_eq!(ahead.first(), Some(&rewrite), "{row}: {commits:?}");
        let stored_wait = |commit: &Commit| commit.3.contains(&Key::Wait(correlation()));
        assert_eq!(
            ahead.iter().filter(|commit| stored_wait(commit)).count(),
            1,
            "{row}: the kernel's call finds the stored wait and puts none: {commits:?}"
        );
        let registration = &commits[ahead.len() + 1];
        assert!(
            registration.3.contains(&Key::Wait(fresh_correlation())),
            "{row}: the claim nests at the commit that creates the fresh wait: {commits:?}"
        );
        passed(&report);
        assert_eq!(
            report.witnesses.get(witness::ROW_13_REGISTER_WAIT),
            Some(&1),
            "{row}: {}",
            report.line()
        );
    }
}

/// Slot 0 holds the task of `k0` and stores its intent in a step, beside the stored intent of the cancelled
/// task of `k1`. Under `Dispatch` marks and its lease's fence it then proposes `Dispatched` three times, each
/// with an owner that is not the lease's task on one side: for the other task's operation, for that operation
/// as the lease's task's, and for its own operation as the other task's. Each put expects its key absent, so the
/// store refuses it. With `held`, each put expects its operation's stored version and stands beside the put
/// of `doomed`, so the store refuses the commit on the cursor's key. Last it calls the kernel's `dispatch` of
/// its own intent. Slot 1 sends that intent once it holds the task's lease.
fn sends_behind_puts_of_another_owner(
    held: bool,
) -> (Scenario, Hooks, Arc<Mutex<Vec<Decoy>>>, Commits) {
    let (mut hooks, cell) = run_handle();
    let decoys: Arc<Mutex<Vec<Decoy>>> = Arc::default();
    let recorded = Arc::clone(&decoys);
    let (watch, commits) = commits_during(&cell, |verb| matches!(verb, Verb::Dispatch(_)));
    hooks.watch = Some(watch);
    let (mut prepared, mut sent) = (false, false);
    let role = holder(move |ctx, own_event, lease| {
        let (event, other) = event_of(ctx, "k1")?;
        if !std::mem::replace(&mut prepared, true) {
            store_another_task_s_intent(ctx, event);
            return Some(Ok(None));
        }
        let Some(own) = ctx.world().task_operations(lease.task).pop() else {
            let step = Step::new(
                vec![own_event],
                Vec::new(),
                vec![send_request()],
                StepEnd::Continue,
            );
            let stepped = ctx.call(step_verb(&step), Some(&lease), |kernel| {
                kernel.commit_step(&lease, step)
            });
            return Some(taken(stepped));
        };
        if own.state != OperationState::Intended || std::mem::replace(&mut sent, true) {
            return None;
        }
        let theirs = another_task_s_intent(ctx, other, &lease);
        let ports = wrappers(&cell, ctx, SlotId(0));
        let run = hold(&cell, "run").upgrade().unwrap();
        let owned = |held: &tod_core::records::Operation, task: TaskId| {
            let mut proposed = held.clone();
            (proposed.task, proposed.state) = (task, OperationState::Dispatched);
            proposed
        };
        for proposed in [
            owned(&theirs, theirs.task),
            owned(&theirs, lease.task),
            owned(&own, theirs.task),
        ] {
            let _ = ctx.call(Verb::Dispatch(proposed.id), Some(&lease), |_| {
                let row = run.world.stored(&Key::Operation(proposed.id));
                let version = row.expect("the stored operation").version();
                let fenced = Transaction::new().fence(lease.task, lease.token);
                let put = if held {
                    let put = fenced.put(Record::Operation(proposed), Expect::Version(version));
                    super::witness_table::doomed(&run, put)
                } else {
                    fenced.put(Record::Operation(proposed), Expect::Absent)
                };
                let answer = ports.record_store.commit(put);
                let read = read_behind(&run, &lease, answer, witness::ROW_13_DISPATCH);
                hold(&recorded, "decoys").push(read);
                Ok(())
            });
        }
        let dispatched = ctx.call(Verb::Dispatch(own.id), Some(&lease), |kernel| {
            kernel.dispatch(&lease, own.id)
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
        taken(dispatched.map(|_| ())).map(|_| Did::Acted)
    });
    let slots = vec![vec![pump(), role], vec![pump(), successor]];
    let mut scenario = scenario(slots, two_tasks());
    scenario.profile = Profile {
        drawn_crashes: false,
        ..profile(&[2])
    };
    (scenario, hooks, decoys, commits)
}

/// Episode 2 at `dispatch` reads the owner of the marked operation, stored and proposed. A commit that proposes
/// `Dispatched` for an operation whose stored or proposed task is not the lease's leaves the episode unfired:
/// the other slot's claim nests at the kernel's own send mark, and `row13.dispatch` counts once, behind that
/// mark's refusal.
#[test]
fn episode_2_passes_a_send_mark_whose_operation_another_task_owns() {
    passes_a_send_mark_of_another_owner(false);
}

#[test]
fn episode_2_passes_a_send_mark_of_another_owner_whose_expectation_the_store_holds() {
    passes_a_send_mark_of_another_owner(true);
}

fn passes_a_send_mark_of_another_owner(expected: bool) {
    let seed = 33;
    assert_eq!(
        (crate::seed::cohort(seed), crate::seed::episode_digit(seed)),
        (1, 4)
    );
    for oracle in [Oracle::On, Oracle::Off] {
        let row = format!("{oracle:?}");
        let (scenario, hooks, decoys, commits) = sends_behind_puts_of_another_owner(expected);
        let (report, _) = execute(scenario, CASE, seed, oracle, hooks);
        let commits = hold(&commits, "commits").clone();
        let decoys = hold(&decoys, "decoys").clone();
        let [first, ..] = decoys.as_slice() else {
            panic!("{row}: the dispatching step ran");
        };
        let task = first.0;
        assert_eq!(decoys.len(), 3, "{row}: {decoys:?}");
        for (_, answer, held, counted, fired) in &decoys {
            if expected {
                let cursor = Key::SourceCursor(source(0));
                assert_eq!(
                    (answer, *fired),
                    (&Err(CommitError::Conflict(cursor)), false),
                    "{row}: the store refuses the commit on the cursor's key alone: {decoys:?}"
                );
            } else {
                assert!(
                    matches!(answer, Err(CommitError::Conflict(Key::Operation(_)))),
                    "{row}: the store refuses the put of a stored operation as absent: {decoys:?}"
                );
            }
            assert_eq!(
                (*held, *counted),
                (true, None),
                "{row}: the put fires no episode and earns no count: {decoys:?}"
            );
        }
        let ahead = nests_the_claim(&commits, task, &row);
        let puts_ahead = ahead
            .iter()
            .filter(|(slot, outcome, ..)| *slot == SlotId(0) && *outcome != Outcome::Done);
        assert_eq!(puts_ahead.count(), 3, "{row}: {commits:?}");
        passed(&report);
        assert_eq!(
            report.witnesses.get(witness::ROW_13_DISPATCH),
            Some(&1),
            "{row}: {}",
            report.line()
        );
    }
}

/// The stored holder and token of the claimed task ahead of the put that the watch of `taken_over` makes and
/// behind it, with the worker of slot 0.
type Forged = ([(Option<WorkerId>, FencingToken); 2], Option<WorkerId>);

/// `registering(&[2])` with a watch that records every commit from the first read of slot 1's nested claim
/// on. With `forged`, the watch makes one commit through slot 1's wrapped record store behind that read, inside
/// the claim's mark: the stored task again with its token raised, its expiry one lease term past the store's
/// time and its holder as stored. The kernel's claim behind it meets the changed version and then a live lease
/// of the stored holder.
fn taken_over(forged: bool) -> (Scenario, Hooks, Commits, Arc<Mutex<Option<Forged>>>) {
    use std::sync::atomic::AtomicBool;
    use tod_core::records::Timestamp;
    let (mut hooks, cell) = run_handle();
    let commits: Commits = Arc::default();
    let stored: Arc<Mutex<Option<Forged>>> = Arc::default();
    let (sink, seen) = (Arc::clone(&commits), Arc::clone(&stored));
    let entered = AtomicBool::new(false);
    hooks.watch = Some(Box::new(move |slot, call, outcome, stack| {
        let run = hold(&cell, "run").upgrade().unwrap();
        let claiming = match run.core().flights.get(&slot).map(|f| &f.mark.verb) {
            Some(Verb::Claim(task)) if slot == SlotId(1) && stack.len() == 2 => Some(*task),
            _ => None,
        };
        let read = claiming.filter(|_| call.method == Method::Get);
        let first = read.filter(|_| !entered.swap(true, Ordering::Relaxed));
        if let Keys::Puts(puts) = &call.keys
            && entered.load(Ordering::Relaxed)
        {
            let commit = (slot, outcome.clone(), stack.to_vec(), puts.clone());
            hold(&sink, "commits").push(commit);
        }
        let Some(task) = first.filter(|_| forged) else {
            return;
        };
        let store = run.world.host().record_store();
        let row = store.get(&Key::Task(task)).expect("a read");
        let row = row.expect("the task");
        let Record::Task(mut held) = row.record().clone() else {
            panic!("a task under the task's key");
        };
        let before = (held.lease_holder, held.fencing_token);
        held.fencing_token = held.fencing_token.successor().expect("a later token");
        let term = run.world.store_time().as_millis() + tod_core::verbs::LEASE_TERM_MS;
        held.lease_expires_at = Some(Timestamp::from_millis(term));
        let put = Transaction::new().put(Record::Task(held), Expect::Version(row.version()));
        let engine: Arc<dyn crate::ports::Engine> = Arc::<super::super::Run>::clone(&run);
        let adapters = Arc::new(run.world.host().worker());
        let ports = crate::ports::slot_ports(slot, adapters, engine).0;
        ports.record_store.commit(put).expect("the put applies");
        let held = run.world.task(task).expect("the task");
        let after = (held.lease_holder, held.fencing_token);
        let holder = run.core().workers[0];
        *hold(&seen, "stored") = Some(([before, after], holder));
    }));
    (registering(&[2]), hooks, commits, stored)
}

/// The watch of row 13 starts at the observed grant. A commit inside episode 2's nested claim that raises the
/// task's token and leaves the first holder in place applies, and the holder's verb then meets the conflict and
/// the fence on that task; `row13.register_wait` counts nothing, since no claim was granted to the other slot.
/// The kernel's own takeover, in the same scenario and at the same seed, counts once.
#[test]
fn row_13_counts_no_fence_behind_a_nested_put_that_grants_the_other_slot_nothing() {
    let seed = 17;
    assert_eq!(
        (crate::seed::cohort(seed), crate::seed::episode_digit(seed)),
        (1, 2)
    );
    for (forged, counted) in [(true, None), (false, Some(&1))] {
        for oracle in [Oracle::On, Oracle::Off] {
            let row = format!("forged {forged}, {oracle:?}");
            let (scenario, hooks, commits, stored) = taken_over(forged);
            let (report, _) = execute(scenario, CASE, seed, oracle, hooks);
            let commits = hold(&commits, "commits").clone();
            let nested = |commit: &&Commit| commit.2.as_slice() == [SlotId(0), SlotId(1)];
            let inside: Vec<&Commit> = commits.iter().take_while(nested).collect();
            let (first, rest) = inside
                .split_first()
                .expect("a commit inside the nested claim");
            let task = first.3.iter().find_map(|key| match key {
                Key::Task(task) => Some(*task),
                _ => None,
            });
            let task =
                task.unwrap_or_else(|| panic!("{row}: the first puts the task: {commits:?}"));
            assert_eq!(first.1, Outcome::Done, "{row}: {commits:?}");
            let conflict = Outcome::Refused(CommitError::Conflict(Key::Task(task)));
            let fenced = Outcome::Refused(CommitError::Fenced(task));
            if forged {
                let stored = hold(&stored, "stored").take();
                let ([before, after], holder) = stored.expect("the watch's put");
                assert!(holder.is_some(), "{row}");
                assert_eq!(
                    (before.0, after.0),
                    (holder, holder),
                    "{row}: the put leaves the first holder in place"
                );
                assert!(after.1 > before.1, "{row}: the put raises the token");
                let outcomes: Vec<&Outcome> = rest.iter().map(|commit| &commit.1).collect();
                assert_eq!(
                    outcomes,
                    [&conflict],
                    "{row}: the kernel's claim meets the changed version and grants nothing: {commits:?}"
                );
            } else {
                assert!(
                    rest.is_empty(),
                    "{row}: the kernel's claim is one commit: {commits:?}"
                );
            }
            let outer: Vec<&Outcome> = commits[inside.len()..]
                .iter()
                .filter(|commit| commit.0 == SlotId(0))
                .map(|commit| &commit.1)
                .take(2)
                .collect();
            assert_eq!(
                outer,
                [&conflict, &fenced],
                "{row}: the holder's verb meets the conflict and then the fence: {commits:?}"
            );
            passed(&report);
            assert_eq!(
                report.witnesses.get(witness::ROW_13_REGISTER_WAIT),
                counted,
                "{row}: {}",
                report.line()
            );
        }
    }
}

/// Each form proposes `Dispatched` for a stored operation under the lease's fence and the version the store
/// holds, so the put's expectation holds in every form.
#[test]
fn a_send_defines_where_the_stored_and_the_proposed_owner_are_the_lease_s_task() {
    use tod_core::ports::record_store::Versioned;
    use tod_core::records::{CompartmentId, ContentHash, Operation, ScopeId, Serves, Task};

    use crate::faults::FencedVerb;
    let at = super::super::STORE_START;
    let scope = ScopeId::mint(at, 1).expect("an id");
    let compartment = CompartmentId::of(scope);
    let (own, other) = (TaskId::mint(at, 2), TaskId::mint(at, 5));
    let (own, other) = (own.expect("an id"), other.expect("an id"));
    let lease = Lease::new(own, FencingToken::new(3).expect("a token"), at);
    let leased = Record::Task(Task::new(own, Serves::Goal, scope, compartment, at));
    let kind = EffectKind::new("send").expect("a label");
    let id = OperationId::derive(compartment, own, Serves::Goal, &kind, &to(0));
    let hash = ContentHash::of(b"x");
    let intent = |task| Operation::new(id, task, hash, to(0), scope, compartment, at);
    let defines = |stored: &Operation, proposed: &Operation, marked: OperationId| {
        let put = Record::Operation(proposed.clone());
        let transaction = Transaction::new()
            .fence(own, lease.token)
            .put(put, Expect::Version(7));
        let held = |key: &Key| {
            if *key == Key::Task(own) {
                return Some(Versioned::new(leased.clone(), 1));
            }
            let row = Versioned::new(Record::Operation(stored.clone()), 7);
            (*key == Key::Operation(stored.id)).then_some(row)
        };
        let verb = Verb::Dispatch(marked);
        witness::defines(&verb, &lease, &Call::commit(&transaction), &held)
    };
    let sent = |task| {
        let mut proposed = intent(task);
        proposed.state = OperationState::Dispatched;
        proposed
    };
    let mut settled = intent(own);
    settled.state = OperationState::Dispatched;
    let elsewhere = OperationId::derive(compartment, other, Serves::Goal, &kind, &to(0));
    let forms = [
        (
            "both owners the lease's task",
            intent(own),
            sent(own),
            id,
            true,
        ),
        (
            "the stored owner another task",
            intent(other),
            sent(own),
            id,
            false,
        ),
        (
            "the proposed owner another task",
            intent(own),
            sent(other),
            id,
            false,
        ),
        (
            "both owners another task",
            intent(other),
            sent(other),
            id,
            false,
        ),
        (
            "the stored operation already Dispatched",
            settled,
            sent(own),
            id,
            false,
        ),
        (
            "the proposed operation left Intended",
            intent(own),
            intent(own),
            id,
            false,
        ),
        (
            "a mark of another operation",
            intent(own),
            sent(own),
            elsewhere,
            false,
        ),
    ];
    let mut failures = Vec::new();
    for (name, stored, proposed, marked, defining) in &forms {
        let answer = defines(stored, proposed, *marked);
        if answer != defining.then_some(FencedVerb::Dispatch) {
            failures.push(format!("{name}: {answer:?}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
