//! The wait rows of the task plan: their correlation ids, deadlines and the completions around registration.
//! `rows` draws a task's rows from the params stream, and `completions` releases each completion by its
//! arrival class.

use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::ports::intake::Arrival;
use tod_core::records::{
    CorrelationId, DeliveryId, DeliveryKey, EventKind, EventStatus, Key, TaskState, Timestamp,
};

use crate::plan_tasks::{
    Closing, DESTINATIONS, EFFECT_ROWS, MAX_ROWS, RowPlan, TaskPlan, delivery, source, stored_task,
};
use crate::scenarios::{Push, View};
use crate::seed::{below, index};

/// A `KIND_PLAN` record encodes the plan's slot count in the high 32 bits and its closing verb in the low 32
/// bits (1 for `reconcile`).
pub const KIND_PLAN: u16 = 0x0520;
/// A `KIND_PLAN_TASK` record encodes one planned task: its finding's ordinal plus one (0 for a goal-serving
/// task) in the high 32 bits, 1 in bit 16 where the plan cancels it, and its row count in the low 16 bits.
pub const KIND_PLAN_TASK: u16 = 0x0521;
/// A `KIND_PLAN_ROW` record encodes one row: the task's ordinal in bits 40 to 47 and the row in bits 32 to 39.
/// An effect row holds its destination's ordinal in the low bits; a wait row holds 1 in bit 31, its class in
/// bits 8 to 15 and 1 in bit 0 where it is registered ahead of its step.
pub const KIND_PLAN_ROW: u16 = 0x0522;
/// A `KIND_PLAN_DEADLINE` record holds one wait row's planned deadline, in milliseconds after the store's time
/// at the request.
pub const KIND_PLAN_DEADLINE: u16 = 0x0523;

/// The run step adds the drawn duration to the store's time when it builds the wait request. A wait of 0 is
/// due at once; one of 1 stands one millisecond before its deadline until the store clock moves.
pub const DEADLINES_MS: [u64; 4] = [0, 1, 20_000, 50_000];

/// `Class` sets when the plan releases a wait row's completion relative to the wait's registration: `Early`
/// once the task is stored, with the registration held back until the completion is stored; `Racing` while
/// wait registration is in flight; `Late` once the wait is stored. A `Never` wait times out at its deadline.
/// The plan releases a `Reply` wait's completion once the event for the next row of the same task is
/// `Handled`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum Class {
    Early = 0,
    Racing = 1,
    Late = 2,
    Never = 3,
    Reply = 4,
}

pub const CLASSES: [Class; 4] = [Class::Early, Class::Racing, Class::Late, Class::Never];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WaitRow {
    pub correlation: CorrelationId,
    pub class: Class,
    pub deadline_ms: u64,
    /// The run step registers the wait with `register_wait` ahead of the row's step.
    pub ahead: bool,
}

/// `Mixed` draws each row's kind, with two effect rows at most a task; the first finding-serving task holds a
/// wait row first and an effect row second, so the plan holds both kinds and a cancelled first task has an
/// effect row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rows {
    Effects,
    Waits,
    Mixed,
}

/// When `ahead` is true, the run step registers each wait and requests each intent before the row's step.
/// A forced wait row has `class == Class::Early` and `ahead == true`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Waits {
    pub rows: Rows,
    pub ahead: bool,
    pub early_first: bool,
}

pub const EFFECTS_ONLY: Waits = Waits {
    rows: Rows::Effects,
    ahead: false,
    early_first: false,
};

#[must_use]
pub fn correlation(task: usize, row: usize) -> CorrelationId {
    assert!(row < MAX_ROWS, "row {row} outside {MAX_ROWS} rows");
    let ordinal = task
        .checked_mul(MAX_ROWS)
        .and_then(|base| base.checked_add(row));
    let ordinal =
        u128::try_from(ordinal.expect("a task ordinal inside usize")).expect("a small ordinal");
    CorrelationId::mint(Timestamp::from_millis(1), ordinal).expect("an id inside the range")
}

#[must_use]
pub fn completion(task: usize, row: usize) -> DeliveryId {
    let key = DeliveryKey::new(&format!("t{task}r{row}c")).expect("a valid delivery key");
    DeliveryId::new(source(), key)
}

fn draw_index(params: &InMemoryEntropy, len: usize) -> usize {
    index(below(params, wide(len)))
}

fn wide(value: usize) -> u64 {
    u64::try_from(value).expect("a small value")
}

/// When `waits.rows == Rows::Mixed` and `first` holds, `rows` produces at least two rows: a wait followed by
/// an effect.
pub(crate) fn rows(
    params: &InMemoryEntropy,
    waits: &Waits,
    task: usize,
    size: u64,
    first: bool,
    reorder: bool,
) -> Vec<RowPlan> {
    let mixed = waits.rows == Rows::Mixed;
    let size = usize::try_from(if mixed && first { size.max(2) } else { size }).expect("small");
    let start = draw_index(params, 2);
    let mut effects = 0;
    let mut rows = Vec::with_capacity(size);
    for row in 0..size {
        let drawn = mixed && draw_index(params, 2) == 1;
        let effect = if mixed && first && row < 2 {
            row == 1
        } else {
            drawn && wide(effects) < EFFECT_ROWS
        };
        if effect {
            rows.push(RowPlan::Effect((start + effects) % DESTINATIONS.len()));
            effects += 1;
            continue;
        }
        let classes = if reorder { &CLASSES[..] } else { &CLASSES[1..] };
        let class = classes[draw_index(params, classes.len())];
        let deadlines = if !reorder && class != Class::Never {
            &DEADLINES_MS[2..]
        } else {
            &DEADLINES_MS[..]
        };
        let deadline_ms = deadlines[draw_index(params, deadlines.len())];
        let early = waits.early_first && reorder && first && row == 0;
        rows.push(RowPlan::Wait(WaitRow {
            correlation: correlation(task, row),
            class: if early { Class::Early } else { class },
            deadline_ms,
            ahead: waits.ahead || early,
        }));
    }
    rows
}

/// Every class requires a stored task. For `Class::Racing` and `Class::Late`, cancellation satisfies the
/// registration condition.
fn released(view: &View<'_>, task: usize, wait: WaitRow) -> bool {
    let Some(id) = stored_task(view, task) else {
        return false;
    };
    let stored = view.world.read(&Key::Wait(wait.correlation)).is_some();
    let cancelled = view
        .world
        .task(id)
        .is_some_and(|held| held.state == TaskState::Cancelled);
    match wait.class {
        Class::Early => true,
        Class::Racing => view.registering(wait.correlation) || stored || cancelled,
        Class::Late => stored || cancelled,
        Class::Never => false,
        Class::Reply => answered(view, task, wait),
    }
}

fn answered(view: &View<'_>, task: usize, wait: WaitRow) -> bool {
    let row = (0..MAX_ROWS - 1).find(|&row| correlation(task, row) == wait.correlation);
    let event = row.and_then(|row| view.world.unique_event(&delivery(task, row + 1)));
    event.is_some_and(|event| event.status == EventStatus::Handled)
}

pub(crate) fn completions(task: usize, rows: &[RowPlan]) -> Vec<Push> {
    let mut pushes = Vec::new();
    for (row, kind) in rows.iter().enumerate() {
        let RowPlan::Wait(wait) = *kind else { continue };
        if wait.class == Class::Never {
            continue;
        }
        pushes.push(Push {
            source: 0,
            ready: Box::new(move |view| released(view, task, wait)),
            content: Box::new(move |view| {
                let id = stored_task(view, task).expect("the task is stored");
                let kind = EventKind::new("completion").expect("a valid label");
                let key = completion(task, row).key().clone();
                let arrival = Arrival::new(key, kind, Vec::new(), b"done".to_vec());
                arrival.with_correlation_id(wait.correlation).with_task(id)
            }),
        });
    }
    pushes
}

impl TaskPlan {
    #[must_use]
    pub fn decisions(&self) -> Vec<(u16, u64)> {
        let closing = u64::from(self.closing == Closing::Reconcile);
        let mut decisions = vec![(KIND_PLAN, (wide(self.slots) << 32) | closing)];
        for (at, task) in self.tasks.iter().enumerate() {
            let finding = task.finding.map_or(0, |finding| wide(finding) + 1);
            let cancelled = u64::from(task.cancelled) << 16;
            decisions.push((
                KIND_PLAN_TASK,
                (finding << 32) | cancelled | wide(task.rows.len()),
            ));
            for (row, kind) in task.rows.iter().enumerate() {
                let place = (wide(at) << 40) | (wide(row) << 32);
                match *kind {
                    RowPlan::Effect(to) => decisions.push((KIND_PLAN_ROW, place | wide(to))),
                    RowPlan::Wait(wait) => {
                        let class = u64::from(wait.class as u8);
                        let value = place | (1 << 31) | (class << 8) | u64::from(wait.ahead);
                        decisions.push((KIND_PLAN_ROW, value));
                        decisions.push((KIND_PLAN_DEADLINE, wait.deadline_ms));
                    }
                }
            }
        }
        decisions
    }
}

#[cfg(test)]
mod tests {
    use tod_core::verbs::StepEnd;

    use super::*;
    use crate::ports::Verb;
    use crate::roles::fixture::another;
    use crate::slot::Mark;
    use crate::world::testing::{A, rig};

    #[test]
    fn a_racing_completion_is_released_while_its_registration_is_in_flight() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let _ = another(&rig, &mut slot, "t0r0", 0);
        let id = correlation(0, 0);
        let wait = |class| WaitRow {
            correlation: id,
            class,
            deadline_ms: 1,
            ahead: false,
        };
        let mark = |verb| Mark {
            slot: A,
            verb,
            lease: None,
        };
        let step = Verb::CommitStep {
            then: StepEnd::Continue,
            handled: Vec::new(),
            waits: vec![id],
            destinations: Vec::new(),
        };
        let other = Verb::RegisterWait(correlation(0, 1));
        for (flight, registering) in [
            (Vec::new(), false),
            (vec![mark(other)], false),
            (vec![mark(Verb::RegisterWait(id))], true),
            (vec![mark(step)], true),
        ] {
            let view = View {
                world: &rig.shared.world,
                pushed: 0,
                in_flight: &flight,
            };
            assert_eq!(
                released(&view, 0, wait(Class::Racing)),
                registering,
                "{flight:?}"
            );
            assert!(!released(&view, 0, wait(Class::Late)), "{flight:?}");
            assert!(released(&view, 0, wait(Class::Early)), "{flight:?}");
            assert!(!released(&view, 0, wait(Class::Never)), "{flight:?}");
            assert!(
                !released(&view, 1, wait(Class::Early)),
                "task 1 is not stored"
            );
        }
        rig.engine.release();
    }

    fn view<'a>(rig: &'a crate::world::testing::Rig, flight: &'a [Mark]) -> View<'a> {
        View {
            world: &rig.shared.world,
            pushed: 0,
            in_flight: flight,
        }
    }

    fn wait(class: Class) -> WaitRow {
        WaitRow {
            correlation: correlation(0, 0),
            class,
            deadline_ms: 20_000,
            ahead: false,
        }
    }

    #[test]
    fn a_stored_wait_or_a_cancelled_task_releases_racing_and_late_completions() {
        use tod_core::predicates::{ExpectedWork, PlannedTask, Row, RowKind};

        use crate::plan_tasks::delivery;
        use crate::roles::claim;
        use crate::roles::fixture::park;

        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let (_, task) = another(&rig, &mut slot, "t0r0", 0);
        let row = Row::new(delivery(0, 0), RowKind::Wait(correlation(0, 0)));
        let expected = ExpectedWork::new(vec![PlannedTask::new(vec![row.clone()], false)]);
        assert_eq!(claim(&mut slot, &expected), Ok(crate::roles::Did::Acted));
        let held = |class| released(&view(&rig, &[]), 0, wait(class));
        assert!(!held(Class::Racing) && !held(Class::Late), "no wait stored");
        let deadline = Timestamp::from_millis(slot.world().store_time().as_millis() + 20_000);
        park(&rig, &mut slot, &row, deadline);
        assert_eq!(
            rig.shared.world.task(task).map(|held| held.state),
            Some(TaskState::Waiting)
        );
        assert!(
            held(Class::Racing) && held(Class::Late),
            "the wait is stored"
        );
        assert!(!held(Class::Never));
        rig.engine.release();

        let rig = crate::world::testing::rig();
        let mut slot = rig.slot(A, 0);
        let (_, task) = another(&rig, &mut slot, "t0r0", 0);
        let cancelled = slot.call(Verb::CancelTask(task), None, |k| k.cancel_task(task));
        assert!(cancelled.is_ok(), "{cancelled:?}");
        assert!(
            rig.shared
                .world
                .read(&Key::Wait(correlation(0, 0)))
                .is_none()
        );
        let held = |class| released(&view(&rig, &[]), 0, wait(class));
        assert!(
            held(Class::Racing) && held(Class::Late),
            "the task is cancelled"
        );
        assert!(!held(Class::Never));
        rig.engine.release();
    }

    #[test]
    fn a_correlated_first_row_event_names_no_stored_task() {
        use crate::world::testing::{arrival, source};

        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let (_, task) = another(&rig, &mut slot, "other", 0);
        let first = arrival("t0r0")
            .with_correlation_id(correlation(0, 1))
            .with_task(task);
        rig.shared.world.push(0, first);
        let taken = slot.call(Verb::Intake(source(0)), None, |k| k.intake(&source(0), 4));
        assert_eq!(taken.expect("an intake").stored.len(), 1);
        let view = view(&rig, &[]);
        assert_eq!(stored_task(&view, 0), None);
        assert!(!released(&view, 0, wait(Class::Early)));
        rig.engine.release();
    }
}
