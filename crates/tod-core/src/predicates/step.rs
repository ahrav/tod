use super::{Check, Concern, RecordDiff, Snapshot, Tally};
use crate::ports::record_store::Record;
use crate::records::{FencingToken, Key, OperationState, TaskId, TaskState, WaitState};

#[must_use]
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

#[must_use]
pub fn i3_d(before: &Snapshot, after: &Snapshot) -> Tally {
    let mut check = Check::new("i3_d");
    for wait in after
        .waits()
        .filter(|wait| wait.state == WaitState::TimedOut)
    {
        let earlier = before.wait(wait.correlation_id);
        if earlier.is_none_or(|earlier| earlier.state == WaitState::Open) {
            check.premise();
            if after.at() < wait.deadline {
                check.fail("I3.d", Concern::Key(Key::Wait(wait.correlation_id)));
            }
        }
    }
    check.tally
}

/// A task first observed in `Cancelled` satisfies I6.h with any fencing token.
#[must_use]
pub fn i6_h(before: &Snapshot, after: &Snapshot) -> Tally {
    let mut check = Check::new("i6_h");
    for task in after
        .tasks()
        .filter(|task| task.state == TaskState::Cancelled)
    {
        let earlier = before.task(task.id);
        if earlier.is_none_or(|earlier| earlier.state != TaskState::Cancelled) {
            check.premise();
            if earlier.is_some_and(|earlier| task.fencing_token <= earlier.fencing_token) {
                check.fail("I6.h", Concern::Key(Key::Task(task.id)));
            }
        }
    }
    check.tally
}

/// I2.a treats `operation.id` as the operation's identity across snapshots.
#[must_use]
pub fn i2_a(before: &Snapshot, after: &Snapshot) -> Tally {
    let mut check = Check::new("i2_a");
    for operation in before.operations() {
        check.premise();
        let later = after.operation(operation.id);
        let kept = later.is_some_and(|later| {
            later.task == operation.task && later.destination == operation.destination
        });
        if !kept {
            check.fail("I2.a", Concern::Key(Key::Operation(operation.id)));
        }
    }
    check.tally
}

/// I6.c and I6.d check that `before` stores `task` with the caller's `token`. With a matching token, a
/// `Cancelled` task triggers I6.h. The delivery exemption applies when exactly one record changes: an operation
/// that moves from `Dispatched` or `Unknown` to `Confirmed`, `Failed` or `Unknown`, with every field other than
/// its state and receipt unchanged.
#[must_use]
pub fn i6_c(before: &Snapshot, after: &Snapshot, task: TaskId, token: FencingToken) -> Tally {
    let mut check = Check::new("i6_c");
    let diff = RecordDiff::between(before, after);
    if diff.is_empty() || answers_a_delivery(before, after, &diff) {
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

fn answers_a_delivery(before: &Snapshot, after: &Snapshot, diff: &RecordDiff) -> bool {
    use OperationState::{Confirmed, Dispatched, Failed, Unknown};
    let [Key::Operation(id)] = diff.keys() else {
        return false;
    };
    let (Some(earlier), Some(later)) = (before.operation(*id), after.operation(*id)) else {
        return false;
    };
    let mut answered = earlier.clone();
    (answered.state, answered.receipt) = (later.state, later.receipt.clone());
    matches!(earlier.state, Dispatched | Unknown)
        && matches!(later.state, Confirmed | Failed | Unknown)
        && later.state != earlier.state
        && answered == *later
}

#[cfg(test)]
mod tests {
    use super::super::check_step;
    use super::super::snapshot::fixture::{
        Fixture, MAIL, TRACKER, assert_only, destination, operation_id, receipt, task_id, token,
    };
    use super::super::{Snapshot, Tally};
    use super::{i2_a, i3_c, i3_d, i6_c, i6_h};
    use crate::records::{ContentHash, Key, OperationState, TaskState, WaitState};

    fn history() -> Vec<Fixture> {
        let mut fixture = Fixture::new(1_000);
        fixture.task(1, TaskState::Running, 1);
        fixture.task(2, TaskState::Running, 1);
        fixture.wait(1, 1, 500, WaitState::Completed);
        fixture.wait(2, 2, 2_000, WaitState::Open);
        fixture.operation(2, TRACKER, OperationState::Dispatched, None);
        fixture.operation(1, MAIL, OperationState::Unknown, None);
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

    #[test]
    fn a_settled_wait_whose_version_moved_fails_i3_c() {
        let mut states = history();
        states[2].edit_wait(1, |_| {});
        let (before, after) = pair(&states, 1);
        assert_only(&i3_c(&before, &after), "I3.c");
        assert_only(&check_step(&before, &after), "I3.c");
    }

    #[test]
    fn a_timeout_before_the_deadline_fails_i3_d() {
        let mut early = history();
        early[2].at = 1_999;
        let mut stored_early = history();
        stored_early[2].wait(4, 1, 3_000, WaitState::TimedOut);
        for states in [early, stored_early] {
            let (before, after) = pair(&states, 1);
            assert_only(&i3_d(&before, &after), "I3.d");
            assert_only(&check_step(&before, &after), "I3.d");
        }
    }

    #[test]
    fn a_cancel_that_keeps_the_token_fails_i6_h() {
        let mut states = history();
        states[3].edit_task(2, |task| task.fencing_token = token(1));
        let (before, after) = pair(&states, 2);
        assert_only(&i6_h(&before, &after), "I6.h");
        assert_only(&check_step(&before, &after), "I6.h");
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
        for states in [swapped, moved, removed] {
            let (before, after) = pair(&states, 0);
            assert_only(&i2_a(&before, &after), "I2.a");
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
        let (before, after) = pair(&history(), 0);
        for (task, held) in [(1, 0), (9, 1)] {
            let tally = i6_c(&before, &after, task_id(task), token(held));
            assert_only(&tally, "I6.c, I6.d");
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
        for (before, after, task) in [
            (&marked, &marked_after, 2),
            (&marked, &unsent, 2),
            (&states[3], &put_again, 2),
            (&states[3], &rehashed, 2),
            (&states[4], &resent, 1),
            (&states[4], &unknown_again, 1),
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
    fn a_receipt_alone_is_exempt_under_a_stale_token_or_a_cancel() {
        let states = snapshots();
        for (earlier, task, held) in [(3, 2, 1), (4, 1, 0)] {
            let tally = i6_c(
                &states[earlier],
                &states[earlier + 1],
                task_id(task),
                token(held),
            );
            assert!(tally.is_clean(), "step {earlier}: {tally:?}");
            assert_eq!(
                tally.premise_count("i6_c"),
                0,
                "an exempt difference counts no premise"
            );
        }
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
