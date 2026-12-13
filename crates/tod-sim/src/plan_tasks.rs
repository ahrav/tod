//! The task plan of the `tasks` scenario: its tasks, their rows, effect rows and the cancel set. The plan is a
//! value computed before the first step from the run's params stream, and it holds the expected work that the
//! end conditions read.

use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{Record, RecordStore};
use tod_core::predicates::{ExpectedWork, PlannedTask, Row, RowKind};
use tod_core::records::{
    DeliveryId, DeliveryKey, DestinationId, EffectKind, EventKind, SourceId, TaskId,
};
use tod_core::verbs::EffectRequest;

use crate::engine::STORE_START;
use crate::faults::Profile;
use crate::plan_waits::WaitRow;
use crate::report::Word;
use crate::scenarios::{Push, View};
use crate::seed::{Stream, below, cohort, stream};

/// The fixture's two destinations, by fixture ordinal; its one source is `source()`.
pub const DESTINATIONS: [&str; 2] = ["mail", "tracker"];
/// No plan holds more rows than this, nor a task more than `MAX_TASK_ROWS`.
pub const MAX_ROWS: usize = 8;
/// No plan holds more tasks than this, the pair of goal-serving tasks among them, nor more slots than
/// `MAX_SLOTS`; with one row for each task and two for the task of `both`, such a plan fits in `MAX_ROWS` rows.
pub const MAX_TASKS: u64 = 4;
pub const MAX_SLOTS: u64 = 3;
pub const MAX_TASK_ROWS: u64 = 3;
/// A task holds one effect row at most at each destination.
pub const EFFECT_ROWS: u64 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowPlan {
    /// An effect row at the destination of this fixture ordinal.
    Effect(usize),
    /// A wait row, with its wait and the arrival class of its completion.
    Wait(WaitRow),
}

/// The kinds of rows a plan draws: effect rows alone, wait rows alone, or both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rows {
    Effects,
    Waits,
    Mixed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanTask {
    /// The fixture ordinal of the finding the task serves; `None` for a goal-serving task.
    pub finding: Option<usize>,
    pub rows: Vec<RowPlan>,
    pub cancelled: bool,
}

/// The verb that closes a cancelled task's operation with a held write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Closing {
    RecordReceipt,
    Reconcile,
}

/// A case's sizes and rules for its plan. `tasks` bounds the count of finding-serving tasks, beside the pair of
/// goal-serving tasks where `goal_pair` holds. With `cancel` a finding-serving task of effect rows alone is the
/// cancel set of one: the first, or with `both` the second, since `both` gives the first one wait row and one
/// effect row at least. A shape holds one to `MAX_TASKS` tasks and one to `MAX_SLOTS` slots; `both` asks
/// `Rows::Mixed`, and `both` and `cancel` ask one finding-serving task each at the low bound. `TaskPlan::new`
/// refuses a shape that breaks a rule before its first draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shape {
    pub slots: (u64, u64),
    pub tasks: (u64, u64),
    pub rows: Rows,
    pub goal_pair: bool,
    pub cancel: bool,
    pub both: bool,
    /// The run step registers or requests every row's continuation ahead of its step.
    pub ahead: bool,
    pub profile: Profile,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskPlan {
    pub slots: usize,
    pub tasks: Vec<PlanTask>,
    pub closing: Closing,
    pub ahead: bool,
    pub findings: usize,
    pub expected: ExpectedWork,
}

fn draw_in(params: &InMemoryEntropy, name: &str, range: (u64, u64), max: (u64, u64)) -> u64 {
    let ((low, high), (least, most)) = (range, max);
    let fits = least <= low && low <= high && high <= most;
    assert!(fits, "shape.{name} {low}..={high} outside {least}..={most}");
    low + below(params, high - low + 1)
}

fn key(text: &str) -> DeliveryKey {
    DeliveryKey::new(text).expect("a valid delivery key")
}

#[must_use]
pub fn source() -> SourceId {
    SourceId::new("alpha").expect("a valid source")
}

#[must_use]
pub fn destination(ordinal: usize) -> DestinationId {
    DestinationId::new(DESTINATIONS[ordinal]).expect("a valid destination")
}

/// The delivery of row `row`'s own arrival in task `task`.
#[must_use]
pub fn delivery(task: usize, row: usize) -> DeliveryId {
    DeliveryId::new(source(), key(&format!("t{task}r{row}")))
}

/// The delivery of the completion of wait row `row` in task `task`.
#[must_use]
pub fn completion(task: usize, row: usize) -> DeliveryId {
    DeliveryId::new(source(), key(&format!("t{task}r{row}c")))
}

/// The task that the first row's event of planned task `task` is bound to, read through the host handle.
#[must_use]
pub fn stored_task(view: &View<'_>, task: usize) -> Option<TaskId> {
    let store = view.world.host().record_store();
    let row = store.event_by_delivery(&delivery(task, 0));
    let row = row.expect("the in-memory store answers every read")?;
    let Record::Event(event) = row.record() else {
        return None;
    };
    event.task
}

fn arrival(task: usize, row: usize, subjects: Vec<tod_core::records::SubjectId>) -> Arrival {
    let kind = EventKind::new("request").expect("a valid label");
    let key = delivery(task, row).key().clone();
    Arrival::new(key, kind, subjects, b"payload".to_vec())
}

/// A task's rows: effect rows at the two destinations in drawn order, one at most at each, and wait rows; with
/// `both` one wait row and one effect row at least, in drawn order. The first draw gives both the order of the
/// two kinds under `both` and the first destination. A mixed row drawn as an effect row takes a wait row once
/// both destinations are used.
///
/// # Panics
///
/// Where `rows` is `Rows::Effects` and `count` passes the count of destinations.
fn rows_of(
    params: &InMemoryEntropy,
    rows: Rows,
    count: u64,
    both: bool,
    reorder: bool,
) -> Vec<RowPlan> {
    let first = usize::try_from(below(params, 2)).expect("0 or 1");
    let mut kinds = Vec::new();
    for at in 0..count {
        let effects = kinds
            .iter()
            .filter(|kind| matches!(kind, RowPlan::Effect(_)))
            .count();
        let effect = match rows {
            Rows::Effects => true,
            Rows::Waits => false,
            Rows::Mixed if both && at < 2 => (at == 0) == (first == 0),
            Rows::Mixed => below(params, 2) == 0,
        };
        let room = effects < DESTINATIONS.len();
        assert!(
            room || rows != Rows::Effects,
            "an effect row for each destination at most"
        );
        kinds.push(if effect && room {
            RowPlan::Effect((first + effects) % DESTINATIONS.len())
        } else {
            RowPlan::Wait(WaitRow::draw(params, STORE_START, reorder))
        });
    }
    kinds
}

impl TaskPlan {
    /// Draws the plan of case `case` at `seed` from the params stream, within `shape`'s sizes and at most
    /// `MAX_ROWS` rows. A cancelled task's operations close by `record_receipt` in odd cohorts and by
    /// `reconcile` in even ones, and a wait row's completion arrives before its wait only where the profile
    /// enables `reorder` at `seed`.
    ///
    /// # Panics
    ///
    /// Before the first draw, where the shape's slot bounds stand outside one to `MAX_SLOTS` or are reversed,
    /// where its task bounds with the goal pair stand outside one to `MAX_TASKS` or are reversed, where `both`
    /// stands with rows other than `Rows::Mixed`, or where the low task bound gives `both` and `cancel` fewer
    /// than one finding-serving task each.
    #[must_use]
    pub fn new(shape: &Shape, case: &str, seed: u64) -> Self {
        let ((low, high), goals) = (shape.tasks, if shape.goal_pair { 2 } else { 0 });
        let tasks = low <= high
            && low.saturating_add(goals) >= 1
            && high.saturating_add(goals) <= MAX_TASKS;
        assert!(tasks, "a shape holds one to four tasks");
        let slots = (1..=shape.slots.1).contains(&shape.slots.0) && shape.slots.1 <= MAX_SLOTS;
        assert!(slots, "a shape holds one to three slots");
        assert!(
            !shape.both || shape.rows == Rows::Mixed,
            "`both` draws mixed rows"
        );
        let asked = u64::from(shape.both) + u64::from(shape.cancel);
        assert!(
            low >= asked,
            "`both` and `cancel` ask a finding-serving task each"
        );
        let params = stream(case, seed, Stream::Params);
        let slots = usize::try_from(draw_in(&params, "slots", shape.slots, (2, 3))).expect("small");
        let goal = |_| PlanTask {
            finding: None,
            rows: vec![RowPlan::Effect(0)],
            cancelled: false,
        };
        let mut tasks: Vec<PlanTask> = (0..2).filter(|_| shape.goal_pair).map(goal).collect();
        let goals = 2 * u64::from(shape.goal_pair);
        let bounds = (u64::from(goals == 0 || shape.cancel), 4 - goals);
        let count = usize::try_from(draw_in(&params, "tasks", shape.tasks, bounds)).expect("small");
        let cancelled = usize::from(shape.both);
        let reorder = shape.profile.words(seed).contains(&Word::Reorder);
        for finding in 0..count {
            let used: usize = tasks.iter().map(|task| task.rows.len()).sum();
            let later = count - finding;
            let room = MAX_ROWS
                .checked_sub(used + later)
                .expect("a shape fits in MAX_ROWS rows");
            let room = u64::try_from(room).expect("a small count");
            let cancel = shape.cancel && finding == cancelled;
            let both = shape.both && finding == 0;
            debug_assert!(
                room >= u64::from(both),
                "a shape of four tasks fits in MAX_ROWS rows"
            );
            let size = (1 + below(&params, MAX_TASK_ROWS)).min(room + 1);
            let kinds = if cancel { Rows::Effects } else { shape.rows };
            let size = match kinds {
                Rows::Effects => size.min(EFFECT_ROWS),
                Rows::Mixed if both => size.max(2),
                Rows::Waits | Rows::Mixed => size,
            };
            tasks.push(PlanTask {
                finding: Some(finding),
                rows: rows_of(&params, kinds, size, both, reorder),
                cancelled: cancel,
            });
        }
        let planned = tasks.iter().enumerate().map(|(at, task)| {
            let rows = task.rows.iter().enumerate().map(|(row, kind)| {
                let kind = match kind {
                    RowPlan::Effect(to) => RowKind::Effect(destination(*to)),
                    RowPlan::Wait(wait) => RowKind::Wait(wait.correlation),
                };
                Row::new(delivery(at, row), kind)
            });
            PlannedTask::new(rows.collect(), task.cancelled)
        });
        let closing = [Closing::Reconcile, Closing::RecordReceipt][usize::from(cohort(seed) % 2)];
        Self {
            slots,
            findings: count,
            expected: ExpectedWork::new(planned.collect()),
            tasks,
            closing,
            ahead: shape.ahead,
        }
    }

    /// Each row's own arrival, and each wait row's completion. A first row's arrival names its task's finding
    /// by fixture ordinal, or no subject for a goal-serving task; a later row's names its task and waits until
    /// the task is stored.
    #[must_use]
    pub fn arrivals(&self) -> Vec<Push> {
        let mut pushes = Vec::new();
        for (task, planned) in self.tasks.iter().enumerate() {
            let finding = planned.finding;
            pushes.push(Push {
                source: 0,
                ready: Box::new(|_| true),
                content: Box::new(move |view| {
                    let subjects = finding.map(|at| view.world.subject(at)).into_iter();
                    arrival(task, 0, subjects.collect())
                }),
            });
            for (row, kind) in planned.rows.iter().enumerate() {
                if row > 0 {
                    pushes.push(Push {
                        source: 0,
                        ready: Box::new(move |view| stored_task(view, task).is_some()),
                        content: Box::new(move |view| {
                            let id = stored_task(view, task).expect("the task is stored");
                            arrival(task, row, Vec::new()).with_task(id)
                        }),
                    });
                }
                if let RowPlan::Wait(wait) = kind {
                    pushes.extend(wait.completion(&completion(task, row)));
                }
            }
        }
        pushes
    }
}

/// An intent of `kind` `send` at the destination of fixture ordinal `to`, with `payload`.
#[must_use]
pub fn request(to: usize, payload: Vec<u8>) -> EffectRequest {
    let kind = EffectKind::new("send").expect("a valid label");
    EffectRequest::new(kind, destination(to), payload)
}
