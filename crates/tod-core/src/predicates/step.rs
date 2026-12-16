use super::{Check, Concern, RecordDiff, Snapshot, Tally};
use crate::ports::record_store::{Record, Versioned};
use crate::records::{
    FencingToken, Key, Operation, OperationState, Serves, Task, TaskId, TaskState, WaitState,
};

pub fn i3_c(before: &Snapshot, after: &Snapshot) -> Tally {
    let mut check = Check::new("i3_c");
    for (key, earlier) in before.records() {
        if let Record::Wait(wait) = earlier.record()
            && wait.state != WaitState::Open
        {
            check.premise();
            if after.records().get(key) != Some(earlier) {
                check.fail("I3.c", Concern::Key(key.clone()));
            }
        }
    }
    check.tally
}

/// I3.d judges a timeout against the deadline that the earlier snapshot stores for the `Open` wait, and a wait
/// first stored as `TimedOut` against its own stored deadline.
pub fn i3_d(before: &Snapshot, after: &Snapshot) -> Tally {
    let mut check = Check::new("i3_d");
    for wait in after
        .waits()
        .filter(|wait| wait.state == WaitState::TimedOut)
    {
        let earlier = before.wait(wait.correlation_id);
        if earlier.is_none_or(|earlier| earlier.state == WaitState::Open) {
            check.premise();
            let deadline = earlier.map_or(wait.deadline, |earlier| earlier.deadline);
            if after.at() < deadline {
                check.fail("I3.d", Concern::Key(Key::Wait(wait.correlation_id)));
            }
        }
    }
    check.tally
}

/// A task that enters `Cancelled` passes I6.h where the earlier snapshot stores it with a lower fencing token. A
/// task first stored as `Cancelled` fails I6.h, since only a cancel of a stored task stores `Cancelled`.
pub fn i6_h(before: &Snapshot, after: &Snapshot) -> Tally {
    let mut check = Check::new("i6_h");
    for task in after
        .tasks()
        .filter(|task| task.state == TaskState::Cancelled)
    {
        let earlier = before.task(task.id);
        if earlier.is_none_or(|earlier| earlier.state != TaskState::Cancelled) {
            check.premise();
            if earlier.is_none_or(|earlier| task.fencing_token <= earlier.fencing_token) {
                check.fail("I6.h", Concern::Key(Key::Task(task.id)));
            }
        }
    }
    check.tally
}

/// I2.a treats `operation.id` as the operation's identity across snapshots: the id stays stored with its
/// destination and compartment, and with its task, except that an operation `Intended` in both snapshots may
/// pass from one task to another that serves the same finding in the same compartment, as a later request
/// replaces an `Intended` operation's task. An operation that returns to `Intended` from another state fails
/// I2.a.
pub fn i2_a(before: &Snapshot, after: &Snapshot) -> Tally {
    use OperationState::Intended;
    let mut check = Check::new("i2_a");
    for operation in before.operations() {
        check.premise();
        let kept = after.operation(operation.id).is_some_and(|later| {
            let reset = later.state == Intended && operation.state != Intended;
            let same_owner = later.task == operation.task && owner_kept(before, after, later.task);
            (same_owner || handed_over(before, after, operation, later))
                && !reset
                && later.destination == operation.destination
                && later.compartment == operation.compartment
        });
        if !kept {
            check.fail("I2.a", Concern::Key(Key::Operation(operation.id)));
        }
    }
    check.tally
}

fn owner_kept(before: &Snapshot, after: &Snapshot, task: TaskId) -> bool {
    let fields = |owner: &Task| (owner.serves, owner.compartment);
    before
        .task(task)
        .zip(after.task(task))
        .is_none_or(|(earlier, later)| fields(earlier) == fields(later))
}

fn handed_over(before: &Snapshot, after: &Snapshot, from: &Operation, to: &Operation) -> bool {
    let owners = [
        before.task(from.task),
        before.task(to.task),
        after.task(to.task),
    ];
    let serves = owners[0].map(|owner| owner.serves);
    let eligible =
        |owner: &Task| Some(owner.serves) == serves && owner.compartment == from.compartment;
    [from.state, to.state] == [OperationState::Intended; 2]
        && matches!(serves, Some(Serves::Finding(_)))
        && owners.iter().all(|owner| owner.is_some_and(eligible))
}

/// I6.c and I6.d check that `before` stores `task` with the caller's `token`. A token mismatch reports
/// `I6.c, I6.d` alone; with a matching token, a `Cancelled` task reports I6.h. The delivery exemption applies
/// when every condition below holds, where `diff` is `RecordDiff::between(before, after)`. `diff` contains
/// exactly one operation key and each remaining key identifies a new trace entry that
/// names the operation: `before` lacks the key, and `after` holds the entry with the operation's task as its
/// `task` and the operation's key among its `inputs`. The operation belongs to `task` and moves from
/// `Dispatched` or `Unknown` with no receipt to `Confirmed`, `Failed` or `Unknown`, with every field other than
/// its state and receipt unchanged.
/// The later operation holds a receipt exactly where its state is `Confirmed`. The exemption also asks the
/// destination's evidence in `before`: its log holds a send of the operation's id, for `Confirmed` it holds
/// the operation's write with the later receipt, and for `Failed` it holds no write of the operation. This
/// evidence shows that an answer is possible, and it leaves open which send the answer came from.
pub fn i6_c(before: &Snapshot, after: &Snapshot, task: TaskId, token: FencingToken) -> Tally {
    let mut check = Check::new("i6_c");
    let diff = RecordDiff::between(before, after);
    if diff.is_empty() || answers_a_delivery(before, after, &diff, task) {
        return check.tally;
    }
    check.premise();
    let concern = Concern::Key(Key::Task(task));
    match before.task(task).filter(|held| held.fencing_token == token) {
        None => check.fail("I6.c, I6.d", concern),
        Some(held) if held.state == TaskState::Cancelled => check.fail("I6.h", concern),
        Some(_) => {}
    }
    check.tally
}

fn answers_a_delivery(
    before: &Snapshot,
    after: &Snapshot,
    diff: &RecordDiff,
    task: TaskId,
) -> bool {
    use OperationState::{Confirmed, Dispatched, Failed, Unknown};
    let keys = diff.keys();
    let Some(operation @ Key::Operation(id)) =
        keys.iter().find(|key| matches!(key, Key::Operation(_)))
    else {
        return false;
    };
    let (Some(earlier), Some(later)) = (before.operation(*id), after.operation(*id)) else {
        return false;
    };
    let own_new_entry = |key: &Key| match after.records().get(key).map(Versioned::record) {
        Some(Record::TraceEntry(entry)) => {
            !before.records().contains_key(key)
                && entry.task == earlier.task
                && entry.inputs.contains(operation)
        }
        _ => false,
    };
    let mut answered = earlier.clone();
    (answered.state, answered.receipt) = (later.state, later.receipt.clone());
    let log = before.destinations().get(&earlier.destination);
    let kept = before.held_write(earlier).map(|write| &write.receipt);
    earlier.task == task
        && keys
            .iter()
            .all(|key| key == operation || own_new_entry(key))
        && log.is_some_and(|log| log.sends.contains(id))
        && (later.state == Unknown || kept == later.receipt.as_ref())
        && matches!(earlier.state, Dispatched | Unknown)
        && matches!(later.state, Confirmed | Failed | Unknown)
        && later.state != earlier.state
        && earlier.receipt.is_none()
        && later.receipt.is_some() == (later.state == Confirmed)
        && answered == *later
}

#[cfg(test)]
mod tests {
    use super::super::check_step;
    use super::super::snapshot::fixture::{
        Fixture, MAIL, TRACKER, assert_clauses, assert_only, assert_violation, at, correlation,
        destination, functions, operation_id, receipt, task_id, token,
    };
    use super::super::{Concern, Snapshot, Tally, Violation};
    use super::{i2_a, i3_c, i3_d, i6_c, i6_h};
    use crate::ports::record_store::Record;
    use crate::records::{
        Authority, Budget, Cause, Claim, ClaimId, CompartmentId, Component, ComponentName,
        ComponentVersion, ContentHash, Cost, EventStatus, FaultClass, FaultCode,
        InstructionVersion, Key, Link, LinkId, LinkKind, ModelVersion, Note, NoteId, OperationId,
        OperationState, Origin, Outcome, PayloadRef, RunId, Scope, ScopeId, Serves, Spend,
        Statement, Subject, SubjectId, SubjectKind, Task, TaskState, TraceEntry, TraceId,
        TraceKind, WaitState, WorkerId,
    };

    fn history() -> Vec<Fixture> {
        let mut fixture = Fixture::new(1_000);
        fixture.task(1, TaskState::Running, 1);
        fixture.task(2, TaskState::Running, 1);
        fixture.wait(1, 1, 500, WaitState::Completed);
        fixture.wait(2, 2, 2_000, WaitState::Open);
        fixture.operation(2, TRACKER, OperationState::Dispatched, None);
        fixture.operation(1, MAIL, OperationState::Unknown, None);
        for (task, to) in [(2, TRACKER), (1, MAIL)] {
            fixture.send(task, to);
            fixture.write(task, to, to);
        }
        let mut states = vec![fixture.clone()];
        let mut next = |at: u64, change: &dyn Fn(&mut Fixture)| {
            fixture.at = at;
            change(&mut fixture);
            states.push(fixture.clone());
        };
        next(1_500, &|state| state.wait(3, 1, 5_000, WaitState::Open));
        next(2_000, &|state| {
            state.edit_wait(2, |wait| wait.state = WaitState::TimedOut);
        });
        next(2_000, &|state| {
            state.edit_task(2, |task| {
                task.state = TaskState::Cancelled;
                task.fencing_token = token(2);
                (task.lease_holder, task.lease_expires_at) = (None, None);
            });
        });
        next(2_100, &|state| confirm(state, 2, TRACKER));
        next(2_200, &|state| confirm(state, 1, MAIL));
        next(2_300, &|state| {
            state.edit_task(1, |task| {
                task.state = TaskState::Done;
                (task.lease_holder, task.lease_expires_at) = (None, None);
            });
        });
        states
    }

    fn confirm(state: &mut Fixture, task: u128, to: &str) {
        state.edit_operation(task, to, |operation| {
            operation.state = OperationState::Confirmed;
            operation.receipt = Some(receipt(to));
        });
    }

    fn snapshots() -> Vec<Snapshot> {
        history().iter().map(Fixture::snapshot).collect()
    }

    #[test]
    fn the_step_history_passes_every_check() {
        let states = snapshots();
        let pairs = states.windows(2).map(|pair| check_step(&pair[0], &pair[1]));
        let tally = pairs.fold(Tally::default(), Tally::join);
        assert!(tally.is_clean(), "{tally:?}");
        assert_eq!(
            tally.premise_count("i3_c"),
            10,
            "wait 1 in six steps, wait 2 in four"
        );
        assert_eq!(
            tally.premise_count("i3_d"),
            1,
            "wait 2 times out at its deadline"
        );
        assert_eq!(tally.premise_count("i6_h"), 1, "task 2 enters Cancelled");
        assert_eq!(
            tally.premise_count("i2_a"),
            12,
            "two operations in six steps"
        );
        for step in [0, 5] {
            let tally = i6_c(&states[step], &states[step + 1], task_id(1), token(1));
            assert!(tally.is_clean(), "step {step}: {tally:?}");
            assert_eq!(tally.premise_count("i6_c"), 1);
        }
    }

    fn pair(states: &[Fixture], earlier: usize) -> (Snapshot, Snapshot) {
        (states[earlier].snapshot(), states[earlier + 1].snapshot())
    }

    fn only(states: &[Fixture], keep: fn(&Key) -> bool) -> Vec<Fixture> {
        let mut bare = states.to_vec();
        for state in &mut bare {
            state.records.retain(|key, _| keep(key));
        }
        bare
    }

    const WAIT_STATES: [WaitState; 4] = [
        WaitState::Open,
        WaitState::Completed,
        WaitState::TimedOut,
        WaitState::Cancelled,
    ];
    const TASK_STATES: [Option<TaskState>; 6] = [
        None,
        Some(TaskState::Pending),
        Some(TaskState::Running),
        Some(TaskState::Waiting),
        Some(TaskState::Done),
        Some(TaskState::Cancelled),
    ];
    const OPERATION_STATES: [OperationState; 5] = [
        OperationState::Intended,
        OperationState::Dispatched,
        OperationState::Unknown,
        OperationState::Confirmed,
        OperationState::Failed,
    ];

    #[test]
    fn i3_c_holds_over_every_wait_state_and_change() {
        for (earlier, change, owner) in WAIT_STATES
            .into_iter()
            .flat_map(|earlier| (0..8_usize).map(move |change| (earlier, change)))
            .flat_map(|(earlier, change)| TASK_STATES.map(|owner| (earlier, change, owner)))
        {
            let mut before = Fixture::new(1_000);
            before.wait(1, 1, 5_000, earlier);
            if let Some(state) = owner {
                before.task(1, state, 1);
            }
            let mut after = before.clone();
            match change {
                0 => {}
                1 => after.edit_wait(1, |_| {}),
                2 => after.remove(&Key::Wait(correlation(1))),
                3 => after.edit_wait(1, |wait| wait.deadline = at(6_000)),
                to => after.edit_wait(1, |wait| wait.state = WAIT_STATES[to - 4]),
            }
            let judged = earlier != WaitState::Open;
            let found = i3_c(&before.snapshot(), &after.snapshot());
            let case = format!("{earlier:?}, change {change}, task {owner:?}");
            assert_eq!(found.premises["i3_c"], u64::from(judged), "{case}");
            assert_eq!(
                found.violations.len(),
                usize::from(judged && change > 0),
                "{case}"
            );
        }
    }

    #[test]
    fn i3_d_holds_over_every_wait_state_time_and_deadline() {
        let earlier_states = [None].into_iter().chain(WAIT_STATES.map(Some));
        for (earlier, later) in
            earlier_states.flat_map(|earlier| WAIT_STATES.map(|later| (earlier, later)))
        {
            for (now, stored) in [1_999, 2_000, 2_001]
                .into_iter()
                .flat_map(|now| [(now, 2_000), (now, 1_000), (now, 3_000)])
            {
                let mut before = Fixture::new(1_500);
                if let Some(state) = earlier {
                    before.wait(1, 1, 2_000, state);
                }
                let mut after = before.clone();
                after.at = now;
                after.wait(1, 1, stored, later);
                let opened = matches!(earlier, None | Some(WaitState::Open));
                let judged = later == WaitState::TimedOut && opened;
                let deadline = if earlier.is_some() { 2_000 } else { stored };
                let found = i3_d(&before.snapshot(), &after.snapshot());
                let case = format!("{earlier:?} to {later:?} at {now}, deadline {stored}");
                assert_eq!(found.premises["i3_d"], u64::from(judged), "{case}");
                assert_eq!(
                    found.violations.len(),
                    usize::from(judged && now < deadline),
                    "{case}"
                );
            }
        }
    }

    #[test]
    fn i6_h_holds_over_every_task_state_and_token() {
        for (earlier, later) in TASK_STATES.into_iter().flat_map(|earlier| {
            TASK_STATES
                .into_iter()
                .flatten()
                .map(move |later| (earlier, later))
        }) {
            for (held, stored) in [(0, 0), (0, 1), (0, 2), (5, 4), (5, 5), (5, 6), (5, 7)] {
                let mut before = Fixture::new(1_000);
                if let Some(state) = earlier {
                    before.task(1, state, held);
                }
                let mut after = before.clone();
                after.task(1, later, stored);
                if stored % 2 == 0 {
                    let holder = WorkerId::mint(at(1), 1).expect("inside the id range");
                    after.edit_task(1, |task| {
                        task.lease_holder = Some(holder);
                        task.lease_expires_at = Some(at(2_000_000));
                    });
                }
                let enters = later == TaskState::Cancelled && earlier != Some(TaskState::Cancelled);
                let kept = earlier.is_none() || stored <= held;
                let found = i6_h(&before.snapshot(), &after.snapshot());
                let case = format!("{earlier:?} to {later:?}, token {held} to {stored}");
                assert_eq!(found.premises["i6_h"], u64::from(enters), "{case}");
                assert_eq!(
                    found.violations.len(),
                    usize::from(enters && kept),
                    "{case}"
                );
            }
        }
    }

    #[test]
    fn i2_a_holds_over_every_state_pair_and_change() {
        let elsewhere = CompartmentId::of(ScopeId::mint(at(1), 2).expect("inside the id range"));
        for (earlier, later) in OPERATION_STATES
            .into_iter()
            .flat_map(|earlier| OPERATION_STATES.map(|later| (earlier, later)))
        {
            for (change, kept, orphaned) in (0..6)
                .flat_map(|change| [(change, None), (change, Some(MAIL))])
                .flat_map(|(change, kept)| [(change, kept, false), (change, kept, true)])
            {
                let mut before = Fixture::new(1_000);
                before.task(1, TaskState::Running, 1);
                before.task(2, TaskState::Running, 1);
                before.operation(1, MAIL, earlier, kept);
                let mut after = before.clone();
                if orphaned {
                    after.remove(&Key::Task(task_id(1)));
                }
                after.edit_operation(1, MAIL, |operation| {
                    operation.state = later;
                    match change {
                        1 => {
                            operation.payload_hash = ContentHash::of(b"other bytes");
                            operation.scope = ScopeId::mint(at(1), 3).expect("inside the id range");
                        }
                        2 => operation.task = task_id(2),
                        3 => operation.destination = destination(TRACKER),
                        4 => operation.compartment = elsewhere,
                        _ => {}
                    }
                });
                if change == 5 {
                    after.remove(&Key::Operation(operation_id(1, MAIL)));
                }
                let reset =
                    later == OperationState::Intended && earlier != OperationState::Intended;
                let found = i2_a(&before.snapshot(), &after.snapshot());
                let case =
                    format!("{earlier:?} to {later:?}, change {change}, {kept:?}, {orphaned}");
                assert_eq!(found.premises["i2_a"], 1, "{case}");
                assert_eq!(
                    found.violations.len(),
                    usize::from(change > 1 || reset),
                    "{case}"
                );
            }
        }
    }

    #[test]
    fn i6_c_holds_over_every_lease_task_token_and_difference() {
        use OperationState::{Confirmed, Dispatched, Failed, Unknown};
        for (held, stored) in TASK_STATES
            .into_iter()
            .flat_map(|held| (4..=6).map(move |stored| (held, stored)))
        {
            let evidence = [
                (true, Some(MAIL)),
                (true, Some("other")),
                (true, None),
                (false, Some(MAIL)),
            ];
            for (earlier, (sent, kept)) in OPERATION_STATES
                .into_iter()
                .flat_map(|earlier| evidence.map(move |logged| (earlier, logged)))
            {
                let mut before = Fixture::new(1_000);
                if let Some(state) = held {
                    before.task(1, state, stored);
                }
                before.task(2, TaskState::Running, 1);
                before.operation(1, MAIL, earlier, None);
                if sent {
                    before.send(1, MAIL);
                }
                if let Some(kept) = kept {
                    before.write(1, MAIL, kept);
                }
                before.operation(2, TRACKER, Dispatched, None);
                before.wait(7, 1, 5_000, WaitState::Open);
                let answered = |state: &Fixture, task: u128, to: &str, later: OperationState| {
                    let mut after = state.clone();
                    after.edit_operation(task, to, |operation| {
                        operation.state = later;
                        operation.receipt = (later == Confirmed).then(|| receipt(to));
                    });
                    after
                };
                let mut differences = vec![("nothing", before.clone(), true)];
                let mut one_wait = before.clone();
                one_wait.wait(1, 1, 5_000, WaitState::Open);
                let mut two_waits = one_wait.clone();
                two_waits.wait(2, 1, 5_000, WaitState::Open);
                let mut removed = before.clone();
                removed.remove(&Key::Operation(operation_id(1, MAIL)));
                let mut rehashed = answered(&before, 1, MAIL, Confirmed);
                rehashed.edit_operation(1, MAIL, |operation| {
                    operation.payload_hash = ContentHash::of(b"other bytes");
                });
                let mut beside = answered(&before, 1, MAIL, Confirmed);
                beside.wait(1, 1, 5_000, WaitState::Open);
                if held.is_some() {
                    let mut regranted = before.clone();
                    regranted.edit_task(1, |task| {
                        (task.state, task.fencing_token) = (TaskState::Running, token(5));
                    });
                    differences.push(("its task under the lease's token", regranted, false));
                }
                let mut one_event = before.clone();
                one_event.event(1, ("alpha", "a1"), EventStatus::Handled, Some(1), None);
                let mut other_task = before.clone();
                other_task.edit_task(2, |_| {});
                let mut settled = before.clone();
                settled.edit_wait(7, |wait| wait.state = WaitState::Completed);
                let mut requested = before.clone();
                requested.operation(1, TRACKER, OperationState::Intended, None);
                let mut receipted = before.clone();
                receipted.edit_operation(1, MAIL, |operation| {
                    operation.receipt = Some(receipt(MAIL));
                });
                if held.is_none() {
                    let mut granted = before.clone();
                    granted.task(1, TaskState::Running, 5);
                    differences.push(("its task created under the lease's token", granted, false));
                }
                differences.extend([
                    ("a receipt alone", receipted, false),
                    ("a settlement", settled, false),
                    ("a new operation", requested, false),
                    ("an event", one_event, false),
                    ("another task", other_task, false),
                    ("a wait", one_wait, false),
                    ("two waits", two_waits, false),
                    ("its operation removed", removed, false),
                    ("an outcome with other bytes", rehashed, false),
                    ("an outcome beside a wait", beside, false),
                    (
                        "another task's outcome",
                        answered(&before, 2, TRACKER, Confirmed),
                        false,
                    ),
                ]);
                for later in OPERATION_STATES {
                    let exempt = matches!(earlier, Dispatched | Unknown)
                        && matches!(later, Confirmed | Failed | Unknown)
                        && later != earlier
                        && sent
                        && match later {
                            Confirmed => kept == Some(MAIL),
                            Failed => kept.is_none(),
                            _ => true,
                        };
                    differences.push((
                        "its own outcome",
                        answered(&before, 1, MAIL, later),
                        exempt,
                    ));
                    let mut malformed = before.clone();
                    malformed.edit_operation(1, MAIL, |operation| {
                        operation.state = later;
                        operation.receipt = (later != Confirmed).then(|| receipt(MAIL));
                    });
                    differences.push(("its own outcome with the other receipt", malformed, false));
                }
                for (name, after, unjudged) in differences {
                    let found = i6_c(&before.snapshot(), &after.snapshot(), task_id(1), token(5));
                    let expected: &[&str] = match (unjudged, held, stored) {
                        (true, ..) => &[],
                        (false, None, _) | (false, _, 4 | 6) => &["I6.c, I6.d"],
                        (false, Some(TaskState::Cancelled), _) => &["I6.h"],
                        (false, ..) => &[],
                    };
                    let case = format!(
                        "{held:?} token {stored}, {earlier:?}, sent {sent}, kept {kept:?}, {name}: {found:?}"
                    );
                    assert_eq!(found.premises["i6_c"], u64::from(!unjudged), "{case}");
                    let clauses: Vec<_> =
                        found.violations.iter().map(|found| found.clause).collect();
                    assert_eq!(clauses, expected, "{case}");
                }
            }
        }
    }

    #[test]
    fn an_outcome_over_an_operation_that_held_a_receipt_is_judged_by_i6_c() {
        use OperationState::{Confirmed, Dispatched, Failed, Unknown};
        let lease = Concern::Key(Key::Task(task_id(1)));
        for (held, stored, clause) in [
            (TaskState::Running, 4, "I6.c, I6.d"),
            (TaskState::Cancelled, 5, "I6.h"),
        ] {
            for (earlier, later) in [
                (Dispatched, Confirmed),
                (Unknown, Confirmed),
                (Unknown, Failed),
            ] {
                let mut before = Fixture::new(1_000);
                before.task(1, held, stored);
                before.operation(1, MAIL, earlier, Some("first"));
                let mut after = before.clone();
                after.edit_operation(1, MAIL, |operation| {
                    operation.state = later;
                    operation.receipt = (later == Confirmed).then(|| receipt(MAIL));
                });
                let tally = i6_c(&before.snapshot(), &after.snapshot(), task_id(1), token(5));
                assert_violation(&tally, "i6_c", clause, &lease);
                assert_eq!(tally.premise_count("i6_c"), 1, "{earlier:?} to {later:?}");
            }
        }
    }

    #[test]
    fn an_outcome_the_destination_log_contradicts_is_judged_by_i6_c() {
        use OperationState::{Confirmed, Dispatched, Failed, Unknown};
        let lease = Concern::Key(Key::Task(task_id(1)));
        for (held, stored, clause) in [
            (TaskState::Running, 4, Some("I6.c, I6.d")),
            (TaskState::Cancelled, 5, Some("I6.h")),
            (TaskState::Running, 5, None),
        ] {
            for (earlier, later, sent, kept) in [
                (Dispatched, Failed, false, None),
                (Unknown, Failed, false, None),
                (Dispatched, Unknown, false, None),
                (Dispatched, Confirmed, false, Some(MAIL)),
                (Dispatched, Confirmed, true, Some("other")),
                (Unknown, Confirmed, true, Some("other")),
                (Unknown, Confirmed, true, None),
                (Dispatched, Failed, true, Some(MAIL)),
                (Unknown, Failed, true, Some(MAIL)),
            ] {
                let mut before = Fixture::new(1_000);
                before.task(1, held, stored);
                before.operation(1, MAIL, earlier, None);
                if sent {
                    before.send(1, MAIL);
                }
                if let Some(kept) = kept {
                    before.write(1, MAIL, kept);
                }
                let mut after = before.clone();
                after.edit_operation(1, MAIL, |operation| {
                    operation.state = later;
                    operation.receipt = (later == Confirmed).then(|| receipt(MAIL));
                });
                let tally = i6_c(&before.snapshot(), &after.snapshot(), task_id(1), token(5));
                let case = format!("{held:?} token {stored}, {earlier:?} to {later:?}, {kept:?}");
                assert_eq!(tally.premise_count("i6_c"), 1, "{case}: sent {sent}");
                match clause {
                    Some(clause) => assert_violation(&tally, "i6_c", clause, &lease),
                    None => assert!(tally.is_clean(), "{case}: {tally:?}"),
                }
            }
        }
    }

    #[test]
    fn the_step_functions_read_no_record_outside_their_clause() {
        let states = history();
        let waits = only(&states, |key| matches!(key, Key::Wait(_)));
        let tasks = only(&states, |key| matches!(key, Key::Task(_)));
        let operations = only(&states, |key| matches!(key, Key::Operation(_)));
        for step in 0..states.len() - 1 {
            let (before, after) = pair(&states, step);
            let (earlier, later) = pair(&waits, step);
            assert_eq!(i3_c(&earlier, &later), i3_c(&before, &after), "{step}");
            assert_eq!(i3_d(&earlier, &later), i3_d(&before, &after), "{step}");
            let (earlier, later) = pair(&tasks, step);
            assert_eq!(i6_h(&earlier, &later), i6_h(&before, &after), "{step}");
            let (earlier, later) = pair(&operations, step);
            assert_eq!(i2_a(&earlier, &later), i2_a(&before, &after), "{step}");
        }
        let mut edited = waits;
        edited[2].at = 1_999;
        edited[2].edit_wait(1, |_| {});
        let (before, after) = pair(&edited, 1);
        assert_clauses(&check_step(&before, &after), &["I3.c", "I3.d"]);
        let mut edited = tasks;
        edited[3].edit_task(2, |task| task.fencing_token = token(1));
        let (before, after) = pair(&edited, 2);
        assert_only(&check_step(&before, &after), "I6.h");
        let mut edited = operations;
        edited[1].remove(&Key::Operation(operation_id(1, MAIL)));
        let (before, after) = pair(&edited, 0);
        assert_only(&check_step(&before, &after), "I2.a");
    }

    #[test]
    fn a_settled_wait_whose_version_moved_fails_i3_c() {
        let mut states = history();
        states[2].edit_wait(1, |_| {});
        let (before, after) = pair(&states, 1);
        let wait = Concern::Key(Key::Wait(correlation(1)));
        assert_violation(&i3_c(&before, &after), "i3_c", "I3.c", &wait);
        assert_only(&check_step(&before, &after), "I3.c");
    }

    #[test]
    fn a_settled_wait_that_the_later_state_lacks_fails_i3_c() {
        let mut states = history();
        states[2].remove(&Key::Wait(correlation(1)));
        let (before, after) = pair(&states, 1);
        let wait = Concern::Key(Key::Wait(correlation(1)));
        assert_violation(&i3_c(&before, &after), "i3_c", "I3.c", &wait);
        assert_only(&check_step(&before, &after), "I3.c");
    }

    #[test]
    fn a_settled_wait_late_in_key_order_is_held_by_i3_c_and_counts_no_timeout() {
        let mut states = history();
        for state in &mut states[2..4] {
            state.wait(9, 1, 500, WaitState::Cancelled);
        }
        states[3].edit_wait(9, |wait| wait.state = WaitState::TimedOut);
        let (before, after) = pair(&states, 2);
        let wait = Concern::Key(Key::Wait(correlation(9)));
        let tally = check_step(&before, &after);
        assert_violation(&tally, "i3_c", "I3.c", &wait);
        assert_eq!(tally.premise_count("i3_d"), 0, "wait 9 was settled before");
    }

    #[test]
    fn check_step_reports_in_the_order_of_its_functions() {
        let mut states = history();
        states[2].at = 1_999;
        states[2].edit_wait(1, |_| {});
        states[2].edit_task(2, |task| task.state = TaskState::Cancelled);
        states[2].remove(&Key::Operation(operation_id(1, MAIL)));
        let (before, after) = pair(&states, 1);
        let tally = check_step(&before, &after);
        assert_eq!(
            functions(&tally),
            ["i3_c", "i3_d", "i6_h", "i2_a"],
            "{tally:?}"
        );
    }

    #[test]
    fn a_timeout_before_the_deadline_fails_i3_d() {
        let mut early = history();
        early[2].at = 1_999;
        let mut stored_early = history();
        stored_early[2].wait(4, 1, 3_000, WaitState::TimedOut);
        let mut lowered = history();
        lowered[2].at = 1_999;
        lowered[2].edit_wait(2, |wait| wait.deadline = at(1_999));
        for (states, premises, wait) in [(early, 1, 2), (stored_early, 2, 4), (lowered, 1, 2)] {
            let (before, after) = pair(&states, 1);
            let tally = i3_d(&before, &after);
            let wait = Concern::Key(Key::Wait(correlation(wait)));
            assert_violation(&tally, "i3_d", "I3.d", &wait);
            assert_eq!(tally.premise_count("i3_d"), premises);
            assert_only(&check_step(&before, &after), "I3.d");
        }
    }

    #[test]
    fn a_timeout_after_its_deadline_passes_i3_d() {
        let mut states = history();
        states[2].at = 2_001;
        let (before, after) = pair(&states, 1);
        let tally = check_step(&before, &after);
        assert!(tally.is_clean(), "{tally:?}");
        assert_eq!(tally.premise_count("i3_d"), 1);
    }

    #[test]
    fn a_cancel_that_keeps_or_lowers_the_token_fails_i6_h() {
        for (held, holder_kept) in [(1, false), (0, false), (1, true)] {
            let mut states = history();
            if holder_kept {
                states[3] = states[2].clone();
                states[3].edit_task(2, |task| task.state = TaskState::Cancelled);
            }
            states[3].edit_task(2, |task| task.fencing_token = token(held));
            let (before, after) = pair(&states, 2);
            let task = Concern::Key(Key::Task(task_id(2)));
            assert_violation(&i6_h(&before, &after), "i6_h", "I6.h", &task);
            assert_only(&check_step(&before, &after), "I6.h");
        }
    }

    #[test]
    fn a_cancel_of_a_task_that_is_not_running_is_judged_by_i6_h() {
        for from in [TaskState::Pending, TaskState::Waiting, TaskState::Done] {
            for (raised, clean) in [(1, false), (2, true), (4, true)] {
                let mut states = history();
                states[2].task(5, from, 1);
                states[3].task(5, TaskState::Cancelled, raised);
                let (before, after) = pair(&states, 2);
                let tally = i6_h(&before, &after);
                assert_eq!(tally.premise_count("i6_h"), 2, "{from:?}");
                if clean {
                    assert!(tally.is_clean(), "{from:?}: {tally:?}");
                } else {
                    let task = Concern::Key(Key::Task(task_id(5)));
                    assert_violation(&tally, "i6_h", "I6.h", &task);
                }
            }
        }
    }

    #[test]
    fn a_task_first_stored_as_cancelled_fails_i6_h() {
        for stored in [0, 3] {
            let mut states = history();
            states[1].task(7, TaskState::Cancelled, stored);
            let (before, after) = pair(&states, 0);
            let tally = i6_h(&before, &after);
            let task = Concern::Key(Key::Task(task_id(7)));
            assert_violation(&tally, "i6_h", "I6.h", &task);
            assert_eq!(tally.premise_count("i6_h"), 1);
            assert_only(&check_step(&before, &after), "I6.h");
        }
    }

    #[test]
    fn swapped_moved_or_removed_operation_ids_fail_i2_a() {
        let mut swapped = history();
        swapped[1].edit_operation(2, TRACKER, |operation| {
            operation.destination = destination(MAIL)
        });
        swapped[1].edit_operation(1, MAIL, |operation| {
            operation.destination = destination(TRACKER)
        });
        let mut moved = history();
        moved[1].edit_operation(1, MAIL, |operation| operation.task = task_id(2));
        let mut removed = history();
        removed[1].remove(&Key::Operation(operation_id(1, MAIL)));
        let mut recompartmented = history();
        recompartmented[1].edit_operation(1, MAIL, |operation| {
            let scope = ScopeId::mint(at(1), 2).expect("a millisecond inside the id range");
            operation.compartment = CompartmentId::of(scope);
        });
        let twice = ["I2.a", "I2.a"];
        for (states, clauses) in [
            (swapped.clone(), &twice[..]),
            (moved, &twice[..1]),
            (removed.clone(), &twice[..1]),
            (recompartmented, &twice[..1]),
        ] {
            let (before, after) = pair(&states, 0);
            assert_clauses(&i2_a(&before, &after), clauses);
            assert_clauses(&check_step(&before, &after), clauses);
        }
        let (before, after) = pair(&removed, 0);
        let gone = Concern::Key(Key::Operation(operation_id(1, MAIL)));
        assert_violation(&i2_a(&before, &after), "i2_a", "I2.a", &gone);
        let (before, after) = pair(&swapped, 0);
        let tally = i2_a(&before, &after);
        let mut ids = [operation_id(1, MAIL), operation_id(2, TRACKER)];
        ids.sort();
        let both = ids.map(|id| Concern::Key(Key::Operation(id)));
        let concerns: Vec<_> = tally
            .violations
            .into_iter()
            .map(|found| found.concern)
            .collect();
        assert_eq!(concerns, both);
    }

    fn serving(states: &mut Fixture, tasks: &[u128], serves: Serves) {
        for task in tasks {
            states.edit_task(*task, |held| held.serves = serves);
        }
    }

    #[test]
    fn an_intended_operation_passes_between_tasks_of_one_finding() {
        let first = transfer_start();
        let mut second = first.clone();
        second.edit_operation(2, "audit", |operation| {
            operation.task = task_id(3);
            operation.scope = ScopeId::mint(at(1), 3).expect("a millisecond inside the id range");
            operation.payload_hash = ContentHash::of(b"a new wording");
        });
        let (before, after) = (first.snapshot(), second.snapshot());
        let tally = check_step(&before, &after);
        assert!(tally.is_clean(), "{tally:?}");
        let mut giver_rewritten = second.clone();
        giver_rewritten.edit_task(2, |task| task.serves = Serves::Goal);
        let tally = check_step(&before, &giver_rewritten.snapshot());
        let kept = Concern::Key(Key::Operation(operation_id(2, TRACKER)));
        assert_violation(&tally, "i2_a", "I2.a", &kept);
        for (giver, taker) in TASK_STATES.into_iter().flatten().flat_map(|giver| {
            let takers = TASK_STATES.into_iter().flatten();
            takers.map(move |taker| (giver, taker))
        }) {
            let (mut earlier, mut later) = (first.clone(), second.clone());
            for state in [&mut earlier, &mut later] {
                state.edit_task(2, |task| task.state = giver);
                state.edit_task(3, |task| task.state = taker);
            }
            let tally = i2_a(&earlier.snapshot(), &later.snapshot());
            assert!(tally.is_clean(), "{giver:?} to {taker:?}: {tally:?}");
        }
        let elsewhere =
            CompartmentId::of(ScopeId::mint(at(1), 2).expect("a millisecond inside the id range"));
        let other =
            Serves::Finding(SubjectId::mint(at(1), 2).expect("a millisecond inside the id range"));
        let moved = |state: &Fixture| {
            let mut later = state.clone();
            later.edit_operation(2, "audit", |operation| operation.task = task_id(3));
            later
        };
        let mut cases = Vec::new();
        let mut goal = first.clone();
        serving(&mut goal, &[2, 3], Serves::Goal);
        cases.push((goal.clone(), moved(&goal)));
        let mut other_finding = first.clone();
        serving(&mut other_finding, &[3], other);
        cases.push((other_finding.clone(), moved(&other_finding)));
        let mut recipient_moved = first.clone();
        recipient_moved.edit_task(3, |task| task.compartment = elsewhere);
        cases.push((recipient_moved.clone(), moved(&recipient_moved)));
        let mut giver_moved = first.clone();
        giver_moved.edit_task(2, |task| task.compartment = elsewhere);
        cases.push((giver_moved.clone(), moved(&giver_moved)));
        let mut operation_moved = first.clone();
        operation_moved.edit_operation(2, "audit", |operation| operation.compartment = elsewhere);
        cases.push((operation_moved.clone(), moved(&operation_moved)));
        let mut rewritten = moved(&first);
        rewritten.edit_task(3, |task| task.serves = other);
        cases.push((first.clone(), rewritten));
        let mut recompartmented = moved(&first);
        recompartmented.edit_task(3, |task| task.compartment = elsewhere);
        cases.push((first.clone(), recompartmented));
        let tracker = Key::Operation(operation_id(2, TRACKER));
        let (mut giver_goal, mut giver_finding) = (first.clone(), moved(&first));
        giver_goal.edit_task(2, |task| task.serves = Serves::Goal);
        giver_goal.remove(&tracker);
        giver_finding.remove(&tracker);
        cases.push((giver_goal, giver_finding));
        let mut absent = first.clone();
        absent.remove(&Key::Task(task_id(3)));
        let mut created = moved(&first);
        created.edit_task(3, |_| {});
        cases.push((absent, created));
        for edit in [
            (|task: &mut Task| task.serves = Serves::Goal) as fn(&mut Task),
            |task: &mut Task| {
                let scope = ScopeId::mint(at(1), 2).expect("a millisecond inside the id range");
                task.compartment = CompartmentId::of(scope);
            },
        ] {
            let mut unqualified = first.clone();
            unqualified.edit_task(3, edit);
            let (before, after) = (unqualified.snapshot(), moved(&first).snapshot());
            let concern = Concern::Key(Key::Operation(audit_id()));
            assert_violation(&check_step(&before, &after), "i2_a", "I2.a", &concern);
        }
        for (from, to) in [
            (OperationState::Intended, OperationState::Dispatched),
            (OperationState::Dispatched, OperationState::Intended),
            (OperationState::Dispatched, OperationState::Dispatched),
        ] {
            let mut earlier = first.clone();
            earlier.edit_operation(2, "audit", |operation| operation.state = from);
            let mut later = moved(&earlier);
            later.edit_operation(2, "audit", |operation| operation.state = to);
            cases.push((earlier, later));
        }
        let concern = Concern::Key(Key::Operation(audit_id()));
        for (index, (before, after)) in cases.iter().enumerate() {
            let tally = i2_a(&before.snapshot(), &after.snapshot());
            assert_eq!(tally.violations.len(), 1, "case {index}: {tally:?}");
            assert_violation(&tally, "i2_a", "I2.a", &concern);
            let tally = check_step(&before.snapshot(), &after.snapshot());
            assert_violation(&tally, "i2_a", "I2.a", &concern);
        }
    }

    fn transfer_start() -> Fixture {
        let subject = SubjectId::mint(at(1), 1).expect("a millisecond inside the id range");
        let mut first = history().swap_remove(0);
        first.task(3, TaskState::Running, 1);
        serving(&mut first, &[2, 3], Serves::Finding(subject));
        first.operation(2, "audit", OperationState::Intended, None);
        first
    }

    fn audit_id() -> OperationId {
        operation_id(2, "audit")
    }

    #[test]
    fn a_kept_operation_whose_owner_changes_its_finding_or_compartment_fails_i2_a() {
        let first = history().swap_remove(0);
        let subject = SubjectId::mint(at(1), 1).expect("a millisecond inside the id range");
        let mut rewritten = first.clone();
        rewritten.edit_task(1, |task| task.serves = Serves::Finding(subject));
        let mut recompartmented = first.clone();
        recompartmented.edit_task(1, |task| {
            let scope = ScopeId::mint(at(1), 2).expect("a millisecond inside the id range");
            task.compartment = CompartmentId::of(scope);
        });
        let concern = Concern::Key(Key::Operation(operation_id(1, MAIL)));
        for later in [rewritten, recompartmented] {
            let (before, after) = (first.snapshot(), later.snapshot());
            assert_violation(&i2_a(&before, &after), "i2_a", "I2.a", &concern);
            assert_only(&check_step(&before, &after), "I2.a");
        }
    }

    #[test]
    fn a_return_to_intended_fails_i2_a() {
        for from in [
            OperationState::Dispatched,
            OperationState::Unknown,
            OperationState::Confirmed,
            OperationState::Failed,
        ] {
            let mut earlier = transfer_start();
            earlier.edit_operation(2, "audit", |operation| operation.state = from);
            let mut later = earlier.clone();
            later.edit_operation(2, "audit", |operation| {
                operation.state = OperationState::Intended;
            });
            let (before, after) = (earlier.snapshot(), later.snapshot());
            let concern = Concern::Key(Key::Operation(audit_id()));
            assert_violation(&i2_a(&before, &after), "i2_a", "I2.a", &concern);
            assert_only(&check_step(&before, &after), "I2.a");
        }
    }

    #[test]
    fn a_new_id_beside_a_kept_one_passes_i2_a() {
        let mut states = history();
        states[1].operation(5, TRACKER, OperationState::Intended, None);
        states[1].edit_operation(5, TRACKER, |operation| operation.task = task_id(2));
        let (before, after) = pair(&states, 0);
        assert!(check_step(&before, &after).is_clean());
    }

    #[test]
    fn a_difference_under_a_token_one_behind_or_an_unstored_task_fails_i6_c() {
        let mut several = history();
        several[1].wait(4, 1, 5_000, WaitState::Open);
        let lone = only(&history(), |key| {
            *key == Key::Task(task_id(1)) || matches!(key, Key::Wait(_))
        });
        for states in [history(), several, lone] {
            let (before, after) = pair(&states, 0);
            for (task, held) in [(1, 0), (1, 2), (9, 1)] {
                let tally = i6_c(&before, &after, task_id(task), token(held));
                let lease = Concern::Key(Key::Task(task_id(task)));
                assert_violation(&tally, "i6_c", "I6.c, I6.d", &lease);
                assert_eq!(tally.premise_count("i6_c"), 1);
            }
            let tally = i6_c(&before, &after, task_id(1), token(1));
            assert!(tally.is_clean(), "{tally:?}");
            assert_eq!(tally.premise_count("i6_c"), 1);
        }
    }

    #[test]
    fn i6_c_reads_the_token_and_the_state_before_the_difference() {
        let lease = Concern::Key(Key::Task(task_id(1)));
        let mut restored = history();
        restored[0].edit_task(1, |task| task.fencing_token = token(2));
        let (before, after) = pair(&restored, 0);
        let tally = i6_c(&before, &after, task_id(1), token(1));
        assert_violation(&tally, "i6_c", "I6.c, I6.d", &lease);
        let mut revived = history();
        revived[0].edit_task(1, |task| task.state = TaskState::Cancelled);
        let (before, after) = pair(&revived, 0);
        let tally = i6_c(&before, &after, task_id(1), token(1));
        assert_violation(&tally, "i6_c", "I6.h", &lease);
        for change in [
            (|task: &mut Task| task.fencing_token = token(2)) as fn(&mut Task),
            |task: &mut Task| task.state = TaskState::Cancelled,
        ] {
            let mut states = history();
            states[1].edit_task(1, change);
            let (before, after) = pair(&states, 0);
            let tally = i6_c(&before, &after, task_id(1), token(1));
            assert!(tally.is_clean(), "{tally:?}");
            assert_eq!(tally.premise_count("i6_c"), 1);
        }
    }

    #[test]
    fn a_difference_on_a_task_in_any_state_but_cancelled_passes_i6_c() {
        for held in [TaskState::Pending, TaskState::Waiting, TaskState::Done] {
            let mut states = history();
            for state in &mut states[..2] {
                state.edit_task(1, |task| task.state = held);
            }
            let (before, after) = pair(&states, 0);
            let tally = i6_c(&before, &after, task_id(1), token(1));
            assert!(tally.is_clean(), "{held:?}: {tally:?}");
            assert_eq!(tally.premise_count("i6_c"), 1);
        }
    }

    #[test]
    fn a_stale_lease_on_a_cancelled_task_reports_the_token_clause_alone() {
        let mut states = history();
        for state in &mut states[..2] {
            state.edit_task(1, |task| task.state = TaskState::Cancelled);
        }
        let (before, after) = pair(&states, 0);
        let lease = Concern::Key(Key::Task(task_id(1)));
        let tally = i6_c(&before, &after, task_id(1), token(0));
        assert_violation(&tally, "i6_c", "I6.c, I6.d", &lease);
    }

    #[test]
    fn an_outcome_on_another_tasks_operation_is_judged_by_i6_c() {
        let states = snapshots();
        let (before, after) = (&states[3], &states[4]);
        let tally = i6_c(before, after, task_id(1), token(0));
        assert_only(&tally, "I6.c, I6.d");
        assert_eq!(tally.premise_count("i6_c"), 1);
        let mut cancelled = history();
        for state in &mut cancelled[3..5] {
            state.edit_task(1, |task| task.state = TaskState::Cancelled);
        }
        let (before, after) = pair(&cancelled, 3);
        assert_only(&i6_c(&before, &after, task_id(1), token(1)), "I6.h");
    }

    #[test]
    fn a_lone_outcome_of_the_lease_task_is_exempt_from_i6_c() {
        let states = history();
        let outcome = |earlier: &Fixture, task: u128, to: &str, state: OperationState| {
            let mut later = earlier.clone();
            later.edit_operation(task, to, |operation| operation.state = state);
            later
        };
        let unwritten = |step: usize, to: &str| {
            let mut state = states[step].clone();
            let log = state.held.get_mut(&destination(to));
            log.expect("the history logs the destination").0.clear();
            state
        };
        let unknown = outcome(&states[3], 2, TRACKER, OperationState::Unknown);
        let (sent_tracker, sent_mail) = (unwritten(3, TRACKER), unwritten(4, MAIL));
        let refused = outcome(&sent_tracker, 2, TRACKER, OperationState::Failed);
        let failed = outcome(&sent_mail, 1, MAIL, OperationState::Failed);
        for (case, (earlier, later, task, held)) in [
            (&states[3], unknown, 2, 1),
            (&sent_tracker, refused, 2, 1),
            (&sent_mail, failed, 1, 0),
            (&states[0], states[0].clone(), 1, 0),
            (&states[3], states[4].clone(), 2, 2),
            (&states[3], states[4].clone(), 2, 1),
            (&states[4], states[5].clone(), 1, 0),
        ]
        .into_iter()
        .enumerate()
        {
            let before = earlier.snapshot();
            let tally = i6_c(&before, &later.snapshot(), task_id(task), token(held));
            assert!(tally.is_clean(), "case {case}: {tally:?}");
            assert_eq!(tally.premise_count("i6_c"), 0, "case {case}");
        }
    }

    fn entry(n: u128, task: u128, names: &[OperationId]) -> Record {
        let scope = ScopeId::mint(at(1), 1).expect("a millisecond inside the id range");
        let mut entry = TraceEntry::new(
            TraceId::mint(at(1), n).expect("a millisecond inside the id range"),
            task_id(task),
            RunId::mint(at(1), 1).expect("a millisecond inside the id range"),
            TraceKind::new("receipt").expect("a valid label"),
            PayloadRef::Stored(ContentHash::of(b"trace")),
            Cost::from_billionths(0),
            scope,
            CompartmentId::of(scope),
            at(1),
        );
        entry.inputs = names.iter().copied().map(Key::Operation).collect();
        Record::TraceEntry(entry)
    }

    fn error(n: u128, names: &[OperationId]) -> Record {
        let Record::TraceEntry(mut error) = entry(n, 2, names) else {
            unreachable!("the builder makes a trace entry")
        };
        error.kind = TraceKind::new("error").expect("a valid label");
        error.cause = Cause::By(Key::Task(task_id(2)));
        error.inputs.insert(0, Key::Task(task_id(2)));
        let code = FaultCode::new("lost-response").expect("a short code");
        error.outcome = Some(Outcome::failed(FaultClass::UnknownOutcome, code));
        let scope = ScopeId::mint(at(2), 2).expect("a millisecond inside the id range");
        (error.scope, error.compartment) = (scope, CompartmentId::of(scope));
        error.run = RunId::mint(at(2), 2).expect("a millisecond inside the id range");
        error.payload_ref = PayloadRef::Stored(ContentHash::of(b"error"));
        error.cost = Cost::from_billionths(1);
        (error.created_at, error.started_at, error.ended_at) = (at(2), Some(at(2)), Some(at(3)));
        error.trace = Some(error.id);
        error.model_version = Some(ModelVersion::new("model-7").expect("a short version"));
        error.instruction_version = Some(InstructionVersion::new("v3").expect("a short version"));
        let name = ComponentName::new("kernel").expect("a short name");
        let version = ComponentVersion::new("0.1.0").expect("a short version");
        error.component = Some(Component::new(name, version));
        Record::TraceEntry(error)
    }

    fn answer(state: &mut Fixture, outcome: OperationState) {
        state.edit_operation(2, TRACKER, |operation| {
            (operation.state, operation.receipt) = (outcome, None);
        });
    }

    fn unwrite(state: &mut Fixture) {
        let log = state.held.get_mut(&destination(TRACKER));
        log.expect("the history logs the tracker").0.clear();
    }

    fn dispatch(before: &mut Fixture, after: &mut Fixture, task: u128, to: &str) {
        for state in [before, after] {
            state.operation(task, to, OperationState::Dispatched, None);
            state.send(task, to);
            state.write(task, to, to);
        }
    }

    fn kinds_the_fixture_leaves_out() -> [Record; 7] {
        use crate::records::{Connection, ConnectionId, ConnectorName, ConnectorVersion};
        let minted = "a millisecond inside the id range";
        let (scope, made) = (ScopeId::mint(at(1), 3).expect(minted), at(1));
        let within = CompartmentId::of(scope);
        let run = RunId::mint(made, 1).expect(minted);
        let subject = SubjectId::mint(made, 1).expect(minted);
        let budget = Budget::capped_at(Cost::from_billionths(0));
        let finding = SubjectKind::new("finding").expect("a valid label");
        let caused = LinkKind::new("caused_by").expect("a valid label");
        let said = Statement::new("The login test fails.").expect("a short statement");
        let link = LinkId::mint(made, 1).expect(minted);
        let claim = ClaimId::mint(made, 1).expect(minted);
        let note = NoteId::mint(made, 1).expect(minted);
        let (body, from) = (ContentHash::of(b"note"), Origin::Extractor);
        let intake = ConnectionId::new("intake").expect("a valid label");
        let spool = ConnectorName::new("intake-spool").expect("a valid label");
        let one = ConnectorVersion::new("1").expect("a valid label");
        [
            Record::Scope(Scope::new(scope, Authority::empty(), budget, within, made)),
            Record::Subject(Subject::new(subject, finding, scope, within, made)),
            Record::Link(Link::new(
                link, subject, subject, caused, from, scope, within, made,
            )),
            Record::Claim(Claim::new(
                claim, subject, said, run, false, scope, within, made,
            )),
            Record::Note(Note::new(note, body, scope, within, made)),
            Record::Spend(Spend::new(scope, within, made)),
            Record::Connection(Connection::new(
                intake, spool, one, body, scope, within, made,
            )),
        ]
    }

    type Edit<'a> = dyn Fn(&mut Fixture, &mut Fixture) + 'a;

    fn late_outcome(change: &Edit<'_>) -> Tally {
        let states = history();
        let (mut before, mut after) = (states[3].clone(), states[4].clone());
        change(&mut before, &mut after);
        i6_c(&before.snapshot(), &after.snapshot(), task_id(2), token(1))
    }

    #[test]
    fn a_late_outcome_beside_new_entries_of_its_task_that_name_it_is_exempt_from_i6_c() {
        let (tracker, mail) = (operation_id(2, TRACKER), operation_id(1, MAIL));
        let answers: [(&str, &Edit<'_>); 8] = [
            ("a receipt with two new entries", &|_, after| {
                after.put(entry(1, 2, &[tracker]));
                after.put(error(2, &[tracker]));
            }),
            ("a receipt with three entries", &|_, after| {
                after.put(entry(1, 2, &[tracker]));
                after.put(entry(2, 2, &[mail, tracker]));
                after.put(entry(3, 2, &[tracker, mail]));
            }),
            ("a receipt beside an older entry", &|before, after| {
                before.put(entry(1, 2, &[tracker]));
                after.put(entry(1, 2, &[tracker]));
                after.put(entry(2, 2, &[tracker]));
            }),
            ("a receipt with forty entries", &|_, after| {
                for n in 1..=40 {
                    after.put(entry(n, 2, &[mail, tracker, mail]));
                }
            }),
            ("a receipt beside a new entry at version 2", &|_, after| {
                after.put(entry(1, 2, &[tracker]));
                after.put(entry(1, 2, &[tracker]));
            }),
            ("a mail receipt beside its entry", &|before, after| {
                after.clone_from(before);
                dispatch(before, after, 2, MAIL);
                confirm(after, 2, MAIL);
                after.put(entry(1, 2, &[operation_id(2, MAIL)]));
            }),
            ("a lost reply", &|_, after| {
                answer(after, OperationState::Unknown);
                after.put(error(1, &[tracker]));
            }),
            ("a refusal", &|before, after| {
                unwrite(before);
                answer(after, OperationState::Failed);
                after.put(error(1, &[tracker]));
            }),
        ];
        for (case, change) in answers {
            let tally = late_outcome(change);
            assert!(tally.is_clean(), "{case}: {tally:?}");
            assert_eq!(tally.premises["i6_c"], 0, "{case}");
        }
    }

    #[test]
    fn a_late_outcome_beside_any_other_change_is_judged_by_i6_c() {
        let (tracker, other) = (operation_id(2, TRACKER), operation_id(2, MAIL));
        let lease = Concern::Key(Key::Task(task_id(2)));
        let expected = [Violation::new("i6_c", "I6.c, I6.d", lease)];
        let changes: [(&str, &Edit<'_>); 20] = [
            (
                "a lone entry naming the other operation",
                &|before, after| {
                    dispatch(before, after, 2, MAIL);
                    after.put(entry(1, 2, &[other]));
                },
            ),
            ("its entry beside a mismatched receipt", &|_, after| {
                after.edit_operation(2, TRACKER, |operation| {
                    operation.receipt = Some(receipt("other"));
                });
                after.put(entry(1, 2, &[tracker]));
            }),
            ("its entry put again", &|before, after| {
                before.put(entry(1, 2, &[tracker]));
                after.put(entry(1, 2, &[tracker]));
                after.put(entry(1, 2, &[tracker]));
            }),
            ("another task's entry", &|_, after| {
                after.put(entry(1, 2, &[tracker]));
                after.put(entry(2, 1, &[tracker]));
            }),
            ("an entry that names none", &|_, after| {
                after.put(entry(1, 2, &[]));
            }),
            ("its entry dropped", &|before, _| {
                before.put(entry(1, 2, &[tracker]));
            }),
            ("an entry of another operation", &|before, after| {
                before.operation(2, MAIL, OperationState::Dispatched, None);
                after.operation(2, MAIL, OperationState::Dispatched, None);
                after.put(entry(1, 2, &[other]));
                after.put(entry(2, 2, &[tracker]));
            }),
            ("its entry beside a wait", &|_, after| {
                after.put(entry(1, 2, &[tracker]));
                after.edit_wait(3, |_| {});
            }),
            ("its entry beside a second outcome", &|_, after| {
                after.put(entry(1, 2, &[tracker]));
                confirm(after, 1, MAIL);
            }),
            ("its entry alone", &|before, after| {
                after.clone_from(before);
                after.put(entry(1, 2, &[tracker]));
            }),
            ("its entry beside an unheld receipt", &|before, after| {
                unwrite(before);
                after.put(entry(1, 2, &[tracker]));
            }),
            ("its entry beside other bytes", &|_, after| {
                after.edit_operation(2, TRACKER, |operation| {
                    operation.payload_hash = ContentHash::of(b"other bytes");
                });
                after.put(entry(1, 2, &[tracker]));
            }),
            ("its entry beside an earlier receipt", &|before, after| {
                before.edit_operation(2, TRACKER, |operation| {
                    operation.receipt = Some(receipt(TRACKER));
                });
                after.clone_from(before);
                confirm(after, 2, TRACKER);
                after.put(entry(1, 2, &[tracker]));
            }),
            ("its entry rewritten", &|before, after| {
                before.put(entry(1, 2, &[]));
                after.put(entry(1, 2, &[]));
                after.put(entry(1, 2, &[tracker]));
            }),
            ("its entry beside a new mail operation", &|_, after| {
                after.put(entry(1, 2, &[tracker]));
                after.operation(2, MAIL, OperationState::Intended, None);
            }),
            ("a mail outcome beside a new tracker", &|before, after| {
                dispatch(before, after, 2, MAIL);
                before.remove(&Key::Operation(tracker));
                confirm(after, 2, MAIL);
                after.put(entry(1, 2, &[other]));
            }),
            ("an entry of two outcomes of its task", &|before, after| {
                dispatch(before, after, 2, MAIL);
                confirm(after, 2, MAIL);
                after.put(entry(1, 2, &[tracker, other]));
            }),
            ("its entry beside its task", &|_, after| {
                after.put(entry(1, 2, &[tracker]));
                after.edit_task(2, |_| {});
            }),
            ("its entry beside a new event", &|_, after| {
                after.put(entry(1, 2, &[tracker]));
                after.event(1, ("alpha", "a1"), EventStatus::Handled, Some(2), None);
            }),
            ("its entry beside a new cursor", &|_, after| {
                after.put(entry(1, 2, &[tracker]));
                after.cursor("alpha", 1, None, None);
            }),
        ];
        for (case, change) in changes {
            let tally = late_outcome(change);
            assert_eq!(tally.violations, expected, "{case}");
            assert_eq!(tally.premise_count("i6_c"), 1, "{case}");
        }
        for other in kinds_the_fixture_leaves_out() {
            let case = format!("its entry beside a new {:?}", other.kind());
            let tally = late_outcome(&|_, after| {
                after.put(entry(1, 2, &[tracker]));
                after.put(other.clone());
            });
            assert_eq!(tally.violations, expected, "{case}");
            assert_eq!(tally.premise_count("i6_c"), 1, "{case}");
        }
    }

    #[test]
    fn i6_c_holds_over_every_operation_change_lease_and_entry_beside_it() {
        let (states, tracker) = (history(), operation_id(2, TRACKER));
        let others: [(&str, &Edit<'_>); 4] = [
            ("another task's entry", &|_, after| {
                after.put(entry(1, 1, &[tracker]));
            }),
            ("an entry that names its task alone", &|_, after| {
                after.put(error(1, &[]));
            }),
            ("its entry put again", &|before, after| {
                before.put(entry(1, 2, &[tracker]));
                after.put(entry(1, 2, &[tracker]));
                after.put(entry(1, 2, &[tracker]));
            }),
            ("its entry dropped", &|before, _| {
                before.put(entry(1, 2, &[tracker]));
            }),
        ];
        let leases = [
            (2, 1, Some("I6.c, I6.d")),
            (2, 2, Some("I6.h")),
            (1, 0, Some("I6.c, I6.d")),
            (1, 1, None),
        ];
        let mut exempt = 0;
        for (earlier, later) in OPERATION_STATES
            .into_iter()
            .flat_map(|earlier| OPERATION_STATES.map(move |later| (earlier, later)))
        {
            for bits in 0..8 {
                let [kept, sent, held] = [1, 2, 4].map(|bit| bits & bit != 0);
                let mut before = states[3].clone();
                before.edit_operation(2, TRACKER, |operation| operation.state = earlier);
                let log = before.held.get_mut(&destination(TRACKER));
                let (writes, sends) = log.expect("the history logs the tracker");
                if !held {
                    writes.clear();
                }
                if !sent {
                    sends.clear();
                }
                let mut alone = before.clone();
                alone.edit_operation(2, TRACKER, |operation| {
                    operation.state = later;
                    operation.receipt = kept.then(|| receipt(TRACKER));
                });
                let mut beside = alone.clone();
                beside.put(entry(1, 2, &[tracker]));
                let refused = others.map(|(other, change)| {
                    let (mut before, mut after) = (before.clone(), alone.clone());
                    change(&mut before, &mut after);
                    (other, before.snapshot(), after.snapshot())
                });
                let (before, alone, beside) =
                    (before.snapshot(), alone.snapshot(), beside.snapshot());
                for (task, fencing, clause) in leases {
                    let case = (earlier, later, kept, sent, held, task, fencing);
                    let (task, fencing) = (task_id(task), token(fencing));
                    let concern = Concern::Key(Key::Task(task));
                    let fence: Vec<_> = clause
                        .map(|clause| Violation::new("i6_c", clause, concern))
                        .into_iter()
                        .collect();
                    let judged = i6_c(&before, &alone, task, fencing);
                    let exempted = judged.premises["i6_c"] == 0;
                    let expected = if exempted { Vec::new() } else { fence.clone() };
                    assert_eq!(judged.violations, expected, "{case:?}");
                    assert_eq!(i6_c(&before, &beside, task, fencing), judged, "{case:?}");
                    for (other, before, after) in &refused {
                        let tally = i6_c(before, after, task, fencing);
                        assert_eq!(tally.violations, fence, "{case:?} beside {other}");
                        assert_eq!(tally.premises["i6_c"], 1, "{case:?} beside {other}");
                    }
                    exempt += u32::from(exempted);
                }
            }
        }
        assert_eq!(
            exempt, 12,
            "under each of task 2's two tokens: a receipt and a refusal from each of two states, and a \
             lost reply with and without a held write"
        );
    }

    #[test]
    fn a_difference_past_the_lease_expiry_without_a_takeover_passes_i6_c() {
        for earlier in [1_000, 2_000_000] {
            let mut states = history();
            (states[0].at, states[1].at) = (earlier, 2_000_000);
            let (before, after) = pair(&states, 0);
            let tally = i6_c(&before, &after, task_id(1), token(1));
            assert!(tally.is_clean(), "{tally:?}");
            assert_eq!(tally.premise_count("i6_c"), 1);
        }
    }

    #[test]
    fn an_operation_change_that_records_no_answer_is_judged_by_i6_c() {
        let states = history();
        let mut marked = states[3].clone();
        marked.operation(2, "audit", OperationState::Intended, None);
        let mut marked_after = marked.clone();
        marked_after.edit_operation(2, "audit", |operation| {
            operation.state = OperationState::Dispatched;
        });
        let mut put_again = states[3].clone();
        put_again.edit_operation(2, TRACKER, |_| {});
        let mut rehashed = states[4].clone();
        rehashed.edit_operation(2, TRACKER, |operation| {
            operation.payload_hash = ContentHash::of(b"other bytes");
        });
        let mut resent = states[4].clone();
        resent.edit_operation(1, MAIL, |operation| {
            operation.state = OperationState::Dispatched;
        });
        let mut unsent = marked.clone();
        unsent.edit_operation(2, "audit", |operation| {
            operation.state = OperationState::Confirmed;
        });
        let mut unknown_again = states[4].clone();
        unknown_again.edit_operation(1, MAIL, |_| {});
        let moved = |earlier: &Fixture, task: u128, to: &str, state: OperationState| {
            let mut later = earlier.clone();
            later.edit_operation(task, to, |operation| operation.state = state);
            later
        };
        let refused = moved(&states[3], 2, TRACKER, OperationState::Failed);
        let (confirmed, failed) = (OperationState::Confirmed, OperationState::Failed);
        let (unknown, intended) = (OperationState::Unknown, OperationState::Intended);
        let mut removed = states[3].clone();
        removed.remove(&Key::Operation(operation_id(2, TRACKER)));
        let later = [
            removed,
            moved(&states[4], 2, TRACKER, failed),
            moved(&states[4], 2, TRACKER, unknown),
            moved(&refused, 2, TRACKER, confirmed),
            moved(&refused, 2, TRACKER, unknown),
            moved(&states[3], 2, TRACKER, intended),
            moved(&states[4], 1, MAIL, intended),
        ];
        for (before, after, task) in [
            (&marked, &marked_after, 2),
            (&marked, &unsent, 2),
            (&states[3], &put_again, 2),
            (&states[3], &rehashed, 2),
            (&states[4], &resent, 1),
            (&states[4], &unknown_again, 1),
            (&states[3], &later[0], 2),
            (&states[4], &later[1], 2),
            (&states[4], &later[2], 2),
            (&refused, &later[3], 2),
            (&refused, &later[4], 2),
            (&states[3], &later[5], 2),
            (&states[4], &later[6], 1),
        ] {
            let tally = i6_c(
                &before.snapshot(),
                &after.snapshot(),
                task_id(task),
                token(0),
            );
            assert_only(&tally, "I6.c, I6.d");
        }
    }

    #[test]
    fn a_difference_on_a_cancelled_task_fails_i6_c() {
        let mut states = history();
        for state in &mut states[..2] {
            state.edit_task(1, |task| task.state = TaskState::Cancelled);
        }
        let (before, after) = pair(&states, 0);
        assert_only(&i6_c(&before, &after, task_id(1), token(1)), "I6.h");
    }

    #[test]
    fn a_receipt_beside_a_second_record_under_a_stale_token_fails_i6_c() {
        let mut states = history();
        states[4].edit_wait(3, |_| {});
        let (before, after) = pair(&states, 3);
        assert_only(&i6_c(&before, &after, task_id(2), token(1)), "I6.c, I6.d");
    }

    #[test]
    fn a_finish_that_clears_the_holder_and_keeps_the_token_passes() {
        let states = snapshots();
        let (before, after) = (&states[5], &states[6]);
        assert!(check_step(before, after).is_clean());
        assert_eq!(i6_h(before, after).premise_count("i6_h"), 0);
        assert!(i6_c(before, after, task_id(1), token(1)).is_clean());
    }

    #[test]
    fn an_equal_record_put_again_is_in_the_difference() {
        let mut states = history();
        states[1] = states[0].clone();
        states[1].edit_wait(1, |_| {});
        let (before, after) = pair(&states, 0);
        let diff = super::RecordDiff::between(&before, &after);
        let wait = super::super::snapshot::fixture::correlation(1);
        assert_eq!(diff.keys(), [Key::Wait(wait)]);
        assert_eq!(
            super::RecordDiff::between(&after, &before).keys(),
            [Key::Wait(wait)]
        );
        assert!(super::RecordDiff::between(&before, &before).is_empty());
    }
}
