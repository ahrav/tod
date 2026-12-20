//! The task plan of the `tasks` scenario: its tasks, their rows, effect rows and the cancel set. The plan is a
//! value computed before the first step from the run's params stream, and it holds the expected work that the
//! end conditions read.

use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::ports::intake::Arrival;
use tod_core::predicates::{ExpectedWork, PlannedTask, Row, RowKind};
use tod_core::records::{
    CorrelationId, DeliveryId, DeliveryKey, DestinationId, EffectKind, EventKind, SourceId, TaskId,
};
use tod_core::verbs::EffectRequest;

use crate::faults::Profile;
use crate::plan_waits::{self, Class, Rows, WaitRow, Waits};
use crate::report::Word;
use crate::scenarios::{Push, View};
use crate::seed::{Stream, below, cohort, stream};

/// The fixture's two destinations, by fixture ordinal; its one source is `source()`.
pub const DESTINATIONS: [&str; 2] = ["mail", "tracker"];
/// No plan holds more rows than this, nor a task more than `MAX_TASK_ROWS`.
pub const MAX_ROWS: usize = 8;
pub const MAX_TASK_ROWS: u64 = 3;
/// A task holds one effect row at most at each destination.
pub const EFFECT_ROWS: u64 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowPlan {
    /// An effect row at the destination of this fixture ordinal.
    Effect(usize),
    Wait(WaitRow),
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
/// goal-serving tasks where `goal_pair` holds. With `cancel` the first finding-serving task is the cancel set
/// of one. With `probe` the scenario holds one slot beside the plan's slots, which probes the source's intake
/// health; the plan draws the same tasks with it and without it.
/// Enabling `operator` adds one `Operator` slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shape {
    pub slots: (u64, u64),
    pub tasks: (u64, u64),
    pub goal_pair: bool,
    pub cancel: bool,
    pub probe: bool,
    pub operator: bool,
    pub waits: Waits,
    pub profile: Profile,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskPlan {
    pub slots: usize,
    pub tasks: Vec<PlanTask>,
    pub closing: Closing,
    pub findings: usize,
    pub expected: ExpectedWork,
    pub ahead: bool,
    /// Each slot's run step tries in the fault phase, once each, a step and a park over the transaction
    /// bound, which name `BULK` intents.
    pub bulk: bool,
    pub bulk_named: bool,
    pub edge: bool,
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

/// `stored_task` returns the task ID bound to the unique event for planned task `task`'s first-row delivery.
#[must_use]
pub fn stored_task(view: &View<'_>, task: usize) -> Option<TaskId> {
    let event = view.world.unique_event(&delivery(task, 0))?;
    event.task.filter(|id| view.world.task(*id).is_some())
}

fn arrival(task: usize, row: usize, subjects: Vec<tod_core::records::SubjectId>) -> Arrival {
    let kind = EventKind::new("request").expect("a valid label");
    let key = delivery(task, row).key().clone();
    Arrival::new(key, kind, subjects, b"payload".to_vec())
}

/// A task's effect rows, at the two destinations in drawn order.
fn rows_of(params: &InMemoryEntropy, count: u64) -> Vec<RowPlan> {
    let first = usize::try_from(below(params, 2)).expect("0 or 1");
    let count = usize::try_from(count).expect("a small count");
    let at = |row: usize| RowPlan::Effect((first + row) % DESTINATIONS.len());
    (0..count).map(at).collect()
}

pub(crate) fn expected(tasks: &[PlanTask]) -> ExpectedWork {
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
    ExpectedWork::new(planned.collect())
}

impl TaskPlan {
    /// Draws the plan of case `case` at `seed` from the params stream, within `shape`'s sizes and at most
    /// `MAX_ROWS` rows. A cancelled task's operations close by `record_receipt` in odd cohorts and by
    /// `reconcile` in even ones.
    #[must_use]
    pub fn new(shape: &Shape, case: &str, seed: u64) -> Self {
        let waits = shape.waits;
        let effects = shape.cancel || shape.goal_pair;
        assert!(
            waits.rows != Rows::Waits || !effects,
            "shape.waits: wait rows alone beside a cancel set or a goal pair"
        );
        assert!(
            waits.rows != Rows::Effects || !waits.early_first,
            "shape.waits: early_first without wait rows"
        );
        let params = stream(case, seed, Stream::Params);
        let slots = usize::try_from(draw_in(&params, "slots", shape.slots, (2, 3))).expect("small");
        let reorder = shape.profile.words(seed).contains(&Word::Reorder);
        let goal = |_| PlanTask {
            finding: None,
            rows: vec![RowPlan::Effect(0)],
            cancelled: false,
        };
        let mut tasks: Vec<PlanTask> = (0..2).filter(|_| shape.goal_pair).map(goal).collect();
        let goals = 2 * u64::from(shape.goal_pair);
        let least = goals == 0 || shape.cancel || waits.rows == Rows::Mixed;
        let bounds = (u64::from(least), 4 - goals);
        let count = usize::try_from(draw_in(&params, "tasks", shape.tasks, bounds)).expect("small");
        for finding in 0..count {
            let used: usize = tasks.iter().map(|task| task.rows.len()).sum();
            let later = count - finding;
            let room = MAX_ROWS
                .checked_sub(used + later)
                .expect("a shape fits in MAX_ROWS rows");
            let room = u64::try_from(room).expect("a small count");
            let size = (1 + below(&params, MAX_TASK_ROWS)).min(room + 1);
            let rows = match waits.rows {
                Rows::Effects => rows_of(&params, size.min(EFFECT_ROWS)),
                _ => plan_waits::rows(&params, &waits, tasks.len(), size, finding == 0, reorder),
            };
            tasks.push(PlanTask {
                finding: Some(finding),
                rows,
                cancelled: shape.cancel && finding == 0,
            });
        }
        let closing = [Closing::Reconcile, Closing::RecordReceipt][usize::from(cohort(seed) % 2)];
        Self {
            slots,
            findings: count,
            expected: expected(&tasks),
            tasks,
            closing,
            ahead: shape.waits.ahead,
            bulk: false,
            bulk_named: false,
            edge: false,
        }
    }

    /// Each row's own arrival. A first row's arrival names its task's finding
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
            for row in 1..planned.rows.len() {
                pushes.push(Push {
                    source: 0,
                    ready: Box::new(move |view| stored_task(view, task).is_some()),
                    content: Box::new(move |view| {
                        let id = stored_task(view, task).expect("the task is stored");
                        arrival(task, row, Vec::new()).with_task(id)
                    }),
                });
            }
            pushes.extend(plan_waits::completions(task, &planned.rows));
        }
        pushes
    }

    pub fn crowded(&mut self) -> Option<CorrelationId> {
        let rows = &mut self.tasks.first_mut()?.rows;
        rows.iter_mut().find_map(|kind| {
            let RowPlan::Wait(wait) = kind else {
                return None;
            };
            (wait.class, wait.ahead) = (Class::Early, true);
            Some(wait.correlation)
        })
    }

    #[must_use]
    pub fn twin(correlation: CorrelationId) -> Push {
        Push {
            source: 0,
            ready: Box::new(|view| stored_task(view, 0).is_some()),
            content: Box::new(move |view| {
                let id = stored_task(view, 0).expect("the task is stored");
                let kind = EventKind::new("completion").expect("a valid label");
                Arrival::new(key("t0r0d"), kind, Vec::new(), b"done".to_vec())
                    .with_correlation_id(correlation)
                    .with_task(id)
            }),
        }
    }

    #[must_use]
    pub fn crossed(&self) -> Vec<Push> {
        let mut pushes = Vec::new();
        for (task, planned) in self.tasks.iter().enumerate().skip(1) {
            let wait = planned.rows.iter().find_map(|row| match row {
                RowPlan::Wait(wait) => Some(wait.correlation),
                RowPlan::Effect(_) => None,
            });
            let Some(correlation) = wait else {
                continue;
            };
            let other = task - 1;
            pushes.push(Push {
                source: 0,
                ready: Box::new(move |view| {
                    stored_task(view, other).is_some() && stored_task(view, task).is_some()
                }),
                content: Box::new(move |view| {
                    let id = stored_task(view, other).expect("the task is stored");
                    let kind = EventKind::new("completion").expect("a valid label");
                    Arrival::new(key(&format!("x{task}")), kind, Vec::new(), b"done".to_vec())
                        .with_task(id)
                        .with_correlation_id(correlation)
                }),
            });
        }
        pushes
    }
}

/// The count of intents in a step over the bound. With the step's fence, its task and one more entry (a
/// handled event, or a park's check of its witness wait) they are 66 entries, two more than a transaction
/// holds.
pub const BULK: usize = 63;

/// The `n`-th intent of a step over the bound at the destination of fixture ordinal `to`. Each has a kind
/// of its own, so each names an operation of its own.
#[must_use]
pub fn bulk_request(to: usize, n: usize) -> EffectRequest {
    let kind = EffectKind::new(&format!("bulk{n}")).expect("a valid label");
    EffectRequest::new(kind, destination(to), b"bulk".to_vec())
}

pub const SPARE: &str = "spare";

#[must_use]
pub fn spare_request(n: usize) -> EffectRequest {
    let kind = EffectKind::new(&format!("spare{n}")).expect("a valid label");
    let to = DestinationId::new(SPARE).expect("a valid destination");
    EffectRequest::new(kind, to, b"spare".to_vec())
}

/// An intent of `kind` `send` at the destination of fixture ordinal `to`, with `payload`.
#[must_use]
pub fn request(to: usize, payload: Vec<u8>) -> EffectRequest {
    let kind = EffectKind::new("send").expect("a valid label");
    EffectRequest::new(kind, destination(to), payload)
}
