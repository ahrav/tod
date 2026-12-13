//! A verb's defining commit is the one whose puts hold the record the verb names: the operation of a `dispatch`
//! and the task of a `claim`.

use tod_core::ports::record_store::{Expect, Transaction};
use tod_core::records::{FencingToken, Key, OperationId, OperationState, TaskId, WorkerId};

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

/// Slot 0 binds and claims the first event's task, stores one intent in a step and dispatches it in a later
/// step. Inside the `Dispatch` mark, before the kernel's call, it commits source 0's stored cursor through the
/// slot's wrapped record store. The cursor row is that commit's only put. Slot 1 pumps.
fn sends_behind_a_commit() -> (Scenario, Hooks, Arc<Mutex<Option<Ahead>>>, Commits) {
    let (mut hooks, cell) = run_handle();
    let ahead = Arc::new(Mutex::new(None));
    let recorded = Arc::clone(&ahead);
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
        let key = Key::SourceCursor(source(0));
        let dispatched = ctx.call(Verb::Dispatch(intent.id), Some(&lease), |kernel| {
            let store = run.world.host().record_store();
            let row = store.get(&key).expect("a read").expect("the cursor");
            let put = Transaction::new().put(row.record().clone(), Expect::Version(row.version()));
            let answer = ports.record_store.commit(put);
            let token = run.world.task(lease.task).map(|held| held.fencing_token);
            let held = token == Some(lease.token);
            *hold(&recorded, "ahead") = Some((lease.task, intent.id, answer, held));
            kernel.dispatch(&lease, intent.id)
        });
        Some(taken(dispatched.map(|_| ())))
    });
    let mut scenario = scenario(vec![vec![pump(), role], vec![pump()]], one_arrival());
    scenario.profile = Profile {
        drawn_crashes: false,
        ..profile(&[2])
    };
    (scenario, hooks, ahead, commits)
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
        let (scenario, hooks, ahead, commits) = sends_behind_a_commit();
        let (report, _) = execute(scenario, CASE, seed, oracle, hooks);
        let commits = hold(&commits, "commits").clone();
        let ahead = hold(&ahead, "ahead").clone();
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
        passed(&report);
        assert_eq!(
            report.witnesses.get(witness::ROW_13_DISPATCH),
            Some(&1),
            "{oracle:?}: {}",
            report.line()
        );
    }
}

/// `Claims` records the engine's first-claim entry for the task after the cursor commit and after the claim,
/// with the lease's token and the slot's worker.
type Claims = (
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
            let key = Key::SourceCursor(source(0));
            let mut early = None;
            let claimed = ctx.call(Verb::Claim(task), None, |kernel| {
                let store = run.world.host().record_store();
                let row = store.get(&key).expect("a read").expect("the cursor");
                let put =
                    Transaction::new().put(row.record().clone(), Expect::Version(row.version()));
                ports.record_store.commit(put).expect("the cursor commit");
                early = run.core().first_claims.get(&task).copied();
                kernel.claim(task)
            });
            let lease = claimed.expect("a claim");
            let first = run.core().first_claims.get(&task).copied();
            *hold(&recorded, "claims") = Some((early, first, lease.token, ctx.worker()));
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
        let (early, first, token, worker) = claims.expect("the claiming step ran");
        assert_eq!(early, None, "{oracle:?}: the cursor commit is no claim");
        assert_eq!(first, Some((token, worker)), "{oracle:?}");
    }
}
