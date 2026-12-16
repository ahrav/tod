use std::collections::BTreeSet;

use super::{Check, Concern, Snapshot, Tally};
use crate::records::{
    CorrelationId, DeliveryId, DestinationId, Event, EventStatus, Key, Operation, OperationState,
    TaskId, TaskState, Wait, WaitState,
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
pub fn end_intake(last: &Snapshot) -> Tally {
    let mut check = Check::new("end_intake");
    let events = last.events_by_delivery();
    for log in last.sources().values() {
        let mut seen = BTreeSet::new();
        for key in log.pushed.iter().filter(|key| seen.insert(*key)) {
            check.premise();
            if !events.contains_key(&(&log.source, key)) {
                let delivery = DeliveryId::new(log.source.clone(), key.clone());
                check.fail("I1.e", Concern::Delivery(delivery));
            }
        }
        if log.stored.min(log.acked) < log.pushed.len() {
            check.fail("I1.e", Concern::Source(log.source.clone()));
        }
    }
    check.tally
}

pub fn end_operations(last: &Snapshot, expected: &ExpectedWork) -> Tally {
    use OperationState::{Confirmed, Dispatched, Failed, Intended, Unknown};
    let mut check = Check::new("end_operations");
    let behind_blocked = work(last, expected, &mut Check::new("end_work"));
    for operation in last.operations() {
        check.premise();
        let concern = || Concern::Key(Key::Operation(operation.id));
        let written = last.held_write(operation).is_some();
        if operation.state == Confirmed && !written {
            check.fail("I2.e", concern());
        }
        let task = last.task(operation.task).map(|task| task.state);
        let blocked = behind_blocked.contains(&(operation.task, &operation.destination));
        let log = last.destinations().get(&operation.destination);
        let stuck = match operation.state {
            Intended | Dispatched => task != Some(TaskState::Cancelled) && !blocked,
            Unknown => !written && !log.is_some_and(|log| log.sends.contains(&operation.id)),
            Confirmed | Failed => false,
        };
        if blocked && matches!(operation.state, Intended | Dispatched) {
            check.accept("operation_of_blocked_task");
        }
        if stuck {
            check.fail("I2.m", concern());
        }
    }
    for log in last.destinations().values() {
        for write in &log.writes {
            let answered = last.operation(write.operation).is_some_and(|operation| {
                operation.destination == log.destination
                    && operation.state == Confirmed
                    && operation.receipt.as_ref() == Some(&write.receipt)
            });
            if !answered {
                check.fail("I2.i", Concern::Key(Key::Operation(write.operation)));
            }
        }
    }
    check.tally
}

fn settled(last: &Snapshot, wait: &Wait) -> bool {
    use EventStatus::Handled;
    let winner = (Some(wait.correlation_id), Some(wait.task));
    let won = |event: &Event| {
        event.status == Handled
            && event.compartment == wait.compartment
            && (event.correlation_id, event.task) == winner
    };
    match wait.state {
        WaitState::Open => false,
        WaitState::Completed => last.events().any(won),
        WaitState::TimedOut | WaitState::Cancelled => true,
    }
}

/// A `Completed` wait requires a `Handled` event with the same `correlation_id` bound to the wait's task, and
/// every `Open` wait fails.
/// Winner and pending-completion checks compare the event's compartment with the wait's compartment.
/// `end_waits` counts a `Pending` event as `lost_completion_pending` when it matches a settled wait's
/// `correlation_id` and is either unbound or bound to that wait's task.
pub fn end_waits(last: &Snapshot) -> Tally {
    let mut check = Check::new("end_waits");
    for wait in last.waits() {
        check.premise();
        if !settled(last, wait) {
            check.fail("end_waits", Concern::Key(Key::Wait(wait.correlation_id)));
        }
    }
    let pending = last
        .events()
        .filter(|event| event.status == EventStatus::Pending);
    for event in pending {
        let wait = event.correlation_id.and_then(|id| last.wait(id));
        let bound = |wait: &Wait| event.task.is_none_or(|task| task == wait.task);
        if wait.is_some_and(|wait| {
            event.compartment == wait.compartment && bound(wait) && settled(last, wait)
        }) {
            check.accept("lost_completion_pending");
        }
    }
    check.tally
}

/// A plan entry whose first-row task an earlier entry already matched fails I6.i at its ordinal.
pub fn end_work(last: &Snapshot, expected: &ExpectedWork) -> Tally {
    let mut check = Check::new("end_work");
    work(last, expected, &mut check);
    check.tally
}

/// `event_of` selects an event only when exactly one stored event matches the row's delivery id and that event's
/// `correlation_id` is `None`.
fn work<'a>(
    last: &'a Snapshot,
    expected: &ExpectedWork,
    check: &mut Check,
) -> BTreeSet<(TaskId, &'a DestinationId)> {
    use OperationState::{Confirmed, Unknown};
    let events = last.events_by_delivery();
    let event_of = |row: &Row| {
        let event = (*events.get(&(row.delivery.source(), row.delivery.key()))?)?;
        event.correlation_id.is_none().then_some(event)
    };
    let row_operation = |task: TaskId, to: &DestinationId| {
        let mut ours = last
            .operations()
            .filter(|held| held.task == task && held.destination == *to);
        (ours.next(), ours.next().is_some())
    };
    let (mut matched, mut behind_blocked) = (BTreeSet::new(), BTreeSet::new());
    for (ordinal, planned) in expected.tasks.iter().enumerate() {
        check.premise();
        let first = planned.rows.first().and_then(event_of);
        let task = first.and_then(|event| last.task(event.task?));
        let Some(task) = task.filter(|task| matched.insert(task.id)) else {
            check.fail("I6.i", Concern::Planned(ordinal));
            continue;
        };
        let (done, mut found) = (task.state == TaskState::Done, Vec::new());
        for row in &planned.rows {
            let concern = || Concern::Delivery(row.delivery.clone());
            let (operation, twice) = match &row.kind {
                RowKind::Effect(to) => row_operation(task.id, to),
                RowKind::Wait(_) => (None, false),
            };
            if twice {
                check.fail("I2.c", concern());
            }
            found.extend(operation);
            let closed = match &row.kind {
                RowKind::Wait(id) => last
                    .wait(*id)
                    .is_some_and(|wait| wait.task == task.id && wait.state != WaitState::Open),
                RowKind::Effect(_) => operation.is_some_and(|held| held.state == Confirmed),
            };
            let handled = event_of(row).is_some_and(|event| {
                event.status == EventStatus::Handled && event.task == Some(task.id)
            });
            if done && !(handled && closed) {
                check.fail("I6.g", concern());
            }
        }
        let unanswered =
            |held: &&Operation| held.state == Unknown && last.held_write(held).is_none();
        let held_back = found.iter().any(unanswered);
        let blocked = !done && task.state != TaskState::Cancelled && held_back;
        match task.state {
            TaskState::Done => {}
            TaskState::Cancelled if planned.cancelled => {
                if held_back {
                    check.accept("blocked_task");
                }
            }
            _ if blocked => {
                check.accept("blocked_task");
                behind_blocked.extend(found.iter().map(|held| (task.id, &held.destination)));
            }
            _ => check.fail("I6.i", Concern::Key(Key::Task(task.id))),
        }
        if task.state == TaskState::Cancelled || blocked {
            let bound = last.events().filter(|event| event.task == Some(task.id));
            for _ in bound.filter(|event| event.status == EventStatus::Pending) {
                check.accept("pending_event_of_stopped_task");
            }
        }
    }
    behind_blocked
}

#[cfg(test)]
mod tests {
    use super::super::snapshot::fixture::{
        Fixture, MAIL, TRACKER, assert_clauses, assert_only, assert_violation, at, correlation,
        delivery, destination, event_id, functions, operation_id, receipt, source, task_id,
    };
    use super::super::{
        Concern, HeldWrite, Tally, Violation, check_end, check_state, i1_a, i1_c, i3_a,
    };
    use super::{
        ExpectedWork, PlannedTask, Row, RowKind, end_intake, end_operations, end_waits, end_work,
    };
    use crate::records::{
        CompartmentId, EventStatus, Key, OperationState, ScopeId, TaskState, WaitState,
    };

    const ARRIVALS: [&str; 7] = ["r1", "r2", "r3", "r4", "r5", "r6", "r1"];

    fn final_state() -> Fixture {
        let mut fixture = Fixture::new(10_000);
        fixture.push("alpha", &ARRIVALS, 7, 7);
        fixture.push("replies", &["c1", "c2", "c3"], 3, 3);
        let handled = EventStatus::Handled;
        fixture.event(1, ("alpha", "r1"), handled, Some(1), None);
        fixture.event(2, ("alpha", "r2"), handled, Some(1), None);
        fixture.event(3, ("alpha", "r3"), handled, Some(1), None);
        fixture.event(4, ("alpha", "r4"), handled, Some(2), None);
        fixture.event(5, ("alpha", "r5"), EventStatus::Pending, Some(3), None);
        fixture.event(6, ("alpha", "r6"), handled, Some(4), None);
        fixture.event(7, ("replies", "c1"), handled, Some(1), Some(1));
        fixture.event(8, ("replies", "c2"), EventStatus::Pending, Some(1), Some(2));
        fixture.event(9, ("replies", "c3"), EventStatus::Pending, Some(4), None);
        fixture.task(1, TaskState::Done, 1);
        fixture.task(2, TaskState::Done, 1);
        fixture.task(3, TaskState::Cancelled, 2);
        fixture.task(4, TaskState::Running, 1);
        fixture.wait(1, 1, 5_000, WaitState::Completed);
        fixture.wait(2, 1, 5_000, WaitState::TimedOut);
        fixture.wait(3, 3, 5_000, WaitState::Cancelled);
        fixture.operation(1, TRACKER, OperationState::Confirmed, Some(TRACKER));
        fixture.operation(2, MAIL, OperationState::Confirmed, Some(MAIL));
        fixture.operation(3, MAIL, OperationState::Dispatched, None);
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
        let first = vec![
            row("r1", wait(1)),
            row("r2", effect(TRACKER)),
            row("r3", wait(2)),
        ];
        ExpectedWork::new(vec![
            PlannedTask::new(first, false),
            PlannedTask::new(vec![row("r4", effect(MAIL))], true),
            PlannedTask::new(vec![row("r5", wait(3))], true),
            PlannedTask::new(vec![row("r6", effect(TRACKER))], false),
        ])
    }

    fn work(fixture: &Fixture) -> Tally {
        end_work(&fixture.snapshot(), &expected())
    }

    fn intake(fixture: &Fixture) -> Tally {
        end_intake(&fixture.snapshot())
    }

    fn operations(fixture: &Fixture) -> Tally {
        end_operations(&fixture.snapshot(), &expected())
    }

    fn waits(fixture: &Fixture) -> Tally {
        end_waits(&fixture.snapshot())
    }

    fn assert_only_end(fixture: &Fixture, function: fn(&Fixture) -> Tally, clause: &str) {
        assert_only(&function(fixture), clause);
        assert_only(&check_end(&fixture.snapshot(), &expected()), clause);
    }

    #[test]
    fn the_end_conditions_read_no_record_outside_their_clause() {
        let full = final_state();
        let mut bare = full.clone();
        bare.records.retain(|key, _| matches!(key, Key::Event(_)));
        for event in 1..=9 {
            bare.edit_event(event, |event| {
                (event.status, event.task) = (EventStatus::Pending, None);
                event.correlation_id = None;
            });
        }
        assert_eq!(intake(&bare), intake(&full));
        bare.remove(&Key::Event(event_id(4)));
        assert_only(&intake(&bare), "I1.e");
        let mut bare = full.clone();
        bare.records
            .retain(|key, _| matches!(key, Key::Event(_) | Key::Wait(_)));
        bare.edit_wait(2, |wait| wait.deadline = at(20_000));
        assert_eq!(waits(&bare), waits(&full));
        bare.edit_wait(2, |wait| wait.state = WaitState::Open);
        assert_only(&waits(&bare), "end_waits");
    }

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
    fn end_intake_holds_over_every_position_and_every_set_of_events() {
        for keys in [&["k1"][..], &["k1", "k2", "k1", "k3"]] {
            let distinct = if keys.len() == 1 { 1 } else { 3 };
            for (mask, stored, acked) in (0..1_usize << distinct)
                .flat_map(|mask| (0..=keys.len()).map(move |stored| (mask, stored)))
                .flat_map(|(mask, stored)| (0..=keys.len()).map(move |acked| (mask, stored, acked)))
            {
                let mut fixture = Fixture::new(1_000);
                fixture.push("alpha", keys, stored, acked);
                for (bit, (event, key)) in (1..).zip(["k1", "k2", "k3"]).enumerate() {
                    if mask >> bit & 1 == 1 {
                        fixture.event(event, ("alpha", key), EventStatus::Pending, None, None);
                    }
                }
                let missing = (0..distinct).filter(|bit| mask >> bit & 1 == 0).count();
                let short = usize::from(stored < keys.len() || acked < keys.len());
                let found = intake(&fixture);
                let case = format!("{keys:?}, events {mask:03b}, stored {stored}, acked {acked}");
                assert_eq!(found.violations.len(), missing + short, "{case}");
                assert_eq!(found.premises["end_intake"], distinct as u64, "{case}");
            }
        }
    }

    #[test]
    fn end_operations_holds_over_every_operation_task_write_and_send() {
        use OperationState::{Confirmed, Dispatched, Intended, Unknown};
        for (state, task) in OPERATION_STATES
            .into_iter()
            .flat_map(|state| TASK_STATES.map(|task| (state, task)))
        {
            for (kept, write, sent) in [None, Some("kept")]
                .into_iter()
                .flat_map(|kept| (0..4).map(move |write| (kept, write)))
                .flat_map(|(kept, write)| [(kept, write, false), (kept, write, true)])
            {
                let mut fixture = Fixture::new(1_000);
                if let Some(held) = task {
                    fixture.task(1, held, 1);
                }
                fixture.operation(1, MAIL, state, kept);
                fixture.held.entry(destination(MAIL)).or_default();
                match write {
                    1 => fixture.write(1, MAIL, "kept"),
                    2 => fixture.write(1, MAIL, "another"),
                    3 => {
                        let write = HeldWrite::new(operation_id(1, MAIL), receipt("kept"));
                        fixture
                            .held
                            .entry(destination(TRACKER))
                            .or_default()
                            .0
                            .push(write);
                    }
                    _ => {}
                }
                if sent {
                    fixture.send(1, MAIL);
                }
                let written = matches!(write, 1 | 2);
                let mut expected = Vec::new();
                if state == Confirmed && !written {
                    expected.push("I2.e");
                }
                let open =
                    matches!(state, Intended | Dispatched) && task != Some(TaskState::Cancelled);
                if open || state == Unknown && !written && !sent {
                    expected.push("I2.m");
                }
                let answered = write == 1 && state == Confirmed && kept.is_some();
                if write > 0 && !answered {
                    expected.push("I2.i");
                }
                let found = end_operations(&fixture.snapshot(), &ExpectedWork::default());
                let clauses: Vec<_> = found.violations.iter().map(|found| found.clause).collect();
                let case = format!(
                    "{state:?}, task {task:?}, receipt {kept:?}, write {write}, sent {sent}"
                );
                assert_eq!(clauses, expected, "{case}");
                assert_eq!(found.premises["end_operations"], 1, "{case}");
            }
        }
    }

    #[test]
    fn end_waits_holds_over_every_wait_and_completion() {
        use EventStatus::{Handled, Pending};
        let states = [
            WaitState::Open,
            WaitState::Completed,
            WaitState::TimedOut,
            WaitState::Cancelled,
        ];
        let completions = [None, Some(Pending), Some(Handled)]
            .into_iter()
            .flat_map(|status| [None, Some(1), Some(2)].map(|bound| (status, bound)));
        for ((status, bound), state) in
            completions.flat_map(|event| states.map(|state| (event, state)))
        {
            for (winner, stored) in [(false, false), (false, true), (true, false), (true, true)] {
                let mut fixture = Fixture::new(1_000);
                fixture.wait(1, 1, 5_000, state);
                if stored {
                    fixture.task(1, TaskState::Running, 1);
                }
                if let Some(status) = status {
                    fixture.event(1, ("replies", "c1"), status, bound, Some(1));
                }
                if winner {
                    fixture.event(2, ("replies", "c2"), Handled, Some(1), Some(1));
                }
                fixture.event(3, ("replies", "c3"), Pending, Some(1), Some(9));
                let won = winner || (status, bound) == (Some(Handled), Some(1));
                let settled = match state {
                    WaitState::Open => false,
                    WaitState::Completed => won,
                    WaitState::TimedOut | WaitState::Cancelled => true,
                };
                let lost = settled && status == Some(Pending) && bound != Some(2);
                let found = waits(&fixture);
                let case = format!("{state:?}, {status:?} bound to {bound:?}, winner {winner}");
                assert_eq!(found.violations.len(), usize::from(!settled), "{case}");
                assert_eq!(
                    found.accepted_count("lost_completion_pending"),
                    u64::from(lost),
                    "{case}"
                );
                assert_eq!(found.premises["end_waits"], 1, "{case}");
            }
        }
    }

    #[test]
    fn end_work_holds_over_every_task_plan_and_pair_of_rows() {
        use OperationState::{Confirmed, Unknown};
        let states = [
            WaitState::Open,
            WaitState::Completed,
            WaitState::TimedOut,
            WaitState::Cancelled,
        ];
        let waits = [1, 2]
            .into_iter()
            .flat_map(|owner| states.map(|state| Some((owner, state))));
        let waits = [None].into_iter().chain(waits);
        let operations = [None].into_iter().chain(OPERATION_STATES.map(Some));
        let rows: Vec<_> = waits
            .flat_map(|wait| operations.clone().map(move |operation| (wait, operation)))
            .flat_map(|(wait, operation)| [false, true].map(|written| (wait, operation, written)))
            .collect();
        for (task, cancelled) in TASK_STATES
            .into_iter()
            .flat_map(|task| [(task, false), (task, true)])
        {
            for (arrival, (wait, operation, written)) in
                [EventStatus::Handled, EventStatus::Pending]
                    .into_iter()
                    .flat_map(|arrival| rows.iter().map(move |row| (arrival, *row)))
            {
                let mut fixture = Fixture::new(1_000);
                let bound = task.map(|_| 1);
                fixture.event(1, ("alpha", "r1"), EventStatus::Handled, bound, None);
                fixture.event(2, ("alpha", "r2"), arrival, bound, None);
                if let Some(state) = task {
                    fixture.task(1, state, 1);
                }
                if let Some((owner, state)) = wait {
                    fixture.wait(1, owner, 5_000, state);
                }
                if let Some(state) = operation {
                    fixture.operation(1, MAIL, state, None);
                }
                if written {
                    fixture.write(1, MAIL, "kept");
                }
                let plan = vec![
                    row("r1", RowKind::Wait(correlation(1))),
                    row("r2", RowKind::Effect(destination(MAIL))),
                ];
                let plan = ExpectedWork::new(vec![PlannedTask::new(plan, cancelled)]);
                let done = task == Some(TaskState::Done);
                let stopped = task == Some(TaskState::Cancelled);
                let unanswered = operation == Some(Unknown) && !written;
                let blocked = task.is_some() && !done && !stopped && unanswered;
                let counted = blocked || stopped && cancelled && unanswered;
                let mut expected = Vec::new();
                let settled =
                    wait.is_some_and(|(owner, state)| owner == 1 && state != WaitState::Open);
                if done && !settled {
                    expected.push("I6.g");
                }
                if done && !(arrival == EventStatus::Handled && operation == Some(Confirmed)) {
                    expected.push("I6.g");
                }
                if !(done || stopped && cancelled || blocked) {
                    expected.push("I6.i");
                }
                if task.is_none() {
                    expected = vec!["I6.i"];
                }
                let pending = u64::from(arrival == EventStatus::Pending && (stopped || blocked));
                let found = end_work(&fixture.snapshot(), &plan);
                let clauses: Vec<_> = found.violations.iter().map(|found| found.clause).collect();
                let case = format!(
                    "task {task:?}, plan cancels {cancelled}, r2 {arrival:?}, wait {wait:?}, {operation:?}, written {written}"
                );
                assert_eq!(clauses, expected, "{case}");
                assert_eq!(
                    found.accepted_count("blocked_task"),
                    u64::from(counted),
                    "{case}"
                );
                assert_eq!(
                    found.accepted_count("pending_event_of_stopped_task"),
                    pending,
                    "{case}"
                );
            }
        }
    }

    #[test]
    fn the_final_state_passes_every_end_condition() {
        let tally = check_end(&final_state().snapshot(), &expected());
        assert!(tally.is_clean(), "{tally:?}");
        let premises = tally.premise_count("end_intake");
        assert_eq!(premises, 9, "six distinct arrival keys and three replies");
        assert_eq!(tally.premise_count("end_operations"), 4);
        assert_eq!(tally.premise_count("end_waits"), 3);
        assert_eq!(tally.premise_count("end_work"), 4);
        assert_eq!(tally.accepted_count("lost_completion_pending"), 1);
        let stopped = tally.accepted_count("pending_event_of_stopped_task");
        assert_eq!(
            stopped, 2,
            "r5 of the cancelled task and c3 of the blocked one"
        );
        assert_eq!(tally.accepted_count("blocked_task"), 1);
    }

    #[test]
    fn a_push_without_its_event_or_its_coverage_fails_end_intake() {
        let mut unstored = final_state();
        let mut longer = ARRIVALS.to_vec();
        longer.push("r9");
        unstored.push("alpha", &longer, 8, 8);
        let mut stored_short = final_state();
        stored_short.push("alpha", &ARRIVALS, 6, 7);
        let mut acked_short = final_state();
        acked_short.push("alpha", &ARRIVALS, 7, 6);
        for fixture in [unstored, stored_short, acked_short] {
            assert_only_end(&fixture, intake, "I1.e");
        }
        let mut never_pumped = final_state();
        never_pumped.push("replies", &["c1", "c2", "c3"], 0, 0);
        let replies = Concern::Source(source("replies"));
        assert_violation(&intake(&never_pumped), "end_intake", "I1.e", &replies);
        let mut missing = final_state();
        missing.remove(&Key::Event(event_id(4)));
        let r4 = Concern::Delivery(delivery("alpha", "r4"));
        assert_violation(&intake(&missing), "end_intake", "I1.e", &r4);
    }

    #[test]
    fn a_delivery_key_stored_under_another_source_leaves_its_own_missing() {
        let mut fixture = final_state();
        fixture.push("beta", &["r1"], 1, 1);
        fixture.event(10, ("beta", "r1"), EventStatus::Handled, Some(1), None);
        let tally = check_end(&fixture.snapshot(), &expected());
        assert!(tally.is_clean(), "{tally:?}");
        assert_eq!(
            tally.premise_count("end_intake"),
            10,
            "r1 counts once a source"
        );
        let mut unstored = fixture.clone();
        unstored.remove(&Key::Event(event_id(10)));
        let beta = Concern::Delivery(delivery("beta", "r1"));
        assert_violation(&intake(&unstored), "end_intake", "I1.e", &beta);
        fixture.remove(&Key::Event(event_id(1)));
        let last = fixture.snapshot();
        let r1 = Concern::Delivery(delivery("alpha", "r1"));
        let tally = i1_a(&last);
        assert_clauses(&tally, &["I1.a", "I1.a"]);
        assert!(
            tally.violations.iter().all(|found| found.concern == r1),
            "{tally:?}"
        );
        assert_violation(&intake(&fixture), "end_intake", "I1.e", &r1);
        assert_violation(&work(&fixture), "end_work", "I6.i", &Concern::Planned(0));
    }

    #[test]
    fn a_held_write_beside_another_receipt_or_no_operation_fails_i2_i() {
        let mut receipt_differs = final_state();
        receipt_differs.edit_operation(1, TRACKER, |operation| {
            operation.receipt = Some(receipt("another"));
        });
        let mut orphan = final_state();
        orphan.write(7, TRACKER, "orphan");
        let mut misplaced = final_state();
        let write = HeldWrite::new(operation_id(4, TRACKER), receipt(TRACKER));
        let mail = misplaced.held.get_mut(&destination(MAIL));
        mail.expect("the mail destination").0.push(write);
        let mut second_receipt = final_state();
        second_receipt.write(1, TRACKER, "another");
        let mut copied = final_state();
        let write = HeldWrite::new(operation_id(1, TRACKER), receipt(TRACKER));
        let mail = copied.held.get_mut(&destination(MAIL));
        mail.expect("the mail destination").0.push(write);
        let elsewhere = Concern::Key(Key::Operation(operation_id(1, TRACKER)));
        assert_violation(&operations(&copied), "end_operations", "I2.i", &elsewhere);
        for fixture in [
            &receipt_differs,
            &orphan,
            &misplaced,
            &second_receipt,
            &copied,
        ] {
            assert_only_end(fixture, operations, "I2.i");
        }
        let mut ownerless = final_state();
        ownerless.operation(9, MAIL, OperationState::Unknown, None);
        ownerless.send(9, MAIL);
        ownerless.write(9, MAIL, "kept");
        assert_only(&operations(&ownerless), "I2.i");
        let unowned = Concern::Key(Key::Operation(operation_id(7, TRACKER)));
        assert_violation(&operations(&orphan), "end_operations", "I2.i", &unowned);
        let mut unconfirmed = final_state();
        unconfirmed.edit_operation(1, TRACKER, |operation| {
            operation.state = OperationState::Unknown;
        });
        assert_only(&operations(&unconfirmed), "I2.i");
    }

    #[test]
    fn a_held_write_beside_a_cancelled_tasks_unconfirmed_operation_fails_i2_i() {
        let operation = Concern::Key(Key::Operation(operation_id(3, MAIL)));
        for state in [OperationState::Dispatched, OperationState::Unknown] {
            let mut fixture = final_state();
            fixture.edit_operation(3, MAIL, |operation| operation.state = state);
            fixture.send(3, MAIL);
            let tally = check_end(&fixture.snapshot(), &expected());
            assert!(tally.is_clean(), "{state:?}: {tally:?}");
            fixture.write(3, MAIL, "kept");
            assert_violation(&operations(&fixture), "end_operations", "I2.i", &operation);
            assert_only(&check_end(&fixture.snapshot(), &expected()), "I2.i");
        }
    }

    #[test]
    fn a_confirmed_operation_of_a_cancelled_task_without_its_write_fails_i2_e() {
        let mut fixture = final_state();
        fixture.edit_operation(3, MAIL, |operation| {
            operation.state = OperationState::Confirmed;
            operation.receipt = Some(receipt("kept"));
        });
        let operation = Concern::Key(Key::Operation(operation_id(3, MAIL)));
        assert_violation(&operations(&fixture), "end_operations", "I2.e", &operation);
        assert_only(&check_end(&fixture.snapshot(), &expected()), "I2.e");
    }

    #[test]
    fn a_confirmed_operation_without_its_write_fails_i2_e() {
        let mut fixture = final_state();
        let mail = fixture.held.get_mut(&destination(MAIL));
        mail.expect("the mail destination").0.clear();
        let operation = Concern::Key(Key::Operation(operation_id(2, MAIL)));
        assert_violation(&operations(&fixture), "end_operations", "I2.e", &operation);
        assert_only(&check_end(&fixture.snapshot(), &expected()), "I2.e");
        fixture.write(7, MAIL, MAIL);
        let tally = operations(&fixture);
        assert_clauses(&tally, &["I2.e", "I2.i"]);
        assert_eq!(
            tally.violations[0].concern, operation,
            "its receipt under another id"
        );
        let mut unlogged = final_state();
        unlogged.operation(9, "audit", OperationState::Confirmed, Some("kept"));
        let operation = Concern::Key(Key::Operation(operation_id(9, "audit")));
        assert_violation(&operations(&unlogged), "end_operations", "I2.e", &operation);
    }

    #[test]
    fn a_failed_operation_is_no_failure_of_end_operations() {
        let mut fixture = final_state();
        fixture.operation(1, MAIL, OperationState::Failed, None);
        fixture.operation(9, MAIL, OperationState::Failed, None);
        let tally = operations(&fixture);
        assert!(tally.is_clean(), "{tally:?}");
        assert_eq!(tally.premise_count("end_operations"), 6);
    }

    #[test]
    fn an_intended_or_dispatched_operation_of_a_live_task_fails_i2_m() {
        for state in [OperationState::Intended, OperationState::Dispatched] {
            let mut fixture = final_state();
            fixture.edit_operation(4, TRACKER, |operation| operation.state = state);
            let operation = Concern::Key(Key::Operation(operation_id(4, TRACKER)));
            assert_violation(&operations(&fixture), "end_operations", "I2.m", &operation);
            let mut ownerless = final_state();
            ownerless.operation(9, MAIL, state, None);
            let operation = Concern::Key(Key::Operation(operation_id(9, MAIL)));
            assert_violation(
                &operations(&ownerless),
                "end_operations",
                "I2.m",
                &operation,
            );
        }
    }

    #[test]
    fn a_later_planned_row_of_a_blocked_task_is_accepted() {
        let plan = later_plan();
        for state in [OperationState::Intended, OperationState::Dispatched] {
            let fixture = later_row(state);
            let tally = check_end(&fixture.snapshot(), &plan);
            assert!(tally.is_clean(), "{state:?}: {tally:?}");
            assert_eq!(tally.accepted_count("operation_of_blocked_task"), 1);
            assert_eq!(tally.accepted_count("blocked_task"), 1);
            let tally = check_end(&fixture.snapshot(), &expected());
            let operation = Concern::Key(Key::Operation(operation_id(4, MAIL)));
            assert_violation(&tally, "end_operations", "I2.m", &operation);
            assert_eq!(tally.accepted_count("operation_of_blocked_task"), 0);
        }
    }

    #[test]
    fn a_task_is_blocked_behind_a_later_rows_unknown_operation() {
        let plan = later_plan();
        let mut fixture = later_row(OperationState::Unknown);
        fixture.send(4, MAIL);
        fixture.edit_operation(4, TRACKER, |operation| {
            operation.state = OperationState::Confirmed;
            operation.receipt = Some(receipt(TRACKER));
        });
        fixture.write(4, TRACKER, TRACKER);
        let tally = check_end(&fixture.snapshot(), &plan);
        assert!(tally.is_clean(), "{tally:?}");
        assert_eq!(tally.accepted_count("blocked_task"), 1);
        assert_eq!(tally.accepted_count("operation_of_blocked_task"), 0);
    }

    fn later_row(state: OperationState) -> Fixture {
        let mut fixture = final_state();
        fixture.push("alpha", &[ARRIVALS.as_slice(), &["r7"]].concat(), 8, 8);
        fixture.event(10, ("alpha", "r7"), EventStatus::Pending, Some(4), None);
        fixture.operation(4, MAIL, state, None);
        fixture
    }

    /// `plan.tasks[3]` corresponds to stored task 4.
    fn later_plan() -> ExpectedWork {
        let mut plan = expected();
        plan.tasks[3]
            .rows
            .push(row("r7", RowKind::Effect(destination(MAIL))));
        plan
    }

    #[test]
    fn a_planned_row_whose_delivery_has_two_events_has_no_event_in_either_key_order() {
        let r2 = Concern::Delivery(delivery("alpha", "r2"));
        let statuses = [EventStatus::Pending, EventStatus::Handled];
        for (key, planned, clause, concern) in [
            ("r1", 2, "I6.i", Concern::Planned(0)),
            ("r2", 1, "I6.g", r2),
        ] {
            for (id, status, bound, correlated, differs) in [0, 10]
                .into_iter()
                .flat_map(|id| statuses.map(|status| (id, status)))
                .flat_map(|(id, status)| [None, Some(planned), Some(5)].map(|to| (id, status, to)))
                .flat_map(|(id, status, to)| {
                    [None, Some(4)].map(|correlated| (id, status, to, correlated))
                })
                .flat_map(|(id, status, to, correlated)| {
                    [false, true].map(|differs| (id, status, to, correlated, differs))
                })
            {
                let case = format!(
                    "{key}: event {id}, {status:?}, bound to {bound:?}, correlation {correlated:?}, \
                     another payload {differs}"
                );
                let mut fixture = final_state();
                fixture.task(5, TaskState::Running, 1);
                fixture.event(id, ("alpha", key), status, bound, correlated);
                if differs {
                    fixture.redeliver(id);
                }
                let last = fixture.snapshot();
                let carried = last
                    .events()
                    .filter(|event| event.delivery_id == delivery("alpha", key));
                let hashes: std::collections::BTreeSet<_> =
                    carried.map(|event| event.payload_hash).collect();
                assert_eq!(hashes.len(), 1 + usize::from(differs), "{case}");
                let ended = [Violation::new("end_work", clause, concern.clone())];
                assert_eq!(end_work(&last, &expected()).violations, ended, "{case}");
                let twice = Concern::Delivery(delivery("alpha", key));
                let twice = [Violation::new("i1_c", "I1.c", twice)];
                assert_eq!(i1_c(&last).violations, twice, "{case}");
                assert!(end_intake(&last).is_clean(), "{case}");
                if correlated.is_none() {
                    assert_eq!(check_state(&last).violations, twice, "{case}");
                }
                fixture.event(id + 20, ("alpha", key), EventStatus::Handled, Some(1), None);
                let last = fixture.snapshot();
                let work = end_work(&last, &expected());
                assert_eq!(work.violations, ended, "{case}, a third");
                assert_eq!(i1_c(&last).violations, twice, "{case}, a third");
            }
        }
    }

    #[test]
    fn a_blocked_task_whose_first_row_has_two_events_exempts_no_operation() {
        let plan = later_plan();
        let open = Concern::Key(Key::Operation(operation_id(4, MAIL)));
        let statuses = [EventStatus::Pending, EventStatus::Handled];
        let states = [OperationState::Intended, OperationState::Dispatched];
        for (state, id, status, bound) in states
            .into_iter()
            .flat_map(|state| [0, 11].map(|id| (state, id)))
            .flat_map(|(state, id)| statuses.map(|status| (state, id, status)))
            .flat_map(|(state, id, status)| [None, Some(4)].map(|bound| (state, id, status, bound)))
        {
            let case = format!("{state:?}, event {id}, {status:?}, bound to {bound:?}");
            let mut fixture = later_row(state);
            fixture.event(id, ("alpha", "r6"), status, bound, None);
            let stuck = [Violation::new("end_operations", "I2.m", open.clone())];
            for events in [2, 3] {
                if events == 3 {
                    fixture.event(
                        id + 20,
                        ("alpha", "r6"),
                        EventStatus::Handled,
                        Some(4),
                        None,
                    );
                }
                let tally = end_operations(&fixture.snapshot(), &plan);
                assert_eq!(tally.violations, stuck, "{case}, {events} events");
                let exempt = tally.accepted_count("operation_of_blocked_task");
                assert_eq!(exempt, 0, "{case}, {events} events");
            }
        }
    }

    #[test]
    fn an_open_operation_beside_no_planned_blocker_fails_i2_m() {
        let plan = later_plan();
        let mut written = later_row(OperationState::Intended);
        written.write(4, TRACKER, TRACKER);
        let mut unplanned = final_state();
        unplanned.task(5, TaskState::Running, 1);
        unplanned.operation(5, TRACKER, OperationState::Unknown, None);
        unplanned.send(5, TRACKER);
        unplanned.operation(5, MAIL, OperationState::Dispatched, None);
        let mut finished = later_row(OperationState::Intended);
        finished.edit_task(4, |task| task.state = TaskState::Done);
        for (fixture, task) in [(written, 4), (unplanned, 5), (finished, 4)] {
            let tally = end_operations(&fixture.snapshot(), &plan);
            let open = Concern::Key(Key::Operation(operation_id(task, MAIL)));
            let stuck = tally
                .violations
                .iter()
                .filter(|found| found.clause == "I2.m");
            assert_eq!(
                stuck.map(|found| &found.concern).collect::<Vec<_>>(),
                [&open]
            );
            assert_eq!(tally.accepted_count("operation_of_blocked_task"), 0);
        }
        let mut unplanned = final_state();
        unplanned.task(5, TaskState::Running, 1);
        unplanned.operation(5, TRACKER, OperationState::Unknown, None);
        unplanned.send(5, TRACKER);
        unplanned.operation(5, MAIL, OperationState::Dispatched, None);
        let tally = check_end(&unplanned.snapshot(), &expected());
        let open = Concern::Key(Key::Operation(operation_id(5, MAIL)));
        assert_violation(&tally, "end_operations", "I2.m", &open);
        assert_eq!(tally.accepted_count("operation_of_blocked_task"), 0);
    }

    #[test]
    fn an_unknown_operation_never_sent_fails_i2_m() {
        let mut fixture = final_state();
        let tracker = fixture.held.get_mut(&destination(TRACKER));
        let sends = &mut tracker.expect("the tracker destination").1;
        sends.retain(|id| *id != operation_id(4, TRACKER));
        assert_only_end(&fixture, operations, "I2.m");
        let mail = fixture.held.get_mut(&destination(MAIL));
        mail.expect("the mail destination")
            .1
            .push(operation_id(4, TRACKER));
        assert_only_end(&fixture, operations, "I2.m");
        let mut unlogged = final_state();
        unlogged.operation(9, "audit", OperationState::Unknown, None);
        let operation = Concern::Key(Key::Operation(operation_id(9, "audit")));
        assert_violation(&operations(&unlogged), "end_operations", "I2.m", &operation);
    }

    #[test]
    fn an_open_wait_fails_end_waits() {
        let mut fixture = final_state();
        fixture.edit_wait(3, |wait| wait.state = WaitState::Open);
        let wait = Concern::Key(Key::Wait(correlation(3)));
        assert_violation(&waits(&fixture), "end_waits", "end_waits", &wait);
        assert_only(&check_end(&fixture.snapshot(), &expected()), "end_waits");
    }

    #[test]
    fn end_waits_requires_a_winner_in_the_wait_compartment() {
        let mut fixture = final_state();
        fixture.edit_event(7, |event| {
            event.compartment =
                CompartmentId::of(ScopeId::mint(at(1), 2).expect("inside the id range"));
        });
        let wait = Concern::Key(Key::Wait(correlation(1)));
        assert_violation(&waits(&fixture), "end_waits", "end_waits", &wait);
    }

    #[test]
    fn end_waits_counts_pending_completions_only_in_the_wait_compartment() {
        let elsewhere = CompartmentId::of(ScopeId::mint(at(1), 2).expect("inside the id range"));
        for state in [
            WaitState::Completed,
            WaitState::TimedOut,
            WaitState::Cancelled,
        ] {
            let mut fixture = Fixture::new(1_000);
            fixture.wait(1, 1, 500, state);
            fixture.event(
                1,
                ("replies", "winner"),
                EventStatus::Handled,
                Some(1),
                Some(1),
            );
            for bound in [None, Some(1)] {
                fixture.event(2, ("replies", "late"), EventStatus::Pending, bound, Some(1));
                assert_eq!(waits(&fixture).accepted_count("lost_completion_pending"), 1);
                fixture.edit_event(2, |event| event.compartment = elsewhere);
                let tally = waits(&fixture);
                assert!(tally.is_clean(), "{tally:?}");
                assert_eq!(
                    tally.accepted_count("lost_completion_pending"),
                    0,
                    "{state:?}, {bound:?}"
                );
            }
        }
    }

    #[test]
    fn a_completed_wait_without_its_tasks_handled_completion_fails_end_waits() {
        let mut pending = final_state();
        pending.edit_event(7, |event| event.status = EventStatus::Pending);
        let mut foreign = final_state();
        foreign.edit_event(7, |event| event.task = Some(task_id(2)));
        let mut unbound = final_state();
        unbound.edit_event(7, |event| event.task = None);
        let mut foreign_winner = pending.clone();
        let handled = EventStatus::Handled;
        foreign_winner.event(10, ("replies", "c4"), handled, Some(2), Some(1));
        let wait = Concern::Key(Key::Wait(correlation(1)));
        for fixture in [pending, foreign, unbound, foreign_winner] {
            let tally = waits(&fixture);
            assert_violation(&tally, "end_waits", "end_waits", &wait);
            assert_eq!(
                tally.accepted_count("lost_completion_pending"),
                1,
                "c2 alone"
            );
            let tally = check_end(&fixture.snapshot(), &expected());
            assert_violation(&tally, "end_waits", "end_waits", &wait);
        }
    }

    #[test]
    fn a_planned_task_left_unfinished_fails_i6_i() {
        let mut running = final_state();
        running.edit_task(1, |task| task.state = TaskState::Running);
        assert_only_end(&running, work, "I6.i");
        let mut unstored = final_state();
        unstored.remove(&Key::Event(event_id(1)));
        let mut written = final_state();
        written.write(4, TRACKER, TRACKER);
        let mut cancelled = final_state();
        cancelled.edit_task(4, |task| task.state = TaskState::Cancelled);
        for fixture in [&unstored, &written, &cancelled] {
            assert_only(&work(fixture), "I6.i");
        }
        let mut off_row = final_state();
        off_row.edit_task(1, |task| task.state = TaskState::Running);
        off_row.operation(1, MAIL, OperationState::Unknown, None);
        off_row.send(1, MAIL);
        let mut arrival_lost = final_state();
        arrival_lost.edit_task(1, |task| task.state = TaskState::Running);
        arrival_lost.remove(&Key::Event(event_id(2)));
        for fixture in [off_row, arrival_lost] {
            let tally = work(&fixture);
            let task = Concern::Key(Key::Task(task_id(1)));
            assert_violation(&tally, "end_work", "I6.i", &task);
            assert_eq!(tally.accepted_count("blocked_task"), 1, "task 4 alone");
        }
        let mut unplanned = expected();
        unplanned.tasks[2].cancelled = false;
        assert_only(&end_work(&final_state().snapshot(), &unplanned), "I6.i");
        let task = Concern::Key(Key::Task(task_id(4)));
        assert_violation(&work(&cancelled), "end_work", "I6.i", &task);
    }

    #[test]
    fn two_plan_entries_bound_to_one_task_fail_i6_i() {
        let mut fixture = final_state();
        fixture.edit_event(6, |event| event.task = Some(task_id(1)));
        let tally = work(&fixture);
        assert_violation(&tally, "end_work", "I6.i", &Concern::Planned(3));
        let tally = check_end(&fixture.snapshot(), &expected());
        assert_violation(&tally, "end_work", "I6.i", &Concern::Planned(3));
    }

    #[test]
    fn a_plan_entry_without_a_stored_task_or_without_a_row_fails_i6_i() {
        let mut dangling = final_state();
        dangling.remove(&Key::Task(task_id(2)));
        assert_violation(&work(&dangling), "end_work", "I6.i", &Concern::Planned(1));
        let mut plan = expected();
        plan.tasks.push(PlannedTask::new(Vec::new(), false));
        let tally = end_work(&final_state().snapshot(), &plan);
        assert_violation(&tally, "end_work", "I6.i", &Concern::Planned(4));
        assert_eq!(tally.premise_count("end_work"), 5);
    }

    #[test]
    fn a_completion_in_place_of_the_first_arrival_fails_i6_i() {
        let mut fixture = final_state();
        fixture.edit_event(4, |event| event.correlation_id = Some(correlation(2)));
        assert_violation(&work(&fixture), "end_work", "I6.i", &Concern::Planned(1));
    }

    #[test]
    fn a_done_task_with_an_open_row_fails_i6_g() {
        let mut pending = final_state();
        pending.edit_event(2, |event| event.status = EventStatus::Pending);
        let mut unrecorded = final_state();
        unrecorded.remove(&Key::Wait(correlation(1)));
        let mut foreign = final_state();
        foreign.edit_wait(2, |wait| wait.task = task_id(2));
        let mut rebound = final_state();
        rebound.edit_event(2, |event| event.task = Some(task_id(2)));
        let mut completion = final_state();
        completion.edit_event(2, |event| event.correlation_id = Some(correlation(1)));
        let mut first_pending = final_state();
        first_pending.edit_event(1, |event| event.status = EventStatus::Pending);
        let mut last_pending = final_state();
        last_pending.edit_event(3, |event| event.status = EventStatus::Pending);
        let edits = [pending, unrecorded, foreign, rebound, completion];
        for fixture in edits.iter().chain(&[first_pending, last_pending]) {
            assert_only_end(fixture, work, "I6.g");
        }
        let mut two_rows = final_state();
        two_rows.edit_event(2, |event| event.status = EventStatus::Pending);
        two_rows.edit_wait(2, |wait| wait.state = WaitState::Open);
        let tally = work(&two_rows);
        let open: Vec<_> = tally
            .violations
            .iter()
            .map(|found| &found.concern)
            .collect();
        let rows = ["r2", "r3"].map(|key| Concern::Delivery(delivery("alpha", key)));
        assert_eq!(open, rows.iter().collect::<Vec<_>>(), "{tally:?}");
        assert_clauses(&tally, &["I6.g", "I6.g"]);
        let mut unconfirmed = final_state();
        unconfirmed.edit_operation(1, TRACKER, |operation| {
            (operation.state, operation.receipt) = (OperationState::Unknown, None);
        });
        let mut unmade = final_state();
        unmade.remove(&Key::Operation(operation_id(1, TRACKER)));
        let mut open = final_state();
        open.edit_wait(1, |wait| wait.state = WaitState::Open);
        for fixture in [unconfirmed, unmade, open] {
            assert_only(&work(&fixture), "I6.g");
        }
        let r2 = Concern::Delivery(delivery("alpha", "r2"));
        assert_violation(&work(&edits[0]), "end_work", "I6.g", &r2);
    }

    #[test]
    fn each_effect_row_of_a_done_task_needs_the_operation_at_its_own_destination() {
        let mut plan = expected();
        plan.tasks[0]
            .rows
            .push(row("r7", RowKind::Effect(destination(MAIL))));
        let mut fixture = final_state();
        fixture.push("alpha", &[ARRIVALS.as_slice(), &["r7"]].concat(), 8, 8);
        fixture.event(10, ("alpha", "r7"), EventStatus::Handled, Some(1), None);
        let r7 = Concern::Delivery(delivery("alpha", "r7"));
        let tally = end_work(&fixture.snapshot(), &plan);
        assert_violation(&tally, "end_work", "I6.g", &r7);
        fixture.operation(1, MAIL, OperationState::Unknown, None);
        fixture.send(1, MAIL);
        let tally = end_work(&fixture.snapshot(), &plan);
        assert_violation(&tally, "end_work", "I6.g", &r7);
        fixture.edit_operation(1, MAIL, |operation| {
            operation.state = OperationState::Confirmed;
            operation.receipt = Some(receipt(MAIL));
        });
        fixture.write(1, MAIL, MAIL);
        let tally = check_end(&fixture.snapshot(), &plan);
        assert!(tally.is_clean(), "{tally:?}");
    }

    #[test]
    fn two_operations_of_one_task_at_one_destination_fail_i2_c() {
        let mut fixture = final_state();
        fixture.operation(5, TRACKER, OperationState::Confirmed, Some(TRACKER));
        fixture.edit_operation(5, TRACKER, |operation| operation.task = task_id(1));
        fixture.write(5, TRACKER, TRACKER);
        assert_only_end(&fixture, work, "I2.c");
        let r2 = Concern::Delivery(delivery("alpha", "r2"));
        assert_violation(&work(&fixture), "end_work", "I2.c", &r2);
    }

    #[test]
    fn a_second_operation_on_a_row_fails_i2_c_in_any_state() {
        let r2 = Concern::Delivery(delivery("alpha", "r2"));
        for state in [
            OperationState::Intended,
            OperationState::Dispatched,
            OperationState::Unknown,
            OperationState::Failed,
        ] {
            let mut fixture = final_state();
            fixture.operation(5, TRACKER, state, None);
            fixture.edit_operation(5, TRACKER, |operation| operation.task = task_id(1));
            assert_violation(&work(&fixture), "end_work", "I2.c", &r2);
        }
        let mut cancelled = final_state();
        cancelled.operation(5, MAIL, OperationState::Intended, None);
        cancelled.edit_operation(5, MAIL, |operation| operation.task = task_id(2));
        let r4 = Concern::Delivery(delivery("alpha", "r4"));
        assert_violation(&work(&cancelled), "end_work", "I2.c", &r4);
    }

    #[test]
    fn two_operations_on_a_row_of_a_blocked_task_fail_i2_c() {
        let mut fixture = final_state();
        fixture.operation(5, TRACKER, OperationState::Unknown, None);
        fixture.edit_operation(5, TRACKER, |operation| operation.task = task_id(4));
        fixture.send(5, TRACKER);
        let tally = check_end(&fixture.snapshot(), &expected());
        assert_only(&tally, "I2.c");
        assert_eq!(tally.accepted_count("blocked_task"), 1);
    }

    #[test]
    fn check_end_reports_in_the_order_of_its_functions() {
        let mut fixture = final_state();
        fixture.edit_wait(3, |wait| wait.state = WaitState::Open);
        fixture.remove(&Key::Event(event_id(4)));
        fixture.write(7, TRACKER, "orphan");
        let tally = check_end(&fixture.snapshot(), &expected());
        let order = ["end_intake", "end_operations", "end_waits", "end_work"];
        assert_eq!(functions(&tally), order, "{tally:?}");
    }

    #[test]
    fn a_lost_completion_stays_pending_beside_its_settled_wait() {
        let last = final_state().snapshot();
        let tally = end_waits(&last);
        assert!(tally.is_clean() && i3_a(&last).is_clean(), "{tally:?}");
        assert_eq!(tally.accepted_count("lost_completion_pending"), 1);
        let mut beside_open = final_state();
        beside_open.event(
            10,
            ("replies", "c4"),
            EventStatus::Pending,
            Some(1),
            Some(6),
        );
        beside_open.wait(6, 1, 5_000, WaitState::Open);
        let tally = waits(&beside_open);
        assert_eq!(
            tally.accepted_count("lost_completion_pending"),
            1,
            "{tally:?}"
        );
        let mut foreign = final_state();
        foreign.edit_event(8, |event| event.task = Some(task_id(2)));
        let tally = waits(&foreign);
        assert!(tally.is_clean(), "{tally:?}");
        assert_eq!(tally.accepted_count("lost_completion_pending"), 0);
        let mut handled = final_state();
        handled.event(10, ("replies", "c4"), EventStatus::Handled, None, Some(2));
        assert_eq!(waits(&handled).accepted_count("lost_completion_pending"), 1);
        let mut beside_cancelled = final_state();
        let pending = EventStatus::Pending;
        beside_cancelled.event(10, ("replies", "c4"), pending, Some(3), Some(3));
        let tally = waits(&beside_cancelled);
        assert_eq!(tally.accepted_count("lost_completion_pending"), 2);
        let mut second_loser = final_state();
        let pending = EventStatus::Pending;
        second_loser.event(10, ("replies", "c4"), pending, None, Some(1));
        let tally = waits(&second_loser);
        assert!(tally.is_clean(), "{tally:?}");
        assert_eq!(tally.accepted_count("lost_completion_pending"), 2);
    }

    #[test]
    fn a_pending_event_of_a_cancelled_task_is_accepted() {
        let mut fixture = final_state();
        fixture.edit_event(9, |event| event.status = EventStatus::Handled);
        let tally = work(&fixture);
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
        assert_eq!(tally.accepted_count("pending_event_of_stopped_task"), 1);
        fixture.edit_wait(3, |wait| wait.state = WaitState::Open);
        let r5 = Concern::Delivery(delivery("alpha", "r5"));
        assert_violation(&work(&fixture), "end_work", "I6.g", &r5);
    }

    #[test]
    fn a_planned_cancel_behind_an_unknown_operation_counts_once_as_blocked() {
        let mut fixture = final_state();
        fixture.edit_task(4, |task| task.state = TaskState::Cancelled);
        let last = fixture.snapshot();
        let mut plan = expected();
        plan.tasks[3].cancelled = true;
        let tally = check_end(&last, &plan);
        assert!(tally.is_clean(), "{tally:?}");
        assert_eq!(tally.accepted_count("blocked_task"), 1, "task 4 once");
        assert_eq!(
            tally.accepted_count("pending_event_of_stopped_task"),
            2,
            "r5 of task 3 and c3 of task 4, each once"
        );
        let tally = end_work(&last, &expected());
        assert_violation(
            &tally,
            "end_work",
            "I6.i",
            &Concern::Key(Key::Task(task_id(4))),
        );
        assert_eq!(tally.accepted_count("blocked_task"), 0);
    }

    #[test]
    fn a_task_behind_an_unknown_operation_with_a_send_is_blocked() {
        let last = final_state().snapshot();
        for cancelled in [false, true] {
            let mut plan = expected();
            plan.tasks[3].cancelled = cancelled;
            let tally = check_end(&last, &plan);
            assert!(tally.is_clean(), "{tally:?}");
            assert_eq!(
                tally.accepted_count("blocked_task"),
                1,
                "planned cancel {cancelled}"
            );
        }
        for held in [TaskState::Pending, TaskState::Waiting] {
            let mut fixture = final_state();
            fixture.edit_task(4, |task| task.state = held);
            let tally = check_end(&fixture.snapshot(), &expected());
            assert!(tally.is_clean(), "{held:?}: {tally:?}");
            assert_eq!(tally.accepted_count("blocked_task"), 1, "{held:?}");
        }
    }
}
