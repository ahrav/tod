use std::collections::BTreeSet;

use super::{Check, Concern, Snapshot, Tally};
use crate::records::{
    CorrelationId, DeliveryId, DestinationId, EventStatus, Key, Operation, OperationState,
    TaskState, WaitState,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowKind {
    Wait(CorrelationId),
    Effect(DestinationId),
}

/// `delivery` is the delivery id of the row's own arrival.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub delivery: DeliveryId,
    pub kind: RowKind,
}

impl Row {
    #[must_use]
    pub const fn new(delivery: DeliveryId, kind: RowKind) -> Self {
        Self { delivery, kind }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedTask {
    pub rows: Vec<Row>,
    pub cancelled: bool,
}

impl PlannedTask {
    #[must_use]
    pub const fn new(rows: Vec<Row>, cancelled: bool) -> Self {
        Self { rows, cancelled }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExpectedWork {
    pub tasks: Vec<PlannedTask>,
}

impl ExpectedWork {
    #[must_use]
    pub const fn new(tasks: Vec<PlannedTask>) -> Self {
        Self { tasks }
    }
}

/// I1.e: each distinct pushed delivery id has a stored event, and each source's `stored` and `acked` cover
/// every push.
#[must_use]
pub fn end_intake(last: &Snapshot) -> Tally {
    let mut check = Check::new("end_intake");
    let events = last.events_by_delivery();
    let mut seen = BTreeSet::new();
    for log in last.sources().values() {
        for key in &log.pushed {
            if seen.insert((&log.source, key)) {
                check.premise();
                if !events.contains_key(&(&log.source, key)) {
                    let delivery = DeliveryId::new(log.source.clone(), key.clone());
                    check.fail("I1.e", Concern::Delivery(delivery));
                }
            }
        }
        let pushes = log.pushed.len();
        for covered in [log.stored, log.acked] {
            if covered < pushes {
                check.fail("I1.e", Concern::Source(log.source.clone()));
            }
        }
    }
    check.done()
}

/// I2.i: an operation whose write its own destination holds is `Confirmed` with that write's receipt. I2.e: a
/// `Confirmed` operation has its write held. I2.m: each `Intended` or `Dispatched` operation has its task stored
/// as `Cancelled`, and each `Unknown` operation has its write held or its id in its destination's `sends`.
#[must_use]
pub fn end_operations(last: &Snapshot) -> Tally {
    let mut check = Check::new("end_operations");
    for operation in last.operations() {
        check.premise();
        let concern = || Concern::Key(Key::Operation(operation.id));
        let write = last.held_write(operation);
        let confirmed = operation.state == OperationState::Confirmed;
        match write {
            Some(write) if !confirmed || operation.receipt.as_ref() != Some(&write.receipt) => {
                check.fail("I2.i", concern());
            }
            None if confirmed => check.fail("I2.e", concern()),
            _ => {}
        }
        let cancelled = last
            .task(operation.task)
            .is_some_and(|task| task.state == TaskState::Cancelled);
        let open = matches!(
            operation.state,
            OperationState::Intended | OperationState::Dispatched
        );
        if open && !cancelled {
            check.fail("I2.m", concern());
        }
        let log = last.destinations().get(&operation.destination);
        let sent = log.is_some_and(|log| log.sends.contains(&operation.id));
        if operation.state == OperationState::Unknown && write.is_none() && !sent {
            check.fail("I2.m", concern());
        }
    }
    check.done()
}

/// A violation of `end_waits` carries the function's own name as its clause. A `Pending` event whose correlated
/// wait is stored and settled counts as the accepted state `lost_completion_pending`.
#[must_use]
pub fn end_waits(last: &Snapshot) -> Tally {
    let mut check = Check::new("end_waits");
    for wait in last.waits() {
        check.premise();
        if wait.state == WaitState::Open {
            check.fail("end_waits", Concern::Key(Key::Wait(wait.correlation_id)));
        }
    }
    for event in last
        .events()
        .filter(|event| event.status == EventStatus::Pending)
    {
        let wait = event.correlation_id.and_then(|id| last.wait(id));
        if wait.is_some_and(|wait| wait.state != WaitState::Open) {
            check.accept("lost_completion_pending");
        }
    }
    check.done()
}

/// The first row's event identifies the stored task for the entire plan entry. Each row's delivery id
/// identifies its event. An effect row selects the stored task's operations at the effect destination. I2.c:
/// each effect row has one operation at most. I6.i: each planned task ends `Done`, or `Cancelled` where the plan
/// cancels it, or blocked: the task is unfinished and some effect row's first operation is `Unknown` with no
/// held write. I6.g: each row of a `Done` task is closed. A planned cancellation takes precedence when the
/// stored task is `Cancelled`; otherwise, a blocked task counts as the accepted state `blocked_task`. Each
/// `Pending` event bound to a `Cancelled` or blocked task counts as `pending_event_of_stopped_task`.
#[must_use]
pub fn end_work(last: &Snapshot, expected: &ExpectedWork) -> Tally {
    let mut check = Check::new("end_work");
    let events = last.events_by_delivery();
    let event_of = |row: &Row| {
        let delivery = (row.delivery.source(), row.delivery.key());
        events.get(&delivery).copied()
    };
    for (ordinal, planned) in expected.tasks.iter().enumerate() {
        check.premise();
        let first = planned.rows.first().and_then(event_of);
        let Some(task) = first
            .and_then(|event| event.task)
            .and_then(|id| last.task(id))
        else {
            check.fail("I6.i", Concern::Planned(ordinal));
            continue;
        };
        let operations = |row: &Row| -> Vec<&Operation> {
            let RowKind::Effect(destination) = &row.kind else {
                return Vec::new();
            };
            let ours = last
                .operations()
                .filter(|operation| operation.task == task.id);
            ours.filter(|operation| operation.destination == *destination)
                .collect()
        };
        for row in &planned.rows {
            if operations(row).len() > 1 {
                check.fail("I2.c", Concern::Delivery(row.delivery.clone()));
            }
        }
        let unknown = |operation: &&Operation| {
            operation.state == OperationState::Unknown && last.held_write(operation).is_none()
        };
        let held_back = planned
            .rows
            .iter()
            .any(|row| operations(row).first().is_some_and(unknown));
        let blocked = task.state != TaskState::Done && held_back;
        let closed = |row: &Row| {
            let handled = event_of(row).is_some_and(|event| event.status == EventStatus::Handled);
            handled
                && match &row.kind {
                    RowKind::Wait(id) => last
                        .wait(*id)
                        .is_some_and(|wait| wait.state != WaitState::Open),
                    RowKind::Effect(_) => operations(row)
                        .first()
                        .is_some_and(|operation| operation.state == OperationState::Confirmed),
                }
        };
        match task.state {
            TaskState::Done => {
                for row in planned.rows.iter().filter(|row| !closed(row)) {
                    check.fail("I6.g", Concern::Delivery(row.delivery.clone()));
                }
            }
            TaskState::Cancelled if planned.cancelled => {}
            _ if blocked => check.accept("blocked_task"),
            _ => check.fail("I6.i", Concern::Key(Key::Task(task.id))),
        }
        if task.state == TaskState::Cancelled || blocked {
            let bound = last.events().filter(|event| event.task == Some(task.id));
            for _ in bound.filter(|event| event.status == EventStatus::Pending) {
                check.accept("pending_event_of_stopped_task");
            }
        }
    }
    check.done()
}

#[cfg(test)]
mod tests {
    use super::super::snapshot::fixture::{
        Fixture, correlation, delivery, destination, operation_id, receipt, task_id,
    };
    use super::super::{Tally, check_end, i3_a};
    use super::{
        ExpectedWork, PlannedTask, Row, RowKind, end_intake, end_operations, end_waits, end_work,
    };
    use crate::records::{EventStatus, Key, OperationState, TaskState, WaitState};

    const TRACKER: &str = "tracker";
    const MAIL: &str = "mail";
    const ARRIVALS: [&str; 7] = ["r1", "r2", "r3", "r4", "r5", "r6", "r1"];

    fn final_state() -> Fixture {
        let mut fixture = Fixture::new(10_000);
        fixture.push("alpha", &ARRIVALS, 7, 7);
        fixture.push("replies", &["c1", "c2"], 2, 2);
        let handled = EventStatus::Handled;
        fixture.event(1, ("alpha", "r1"), handled, Some(1), None);
        fixture.event(2, ("alpha", "r2"), handled, Some(1), None);
        fixture.event(3, ("alpha", "r3"), handled, Some(1), None);
        fixture.event(4, ("alpha", "r4"), handled, Some(2), None);
        fixture.event(5, ("alpha", "r5"), EventStatus::Pending, Some(3), None);
        fixture.event(6, ("alpha", "r6"), handled, Some(4), None);
        fixture.event(7, ("replies", "c1"), handled, Some(1), Some(1));
        fixture.event(8, ("replies", "c2"), EventStatus::Pending, Some(1), Some(2));
        fixture.task(1, TaskState::Done, 1);
        fixture.task(2, TaskState::Done, 1);
        fixture.task(3, TaskState::Cancelled, 2);
        fixture.task(4, TaskState::Running, 1);
        fixture.wait(1, 1, 5_000, WaitState::Completed);
        fixture.wait(2, 1, 5_000, WaitState::TimedOut);
        fixture.wait(3, 3, 5_000, WaitState::Cancelled);
        fixture.operation(1, TRACKER, OperationState::Confirmed, Some(TRACKER));
        fixture.operation(2, MAIL, OperationState::Confirmed, Some(MAIL));
        fixture.operation(4, TRACKER, OperationState::Unknown, None);
        fixture.write(1, TRACKER, TRACKER);
        fixture.write(2, MAIL, MAIL);
        fixture.send(1, TRACKER);
        fixture.send(4, TRACKER);
        fixture.send(2, MAIL);
        fixture
    }

    fn row(key: &str, kind: RowKind) -> Row {
        Row::new(delivery("alpha", key), kind)
    }

    fn expected() -> ExpectedWork {
        let wait = |n| RowKind::Wait(correlation(n));
        let effect = |to| RowKind::Effect(destination(to));
        ExpectedWork::new(vec![
            PlannedTask::new(
                vec![
                    row("r1", wait(1)),
                    row("r2", effect(TRACKER)),
                    row("r3", wait(2)),
                ],
                false,
            ),
            PlannedTask::new(vec![row("r4", effect(MAIL))], true),
            PlannedTask::new(vec![row("r5", wait(3))], true),
            PlannedTask::new(vec![row("r6", effect(TRACKER))], false),
        ])
    }

    fn work(fixture: &Fixture) -> Tally {
        end_work(&fixture.snapshot(), &expected())
    }

    fn assert_only(tally: &Tally, clause: &str) {
        assert_eq!(tally.clauses(), [clause], "{tally:?}");
    }

    #[test]
    fn the_final_state_passes_every_end_condition() {
        let tally = check_end(&final_state().snapshot(), &expected());
        assert!(tally.is_clean(), "{tally:?}");
        assert_eq!(
            tally.premise_count("end_intake"),
            8,
            "six arrival keys and two replies"
        );
        assert_eq!(tally.premise_count("end_operations"), 3);
        assert_eq!(tally.premise_count("end_waits"), 3);
        assert_eq!(tally.premise_count("end_work"), 4);
        assert_eq!(tally.accepted_count("lost_completion_pending"), 1);
        assert_eq!(tally.accepted_count("pending_event_of_stopped_task"), 1);
        assert_eq!(tally.accepted_count("blocked_task"), 1);
    }

    #[test]
    fn a_push_without_its_event_or_its_coverage_fails_end_intake() {
        let mut unstored = final_state();
        let mut longer = ARRIVALS.to_vec();
        longer.push("r9");
        unstored.push("alpha", &longer, 8, 8);
        let mut stored_short = final_state();
        stored_short.push("alpha", &ARRIVALS, 6, 6);
        let mut acked_short = final_state();
        acked_short.push("alpha", &ARRIVALS, 7, 6);
        for fixture in [unstored, stored_short, acked_short] {
            assert_only(&end_intake(&fixture.snapshot()), "I1.e");
        }
    }

    #[test]
    fn a_held_write_beside_another_receipt_fails_i2_i() {
        let mut fixture = final_state();
        fixture.edit_operation(1, TRACKER, |operation| {
            operation.receipt = Some(receipt("another"));
        });
        assert_only(&end_operations(&fixture.snapshot()), "I2.i");
    }

    #[test]
    fn a_confirmed_operation_without_its_write_fails_i2_e() {
        let mut fixture = final_state();
        let mail = fixture.held.get_mut(&destination(MAIL));
        mail.expect("the mail destination").0.clear();
        assert_only(&end_operations(&fixture.snapshot()), "I2.e");
    }

    #[test]
    fn an_intended_operation_of_a_live_task_fails_i2_m() {
        let mut fixture = final_state();
        fixture.edit_operation(4, TRACKER, |operation| {
            operation.state = OperationState::Intended;
        });
        assert_only(&end_operations(&fixture.snapshot()), "I2.m");
    }

    #[test]
    fn an_unknown_operation_never_sent_fails_i2_m() {
        let mut fixture = final_state();
        let tracker = fixture.held.get_mut(&destination(TRACKER));
        let sends = &mut tracker.expect("the tracker destination").1;
        sends.retain(|id| *id != operation_id(4, TRACKER));
        assert_only(&end_operations(&fixture.snapshot()), "I2.m");
    }

    #[test]
    fn an_open_wait_fails_end_waits() {
        let mut fixture = final_state();
        fixture.edit_wait(1, |wait| wait.state = WaitState::Open);
        assert_only(&end_waits(&fixture.snapshot()), "end_waits");
    }

    #[test]
    fn a_planned_task_left_running_or_unstored_fails_i6_i() {
        let mut running = final_state();
        running.edit_task(1, |task| task.state = TaskState::Running);
        let mut unstored = final_state();
        unstored.remove(&Key::Event(super::super::snapshot::fixture::event_id(1)));
        for fixture in [running, unstored] {
            assert_only(&work(&fixture), "I6.i");
        }
    }

    #[test]
    fn a_done_task_with_an_open_row_fails_i6_g() {
        let mut pending = final_state();
        pending.edit_event(2, |event| event.status = EventStatus::Pending);
        let mut unrecorded = final_state();
        unrecorded.remove(&Key::Wait(correlation(1)));
        for fixture in [pending, unrecorded] {
            assert_only(&work(&fixture), "I6.g");
        }
    }

    #[test]
    fn two_operations_of_one_task_at_one_destination_fail_i2_c() {
        let mut fixture = final_state();
        fixture.operation(5, TRACKER, OperationState::Confirmed, Some(TRACKER));
        fixture.edit_operation(5, TRACKER, |operation| operation.task = task_id(1));
        assert_only(&work(&fixture), "I2.c");
    }

    #[test]
    fn a_lost_completion_stays_pending_beside_its_settled_wait() {
        let last = final_state().snapshot();
        let waits = end_waits(&last);
        assert!(waits.is_clean() && i3_a(&last).is_clean(), "{waits:?}");
        assert_eq!(waits.accepted_count("lost_completion_pending"), 1);
    }

    #[test]
    fn a_pending_event_of_a_cancelled_task_is_accepted() {
        let tally = work(&final_state());
        assert!(tally.is_clean(), "{tally:?}");
        assert_eq!(tally.accepted_count("pending_event_of_stopped_task"), 1);
    }

    #[test]
    fn a_task_the_plan_cancels_may_end_done() {
        let mut fixture = final_state();
        fixture.edit_task(3, |task| task.state = TaskState::Done);
        fixture.edit_event(5, |event| event.status = EventStatus::Handled);
        let tally = work(&fixture);
        assert!(tally.is_clean(), "{tally:?}");
        assert_eq!(tally.accepted_count("pending_event_of_stopped_task"), 0);
    }

    #[test]
    fn a_task_behind_an_unknown_operation_with_a_send_is_blocked() {
        let last = final_state().snapshot();
        let tally = end_work(&last, &expected()).join(end_operations(&last));
        assert!(tally.is_clean(), "{tally:?}");
        assert_eq!(tally.accepted_count("blocked_task"), 1);
    }
}
