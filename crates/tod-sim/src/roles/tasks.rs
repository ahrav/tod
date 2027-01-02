//! The role steps of the `tasks` scenario. A slot's step draws the order in which it tries the pump, the host
//! step and the run step, and the host and the run step each draw the order of their own actions, all from the
//! slot's workload stream.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use OperationState::{Confirmed, Dispatched, Intended};
use TaskState::Running;
use tod_core::ports::record_store::Record;
use tod_core::predicates::{PlannedTask, Snapshot};
use tod_core::records::{
    CorrelationId, DeliveryId, Event, EventId, EventStatus, Key, Operation, OperationId,
    OperationState, Receipt, Serves, Task, TaskId, TaskState,
};
use tod_core::verbs::{Lease, Step, StepEnd};
use tod_kernel::{DenialKind, KernelError};

use crate::plan_tasks::{
    BULK, Closing, MAX_ROWS, RowPlan, TaskPlan, bulk_request, delivery, destination, request,
};
use crate::plan_waits::WaitRow;
use crate::ports::{Found, Stage, Verb, hold};
use crate::report::{Failure, Word};
use crate::roles::intake::Pump;
use crate::roles::waits;
use crate::roles::{
    BIND_TOO_LARGE, Class, Did, MARK_TOO_LARGE, Role, attempt, claim, classify, fenced, finish,
    found, settled, sized, step_verb, windowed,
};
use crate::slot::{Attempt, Ground, Phase, SlotContext, open_wait};

// An order kind's value is the Lehmer code of the order drawn (see `order`). `SlotContext::pick` packs a pick
// kind's candidate count into the high 32 bits and the chosen ordinal into the low 32 bits.
/// The host order permutes `bind`, the receipt call and `cancel_task`.
pub const KIND_HOST_ORDER: u16 = 0x0500;
/// The run order permutes `claim`, the row's step, `dispatch`, finish and the repeated request.
pub const KIND_RUN_ORDER: u16 = 0x0501;
/// The bind pick's ordinal is the task's plan ordinal.
pub const KIND_BIND: u16 = 0x0502;
/// The receipt pick's ordinal is the task's plan ordinal times `MAX_ROWS` plus the row.
pub const KIND_RECEIPT: u16 = 0x0503;
/// The receipt verb the slot draws: 1 for `reconcile`, 0 for `record_receipt`.
pub const KIND_RECEIPT_VERB: u16 = 0x0504;
/// The slot order permutes the pump, the host step and the run step.
pub const KIND_ROLE_ORDER: u16 = 0x0505;
/// The cancel pick's ordinal is the task's plan ordinal.
pub const KIND_CANCEL: u16 = 0x0506;
/// The step form pick: ordinal 0 carries the intent inside the step, 1 requests it ahead of the step.
pub const KIND_AHEAD: u16 = 0x0508;
/// The dispatch pick's ordinal is the row within the lease's task.
pub const KIND_DISPATCH: u16 = 0x0509;
/// The repeated request's pick; its ordinal is the row within the lease's task.
pub const KIND_AGAIN: u16 = 0x050a;

/// The role side's witness counters, counted at the outcome through the slot context.
pub mod witness {
    pub const ROW_3_AGAIN: &str = "row3.again";
    pub const ROW_3_SUCCESSOR: &str = "row3.successor";
    pub const ROW_4_RECORD_RECEIPT: &str = "row4.record_receipt";
    pub const ROW_4_RECONCILE: &str = "row4.reconcile";
    pub const GOAL_PAIR: &str = "goal_pair";
    pub const RECEIPT_AGAIN: &str = "fault.receipt_again";
    /// A step returns `Ok` after naming a previously stored intent.
    pub const NAMED_STORED: &str = "step.named_stored";
    pub const BIND_HELD: &str = "authority.bind_held";
    pub const SEND_DENIED: &str = "authority.send_denied";
    pub const STEP_TOO_LARGE: [&str; 3] = [
        "bound.park_too_large",
        "bound.step_too_large",
        "bound.named_too_large",
    ];
    pub const STEP_OTHER: &str = "bound.step_other";
}

/// The order of `count` actions: one draw below `count!`, recorded under `kind`, read as a Lehmer code.
fn order(ctx: &mut SlotContext, kind: u16, count: usize) -> Vec<usize> {
    let total = (1..=u64::try_from(count).expect("a small count")).product();
    let code = ctx.draw(total);
    ctx.decide(kind, code);
    lehmer(code, count)
}

/// The permutation of `0..count` that `code`, below `count!`, names as a Lehmer code.
pub fn lehmer(mut code: u64, count: usize) -> Vec<usize> {
    let mut left: Vec<usize> = (0..count).collect();
    let mut order = Vec::with_capacity(count);
    while !left.is_empty() {
        let len = u64::try_from(left.len()).expect("a small count");
        order.push(left.remove(usize::try_from(code % len).expect("below a small count")));
        code /= len;
    }
    order
}

/// One action of a role step over the role's own state.
type Action<R> = fn(&mut R, &mut SlotContext) -> Result<Did, Failure>;

/// Runs `actions` in the drawn order up to the first that acts.
fn first_enabled<R>(
    role: &mut R,
    ctx: &mut SlotContext,
    kind: u16,
    actions: &[Action<R>],
) -> Result<Did, Failure> {
    for at in order(ctx, kind, actions.len()) {
        if actions[at](role, ctx)? == Did::Acted {
            return Ok(Did::Acted);
        }
    }
    Ok(Did::Idle)
}

/// The one event of `delivery`; two events resolve to none.
pub(crate) fn event_at<'a>(snapshot: &'a Snapshot, of: &DeliveryId) -> Option<&'a Event> {
    let mut events = snapshot.events().filter(|event| event.delivery_id == *of);
    let first = events.next()?;
    events.next().is_none().then_some(first)
}

/// The stored task that the first row's event of `planned` is bound to, where that event carries no correlation
/// id.
fn task_of<'a>(snapshot: &'a Snapshot, planned: &PlannedTask) -> Option<&'a Task> {
    let first = event_at(snapshot, &planned.rows.first()?.delivery)?;
    snapshot.task(first.correlation_id.is_none().then_some(first)?.task?)
}

/// The plan ordinal of the planned task whose stored task is `task`.
pub(crate) fn ordinal(snapshot: &Snapshot, plan: &TaskPlan, task: TaskId) -> Option<usize> {
    let planned = &plan.expected.tasks;
    let mut tasks = planned.iter().map(|planned| task_of(snapshot, planned));
    tasks.position(|held| held.is_some_and(|held| held.id == task))
}

/// The one operation of `task` at the destination of fixture ordinal `to`.
pub(crate) fn operation_at(snapshot: &Snapshot, task: TaskId, to: usize) -> Option<&Operation> {
    let to = destination(to);
    let ours = snapshot.operations();
    let mut ours = ours.filter(|op| op.task == task && op.destination == to);
    let first = ours.next()?;
    ours.next().is_none().then_some(first)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum NextRow {
    AllHandled,
    Blocked,
    Ready(usize, EventId),
}

pub(crate) fn next_row(view: &Snapshot, at: usize, rows: usize, task: TaskId) -> NextRow {
    for row in 0..rows {
        let event = event_at(view, &delivery(at, row)).filter(|event| event.task == Some(task));
        match event.map(|event| (event.status, event.id)) {
            Some((EventStatus::Handled, _)) => {}
            Some((EventStatus::Pending, id)) => return NextRow::Ready(row, id),
            _ => return NextRow::Blocked,
        }
    }
    NextRow::AllHandled
}

fn receipt_of(snapshot: &Snapshot, operation: &Operation) -> Option<Receipt> {
    let log = snapshot.destinations().get(&operation.destination)?;
    let mut writes = log.writes.iter();
    let write = writes.find(|write| write.operation == operation.id);
    write.map(|write| write.receipt.clone())
}

pub(super) fn payload(ctx: &SlotContext, held: &Operation) -> Option<Vec<u8>> {
    let blobs = ctx.world().host().ports().blob_store;
    let payload = blobs.get(held.compartment, &held.payload_hash);
    payload.ok().flatten()
}

fn succeeds(payload: &[u8], ours: &[Vec<u8>; 2]) -> bool {
    let named = |own: &Vec<u8>| payload.len() == own.len() && payload[16..] == own[16..];
    ours.iter().any(named) && payload[..16] != ours[0][..16]
}

/// The store version of the record under `key`, read through the host handle.
pub(crate) fn version(ctx: &SlotContext, key: &Key) -> Option<u64> {
    let snapshot = ctx.world().snapshot();
    snapshot.records().get(key).map(|held| held.version())
}

/// Reports `duplicate` where a repeated action answered `Ok` and moved the record it targets from `before`.
pub(crate) fn changed_again(ctx: &mut SlotContext, again: bool, key: &Key, before: Option<u64>) {
    if again && version(ctx, key) != before {
        ctx.changed(Word::Duplicate);
    }
}

/// `moved` reads the store after the call only for `IllegalTransition`.
pub(crate) fn class_after(
    ctx: &SlotContext,
    error: &KernelError,
    moved: impl FnOnce(&Snapshot) -> bool,
) -> Result<Option<Class>, Failure> {
    let illegal = matches!(error, KernelError::IllegalTransition);
    classify(error, illegal && moved(&ctx.world().snapshot())).map(Some)
}

pub(crate) fn not_running(task: TaskId) -> impl FnOnce(&Snapshot) -> bool {
    move |snapshot| matches!(snapshot.task(task), Some(held) if held.state != Running)
}

fn step_moved(
    task: TaskId,
    park: bool,
    wait: Option<CorrelationId>,
) -> impl FnOnce(&Snapshot) -> bool {
    move |view| {
        let new = wait.is_some_and(|id| view.wait(id).is_none());
        let admitted = if new {
            Ground::Step { task, park, wait }.holds(view)
        } else {
            open_wait(view, task, wait)
        };
        not_running(task)(view) || (park && !admitted)
    }
}

/// `Some(Some(event))` selects the step; `Some(None)` selects the call ahead of the step under attempt `name`.
pub(crate) fn step_form(
    ctx: &mut SlotContext,
    (at, row): (usize, usize),
    event: EventId,
    (name, required): (&'static str, bool),
    stored: bool,
) -> Option<Option<EventId>> {
    let step = !ctx.tried(Attempt("step", at, row)) && (stored || !required);
    let step = step.then_some((0, Some(event)));
    let ahead = (!stored && !ctx.tried(Attempt(name, at, row))).then_some((1, None));
    ctx.pick(KIND_AHEAD, step.into_iter().chain(ahead).collect())
}

fn done(task: TaskId) -> impl FnOnce(&Snapshot) -> bool {
    move |snapshot| matches!(snapshot.task(task), Some(held) if held.state == TaskState::Done)
}

fn stored_with(ctx: &SlotContext, key: &Key, receipt: &Receipt) -> bool {
    let held = ctx.world().read(key);
    matches!(held, Some(Record::Operation(op)) if op.state == Confirmed && op.receipt.as_ref() == Some(receipt))
}

/// One slot of the `tasks` scenario: the pump, the host step and the run step. Each step of the slot draws the
/// order in which it tries the three, one draw below six from the slot's workload stream that is recorded under
/// `KIND_ROLE_ORDER` as a Lehmer code over the list pump, host, run. The step tries them in that order up to the
/// first that acts, and tries no further role once the slot is dead.
/// When `plan.worker` is true, `step_noting` reports `Did::Idle` to `tried` for each pump or run turn it reaches.
pub struct Slot {
    pump: Pump,
    host: Host,
    run: Run,
}

impl Slot {
    /// All `Run` instances for a scenario share one `Sending` set.
    #[must_use]
    pub(crate) fn all(plan: &Arc<TaskPlan>) -> Vec<Self> {
        let sending = Sending::default();
        let standing = Arc::default();
        let slot = |_| Self {
            pump: Pump {
                batch: 1..=3,
                hold: Box::new(|_| false),
            },
            host: Host::new(Arc::clone(plan)),
            run: Run {
                standing: Arc::clone(&standing),
                ..Run::new(Arc::clone(plan), Arc::clone(&sending))
            },
        };
        (0..plan.slots).map(slot).collect()
    }

    /// `tried` identifies roles by fixed index: 0 for `pump`, 1 for `host`, and 2 for `run`.
    pub(crate) fn step_noting(
        &mut self,
        ctx: &mut SlotContext,
        mut tried: impl FnMut(&SlotContext, usize, Did),
    ) -> Result<Did, Failure> {
        for at in order(ctx, KIND_ROLE_ORDER, 3) {
            let did = match at {
                0 | 2 if self.host.plan.worker => Did::Idle,
                0 => self.pump.step(ctx)?,
                1 => self.host.step(ctx)?,
                _ => self.run.step(ctx)?,
            };
            tried(ctx, at, did);
            if did == Did::Acted || ctx.is_dead() {
                return Ok(did);
            }
        }
        Ok(Did::Idle)
    }
}

impl Role for Slot {
    fn step(&mut self, ctx: &mut SlotContext) -> Result<Did, Failure> {
        self.step_noting(ctx, |_, _, _| ())
    }
}

/// The host step: `bind`; `reconcile` or `record_receipt` for a held write, and `record_receipt` once more after
/// `Confirmed`; the planned `cancel_task`, and the plan's closing verb for each operation of the cancelled task
/// with a held write.
///
/// The crate builds each `Host` over a plan that `TaskPlan::new` drew, inside `scenarios::tasks::run_shape`.
/// Another crate names the type and reaches neither its constructor nor its plan:
///
/// ```no_run
/// use std::sync::Arc;
/// use tod_sim::plan_tasks::TaskPlan;
/// use tod_sim::roles::{Role, tasks::Host};
/// use tod_sim::scenarios::tasks::{I2, I2_SHAPE};
/// let plan = Arc::new(TaskPlan::new(&I2_SHAPE, I2, 0));
/// fn role(host: Host) -> Box<dyn Role> {
///     Box::new(host)
/// }
/// ```
///
/// ```compile_fail,E0624
/// use std::sync::Arc;
/// use tod_sim::plan_tasks::TaskPlan;
/// use tod_sim::roles::tasks::Host;
/// use tod_sim::scenarios::tasks::{I2, I2_SHAPE};
/// let plan = Arc::new(TaskPlan::new(&I2_SHAPE, I2, 0));
/// let _ = Host::new(plan);
/// ```
///
/// ```compile_fail,E0616
/// fn plan(host: &tod_sim::roles::tasks::Host) {
///     let _ = &host.plan;
/// }
/// ```
pub struct Host {
    pub(crate) plan: Arc<TaskPlan>,
    /// The operations whose receipt this slot recorded once more after `Confirmed`.
    again: BTreeSet<OperationId>,
}

/// Which receipt call a held write takes: a late one for an operation that is not `Confirmed`, the closing verb
/// for one of a task that the plan cancelled, or one more after `Confirmed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    Late,
    Close,
    Again,
}

impl Host {
    #[must_use]
    pub(crate) const fn new(plan: Arc<TaskPlan>) -> Self {
        Self {
            plan,
            again: BTreeSet::new(),
        }
    }

    /// The stored tasks of the plan, by plan ordinal.
    fn tasks(&self, snapshot: &Snapshot) -> Vec<Option<(TaskId, TaskState)>> {
        let planned = self.plan.expected.tasks.iter();
        let held =
            planned.map(|planned| task_of(snapshot, planned).map(|task| (task.id, task.state)));
        held.collect()
    }

    fn bind(&mut self, ctx: &mut SlotContext) -> Result<Did, Failure> {
        if self.plan.worker {
            return Ok(Did::Idle);
        }
        let snapshot = ctx.world().snapshot();
        let mut candidates = Vec::new();
        for at in 0..self.plan.tasks.len() {
            let event = event_at(&snapshot, &delivery(at, 0)).filter(|event| event.task.is_none());
            if let Some(event) = event.filter(|_| !ctx.tried(Attempt("bind", at, 0))) {
                candidates.push((at, (at, event.id)));
            }
        }
        let Some((at, event)) = ctx.pick(KIND_BIND, candidates) else {
            return Ok(Did::Idle);
        };
        attempt(ctx, Attempt("bind", at, 0), |ctx| {
            let bound = ctx.call(Verb::Bind(event), None, |kernel| kernel.bind(event));
            if matches!(bound, Ok(None)) {
                ctx.count(witness::BIND_HELD);
            }
            let Err(error) = bound else {
                return Ok(None);
            };
            Ok(Some(sized(ctx, &error, BIND_TOO_LARGE)?))
        })
    }

    /// A receipt call for a held write: for an operation that is not `Confirmed` and whose task the plan does not
    /// cancel, `reconcile` or `record_receipt` by a draw; for one of a task that the plan cancels, once the task
    /// reads `Cancelled`, the plan's closing verb; and where the run enables `duplicate`, `record_receipt` once
    /// more for a `Confirmed` operation, once for each operation.
    ///
    /// `Form::Close` earns the verb's `row4` witness when the verb returns `Confirmed` and a subsequent keyed
    /// read finds the operation `Confirmed` with the held write's receipt. `Form::Again` earns
    /// `fault.receipt_again` from `record_receipt` under the same answer and read.
    fn receipt(&mut self, ctx: &mut SlotContext) -> Result<Did, Failure> {
        let snapshot = ctx.world().snapshot();
        let tasks = self.tasks(&snapshot);
        let mut candidates = Vec::new();
        for (at, task) in tasks.iter().enumerate() {
            let Some((task, state)) = *task else { continue };
            for (row, kind) in self.plan.tasks[at].rows.iter().enumerate() {
                let RowPlan::Effect(to) = *kind else { continue };
                let found = operation_at(&snapshot, task, to);
                let found = found.and_then(|held| Some((held, receipt_of(&snapshot, held)?)));
                let Some((held, receipt)) = found else {
                    continue;
                };
                let again = ctx.enabled(Word::Duplicate) && !self.again.contains(&held.id);
                let form = match held.state {
                    Confirmed if again => Form::Again,
                    Confirmed => continue,
                    _ if !self.plan.tasks[at].cancelled => Form::Late,
                    _ if state == TaskState::Cancelled => Form::Close,
                    _ => continue,
                };
                let key = Attempt("receipt", at, row);
                if !ctx.tried(key) {
                    candidates.push((at * MAX_ROWS + row, (key, form, held.id, receipt)));
                }
            }
        }
        let Some((key, form, id, receipt)) = ctx.pick(KIND_RECEIPT, candidates) else {
            return Ok(Did::Idle);
        };
        let drawn = ctx.draw(2);
        let verb = match form {
            Form::Late if drawn == 1 => Closing::Reconcile,
            Form::Late | Form::Again => Closing::RecordReceipt,
            Form::Close => self.plan.closing,
        };
        ctx.decide(KIND_RECEIPT_VERB, u64::from(verb == Closing::Reconcile));
        attempt(ctx, key, |ctx| {
            let target = Key::Operation(id);
            let before = version(ctx, &target);
            let answered = match verb {
                Closing::RecordReceipt => ctx.call(Verb::RecordReceipt(id), None, |kernel| {
                    kernel.record_receipt(id, receipt.clone())
                }),
                Closing::Reconcile => {
                    ctx.call(Verb::Reconcile(id), None, |kernel| kernel.reconcile(id))
                }
            };
            let state = match answered {
                Ok(state) => state,
                Err(error) => return classify(&error, false).map(Some),
            };
            if form == Form::Again {
                self.again.insert(id);
            }
            changed_again(ctx, form == Form::Again, &target, before);
            let counter = match (form, verb) {
                (Form::Again, Closing::RecordReceipt) => Some(witness::RECEIPT_AGAIN),
                (Form::Close, Closing::RecordReceipt) => Some(witness::ROW_4_RECORD_RECEIPT),
                (Form::Close, Closing::Reconcile) => Some(witness::ROW_4_RECONCILE),
                (Form::Late, _) | (Form::Again, Closing::Reconcile) => None,
            };
            let counter = counter.filter(|_| state == Confirmed);
            let counter = counter.filter(|_| stored_with(ctx, &target, &receipt));
            if let Some(counter) = counter {
                ctx.count(counter);
            }
            Ok(None)
        })
    }

    /// The planned `cancel_task` on a task that is neither `Done` nor `Cancelled`, once `sends` holds an
    /// operation of the task.
    fn cancel(&mut self, ctx: &mut SlotContext) -> Result<Did, Failure> {
        let snapshot = ctx.world().snapshot();
        let mut candidates = Vec::new();
        for (at, task) in self.tasks(&snapshot).into_iter().enumerate() {
            let Some((task, state)) = task else { continue };
            let sent = snapshot.operations().any(|held| {
                let log = snapshot.destinations().get(&held.destination);
                held.task == task && log.is_some_and(|log| log.sends.contains(&held.id))
            });
            let open = !matches!(state, TaskState::Done | TaskState::Cancelled);
            let key = Attempt("cancel", at, 0);
            if self.plan.tasks[at].cancelled && open && sent && !ctx.tried(key) {
                candidates.push((at, (key, task)));
            }
        }
        let Some((key, task)) = ctx.pick(KIND_CANCEL, candidates) else {
            return Ok(Did::Idle);
        };
        attempt(ctx, key, |ctx| {
            let verb = Verb::CancelTask(task);
            let Err(error) = ctx.call(verb, None, |kernel| kernel.cancel_task(task)) else {
                return Ok(None);
            };
            class_after(ctx, &error, done(task))
        })
    }
}

impl Role for Host {
    fn step(&mut self, ctx: &mut SlotContext) -> Result<Did, Failure> {
        let actions: [Action<Self>; 4] = [Self::bind, Self::receipt, Self::cancel, waits::settle];
        first_enabled(self, ctx, KIND_HOST_ORDER, &actions)
    }
}

/// The run step: `claim`; the step for the next open row, with the row's intent carried inside it or requested
/// ahead of it; `dispatch`; finish; and, where the run enables `duplicate`, a request made again with new bytes
/// for a row that already has an operation.
///
/// The crate builds each `Run` as it builds each `Host`, and another crate reaches neither its constructor nor
/// its plan:
///
/// ```no_run
/// use std::sync::Arc;
/// use tod_sim::plan_tasks::TaskPlan;
/// use tod_sim::roles::{Role, tasks::Run};
/// use tod_sim::scenarios::tasks::{I2, I2_SHAPE};
/// let plan = Arc::new(TaskPlan::new(&I2_SHAPE, I2, 0));
/// fn role(run: Run) -> Box<dyn Role> {
///     Box::new(run)
/// }
/// ```
///
/// ```compile_fail,E0624
/// use std::sync::Arc;
/// use tod_sim::plan_tasks::TaskPlan;
/// use tod_sim::roles::tasks::Run;
/// use tod_sim::scenarios::tasks::{I2, I2_SHAPE};
/// let plan = Arc::new(TaskPlan::new(&I2_SHAPE, I2, 0));
/// let _ = Run::new(plan, Default::default());
/// ```
///
/// ```compile_fail,E0616
/// fn plan(run: &tod_sim::roles::tasks::Run) {
///     let _ = &run.plan;
/// }
/// ```
pub struct Run {
    pub(crate) plan: Arc<TaskPlan>,
    /// The rows, by plan ordinal and row, that this slot requested again.
    again: BTreeSet<(usize, usize)>,
    sending: Sending,
    bulk: [bool; 3],
    standing: Arc<AtomicUsize>,
}

/// The operations of planned-cancel tasks whose `dispatch` a slot holds in flight. The run roles of one
/// scenario share one set.
pub(crate) type Sending = Arc<Mutex<BTreeSet<OperationId>>>;

const SENDING: &str = "the dispatches in flight";

/// `Run::step_row` skips the three bulk forms while `standing` is at least `STANDING`.
const STANDING: usize = 2;

/// The lease's task with its plan ordinal, where the slot holds a lease value on a planned task.
pub(crate) struct Held {
    pub(crate) lease: Lease,
    pub(crate) at: usize,
    pub(crate) view: Snapshot,
}

impl Run {
    #[must_use]
    pub(crate) fn new(plan: Arc<TaskPlan>, sending: Sending) -> Self {
        Self {
            plan,
            again: BTreeSet::new(),
            sending,
            bulk: [true; 3],
            standing: Arc::default(),
        }
    }

    fn held(&self, ctx: &SlotContext) -> Option<Held> {
        let lease = ctx.lease()?.clone();
        let view = ctx.world().snapshot();
        let at = ordinal(&view, &self.plan, lease.task)?;
        Some(Held { lease, at, view })
    }

    /// The row's event is `Handled` and bound to the lease's task.
    fn handled(held: &Held, row: usize) -> bool {
        let event = event_at(&held.view, &delivery(held.at, row));
        event.is_some_and(|event| super::handled(event, held.lease.task))
    }

    /// The step for the first row whose event is not handled, once that event reads as bound to the lease's
    /// task. Its intent is named in the step also where it was stored ahead of it.
    fn step_row(&mut self, ctx: &mut SlotContext) -> Result<Did, Failure> {
        let Some(held) = self.held(ctx) else {
            return Ok(Did::Idle);
        };
        let rows = &self.plan.tasks[held.at].rows;
        let bulk = self.plan.bulk
            && ctx.phase() == Phase::Fault
            && self.standing.load(Ordering::Relaxed) < STANDING;
        let (row, event) = match next_row(&held.view, held.at, rows.len(), held.lease.task) {
            NextRow::Ready(row, event) => (row, event),
            NextRow::Blocked => return Ok(Did::Idle),
            NextRow::AllHandled => {
                if bulk && self.bulk[0] && open_wait(&held.view, held.lease.task, None) {
                    return self.over_the_bound(ctx, &held, 0, MAX_ROWS, None);
                }
                return waits::park(ctx, &held, rows);
            }
        };
        let form = if self.bulk[1] { 1 } else { 2 };
        let new = |wait: WaitRow| held.view.wait(wait.correlation).is_none();
        let fits = form == 1 || matches!(rows[row], RowPlan::Wait(wait) if new(wait));
        if bulk && self.bulk[form] && fits {
            if !ctx.tried(Attempt("bulk", held.at, row)) {
                return self.over_the_bound(ctx, &held, form, row, Some(event));
            }
            self.bulk[form] = false;
        }
        let to = match rows[row] {
            RowPlan::Effect(to) => to,
            RowPlan::Wait(wait) => return waits::step_row(ctx, &held, row, wait, event),
        };
        let stored = operation_at(&held.view, held.lease.task, to).is_some();
        let ahead = ("request", self.plan.ahead);
        let Some(step) = step_form(ctx, (held.at, row), event, ahead, stored) else {
            return Ok(Did::Idle);
        };
        self.request(ctx, &held, row, to, step)
    }

    /// `form` 0 parks with an existing open wait. Forms 1 and 2 handle `event` and name the wait when `row` selects
    /// `RowPlan::Wait`. Form 1 continues; form 2 parks.
    fn over_the_bound(
        &mut self,
        ctx: &mut SlotContext,
        held: &Held,
        form: usize,
        row: usize,
        event: Option<EventId>,
    ) -> Result<Did, Failure> {
        self.bulk[form] = false;
        let named = match self.plan.tasks[held.at].rows.get(row) {
            Some(RowPlan::Wait(wait)) => Some(waits::request(ctx, wait, false)),
            _ => None,
        };
        let (task, id) = (held.lease.task, named.as_ref().map(|w| w.correlation_id));
        let parks = form != 1;
        let then = if parks {
            StepEnd::Park
        } else {
            StepEnd::Continue
        };
        let intents = (0..BULK).map(bulk_request).collect();
        let (handled, waits) = (event.into_iter().collect(), named.into_iter().collect());
        let step = Step::new(handled, waits, intents, then);
        attempt(ctx, Attempt("bulk", held.at, row), |ctx| {
            let verb = step_verb(&step);
            self.standing.fetch_add(1, Ordering::Relaxed);
            let answer = fenced(ctx, verb, |kernel, lease| kernel.commit_step(lease, step));
            self.standing.fetch_sub(1, Ordering::Relaxed);
            match answer {
                Some(Err(error @ KernelError::TooLarge)) => {
                    ctx.count(witness::STEP_TOO_LARGE[form]);
                    windowed(&error, ctx.window(Stage::Cut)).map(Some)
                }
                Some(Err(error)) => {
                    ctx.count(witness::STEP_OTHER);
                    class_after(ctx, &error, step_moved(task, parks, id))
                }
                Some(Ok(())) if parks => {
                    ctx.drop_lease();
                    Ok(None)
                }
                Some(Ok(())) | None => Ok(None),
            }
        })
    }

    /// `request_effect` for the row, or with `step` the step that handles that event and carries the intent.
    /// A repeat `request_effect` earns `row3.successor` when the call returns `Ok` and the stored payload
    /// satisfies `succeeds(bytes, &ours)`.
    fn request(
        &mut self,
        ctx: &mut SlotContext,
        held: &Held,
        row: usize,
        to: usize,
        step: Option<EventId>,
    ) -> Result<Did, Failure> {
        let stored = operation_at(&held.view, held.lease.task, to);
        let payload = stored.and_then(|held| payload(ctx, held));
        let id = ctx.worker().to_bytes();
        let own = |mark: &str| [&id[..], format!("t{}r{row}{mark}", held.at).as_bytes()].concat();
        let ours = [own(""), own("a")];
        let again = stored.is_some() && step.is_none();
        let named = stored.is_some() && step.is_some();
        let bytes = match payload.as_ref() {
            Some(bytes) if again => ours[usize::from(*bytes == ours[0])].clone(),
            Some(bytes) if ours.contains(bytes) => bytes.clone(),
            _ => ours[0].clone(),
        };
        let successor = again && payload.as_ref().is_some_and(|bytes| succeeds(bytes, &ours));
        let effect = request(to, bytes);
        let (task, before) = (held.lease.task, stored.map(|held| held.payload_hash));
        let name = if step.is_some() { "step" } else { "request" };
        attempt(ctx, Attempt(name, held.at, row), |ctx| {
            let answer = match step {
                Some(event) => {
                    let step = Step::new(vec![event], Vec::new(), vec![effect], StepEnd::Continue);
                    let verb = step_verb(&step);
                    fenced(ctx, verb, |kernel, lease| kernel.commit_step(lease, step))
                }
                None => {
                    let verb = Verb::RequestEffect(destination(to));
                    let answer = fenced(ctx, verb, |kernel, lease| {
                        kernel.request_effect(lease, effect)
                    });
                    if let Some(Ok(_)) = answer {
                        found(ctx, Found::Sent)?;
                    }
                    answer.map(|answer| answer.map(|_| ()))
                }
            };
            match answer {
                Some(Ok(())) => {
                    if again {
                        self.again.insert((held.at, row));
                        let now = ctx.world().snapshot();
                        let after = operation_at(&now, task, to).map(|held| &held.payload_hash);
                        if after != before.as_ref() {
                            ctx.changed(Word::Duplicate);
                        }
                    }
                    let counters = [
                        (again, witness::ROW_3_AGAIN),
                        (successor, witness::ROW_3_SUCCESSOR),
                        (named, witness::NAMED_STORED),
                    ];
                    for (_, counter) in counters.into_iter().filter(|(counted, _)| *counted) {
                        ctx.count(counter);
                    }
                    Ok(None)
                }
                Some(Err(error)) => class_after(ctx, &error, not_running(task)),
                None => Ok(None),
            }
        })
    }

    /// While the write is held, `dispatch` skips the operation if the plan cancels its task. It skips such an
    /// operation also while a slot's `dispatch` of it is in flight, and holds the operation's id in `sending`
    /// across its own fenced call.
    fn dispatch(&mut self, ctx: &mut SlotContext) -> Result<Did, Failure> {
        let Some(held) = self.held(ctx) else {
            return Ok(Did::Idle);
        };
        let planned = &self.plan.tasks[held.at];
        let mut candidates = Vec::new();
        for (row, kind) in planned.rows.iter().enumerate() {
            let RowPlan::Effect(to) = *kind else { continue };
            let Some(operation) = operation_at(&held.view, held.lease.task, to) else {
                continue;
            };
            let open = matches!(operation.state, Intended | Dispatched);
            let written = receipt_of(&held.view, operation).is_some();
            let in_flight = || hold(&self.sending, SENDING).contains(&operation.id);
            let key = Attempt("dispatch", held.at, row);
            if open
                && Self::handled(&held, row)
                && !(planned.cancelled && (written || in_flight()))
                && !ctx.tried(key)
            {
                candidates.push((row, (key, operation.id)));
            }
        }
        let Some((key, operation)) = ctx.pick(KIND_DISPATCH, candidates) else {
            return Ok(Did::Idle);
        };
        attempt(ctx, key, |ctx| {
            if planned.cancelled {
                hold(&self.sending, SENDING).insert(operation);
            }
            let sent = fenced(ctx, Verb::Dispatch(operation), |kernel, lease| {
                kernel.dispatch(lease, operation)
            });
            hold(&self.sending, SENDING).remove(&operation);
            if let Some(answer) = &sent {
                settled(ctx, operation, answer)?;
            }
            let error = sent.and_then(Result::err);
            if matches!(error, Some(KernelError::Denied(DenialKind::Publish))) {
                ctx.count(witness::SEND_DENIED);
            }
            let Some(error) = error else {
                return Ok(None);
            };
            Ok(Some(sized(ctx, &error, MARK_TOO_LARGE)?))
        })
    }

    /// A request made again, once for each row, where the run enables `duplicate`.
    fn again(&mut self, ctx: &mut SlotContext) -> Result<Did, Failure> {
        let held = ctx.enabled(Word::Duplicate).then(|| self.held(ctx));
        let Some(held) = held.flatten() else {
            return Ok(Did::Idle);
        };
        let mut candidates = Vec::new();
        for (row, kind) in self.plan.tasks[held.at].rows.iter().enumerate() {
            let (stored, open) = match *kind {
                RowPlan::Effect(to) => {
                    let stored = operation_at(&held.view, held.lease.task, to).is_some();
                    (stored, !ctx.tried(Attempt("request", held.at, row)))
                }
                RowPlan::Wait(wait) => {
                    let stored = held.view.wait(wait.correlation);
                    let stored = stored.is_some_and(|stored| stored.task == held.lease.task);
                    (stored, !ctx.tried(Attempt("register", held.at, row)))
                }
            };
            if stored && open && !self.again.contains(&(held.at, row)) {
                candidates.push((row, (row, *kind)));
            }
        }
        let Some((row, kind)) = ctx.pick(KIND_AGAIN, candidates) else {
            return Ok(Did::Idle);
        };
        match kind {
            RowPlan::Effect(to) => self.request(ctx, &held, row, to, None),
            RowPlan::Wait(wait) => {
                waits::register(ctx, &held, row, wait, None, Some(&mut self.again))
            }
        }
    }

    fn finish(&mut self, ctx: &mut SlotContext) -> Result<Did, Failure> {
        let did = finish(ctx, &self.plan.expected)?;
        if did == Did::Idle {
            return Ok(did);
        }
        let snapshot = ctx.world().snapshot();
        let goal = |at: usize| {
            let held = task_of(&snapshot, &self.plan.expected.tasks[at]);
            let done = held.filter(|held| held.state == TaskState::Done)?;
            let operation = operation_at(&snapshot, done.id, 0)?;
            (done.serves == Serves::Goal).then_some((done.compartment, operation.id))
        };
        let goals = (0..self.plan.tasks.len()).filter(|&at| self.plan.tasks[at].finding.is_none());
        let pair: Option<Vec<_>> = goals.map(goal).collect();
        let pair = pair.as_deref();
        if pair.is_some_and(|pair| matches!(pair, [one, two] if one.0 == two.0 && one.1 != two.1)) {
            ctx.count(witness::GOAL_PAIR);
        }
        Ok(did)
    }
}

impl Role for Run {
    fn step(&mut self, ctx: &mut SlotContext) -> Result<Did, Failure> {
        let actions: [Action<Self>; 5] = [
            |run, ctx| claim(ctx, &run.plan.expected),
            Self::step_row,
            Self::dispatch,
            Self::finish,
            Self::again,
        ];
        first_enabled(self, ctx, KIND_RUN_ORDER, &actions)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::*;
    use crate::plan_tasks::PlanTask;
    use crate::plan_waits::{completion, correlation};
    use crate::ports::scripted::{Scripted, Seen};
    use crate::ports::{Grant, Method, Outcome, SlotId};
    use crate::ports::{Stage, Window};
    use crate::report::FailureId;
    use crate::roles::faults::grant_delivery;
    use crate::roles::fixture::{
        another, before_calls, methods_since, past, planned, row_event, starts, step_and_dispatch,
        step_to,
    };
    use crate::roles::tests::windowed_rig;
    use crate::scenarios::tasks::{I2, I2_SHAPE};
    use crate::slot::{grounds, opens};
    use crate::world::World;
    use crate::world::testing::{A, B, Rig, START, arrival, rig, source, to};
    use tod_core::ports::entropy::InMemoryEntropy;
    use tod_core::ports::record_store::{
        Expect, Record, RecordStore, TRANSACTION_BOUND, Transaction, Versioned,
    };
    use tod_core::predicates::{ExpectedWork, PlannedTask, Row, RowKind};
    use tod_core::records::{
        Authority, CancelRule, DeliveryKey, Scope, ScopeId, Trigger, Wait, WaitState, WorkerId,
    };
    use tod_kernel::Kernel;

    /// A plan of one goal-serving task with one effect row at the first destination. With `closing` the plan
    /// cancels the task and closes its operation by that verb.
    fn plan(expected: ExpectedWork, closing: Option<Closing>) -> Arc<TaskPlan> {
        Arc::new(TaskPlan {
            tasks: vec![PlanTask {
                finding: None,
                rows: vec![RowPlan::Effect(0)],
                cancelled: closing.is_some(),
            }],
            closing: closing.unwrap_or(Closing::Reconcile),
            expected,
            slots: 2,
            findings: 0,
            ahead: false,
            bulk: false,
            worker: false,
            calls: None,
        })
    }

    /// One entry of a script: a port method, and what runs ahead of the slot's next call of that method with
    /// the engine and the call's ordinal among the slot's port calls.
    type Ahead = (Method, Box<dyn FnOnce(&Scripted, u32) + Send>);

    /// Runs the entries of `entries`, in order, each ahead of the next port call of `slot` of its method.
    fn script(rig: &Rig, slot: SlotId, entries: Vec<Ahead>) {
        let entries = Arc::new(Mutex::new(VecDeque::from(entries)));
        let first = before_calls(rig, slot);
        for nth in first..first + 48 {
            let (engine, entries) = (Arc::downgrade(&rig.engine), Arc::clone(&entries));
            rig.engine.nest(slot, nth, move || {
                let engine = engine.upgrade().expect("the rig is running");
                let seen = engine.seen();
                let Some(Seen::Before(_, call)) = seen.last() else {
                    panic!("a nested step runs ahead of a port call");
                };
                let mut left = hold(&entries, "the script");
                let due = left.front().is_some_and(|entry| entry.0 == call.method);
                let entry = if due { left.pop_front() } else { None };
                drop(left);
                if let Some((_, act)) = entry {
                    act(&engine, nth);
                }
            });
        }
    }

    /// The entry that grants `slot`'s next `method` call `ApplyAndFail`.
    fn lose(slot: SlotId, method: Method) -> Ahead {
        let grant = move |engine: &Scripted, nth| engine.grant(slot, nth, Grant::ApplyAndFail);
        (method, Box::new(grant))
    }

    fn refuse(slot: SlotId, method: Method) -> Ahead {
        let grant = move |engine: &Scripted, nth| engine.grant(slot, nth, Grant::FailBefore);
        (method, Box::new(grant))
    }

    fn stored(world: &World, id: OperationId) -> Operation {
        let Some(Record::Operation(held)) = world.read(&Key::Operation(id)) else {
            panic!("the stored operation");
        };
        held
    }

    /// The schedule of the short round's C15. The outer holder's first `dispatch` applies its mark and answers
    /// `Unavailable`, so the operation stands `Dispatched` with no write. Ahead of the destination lookup of
    /// its second `dispatch`, the other slot takes the task over and takes its run step's `dispatch`, whose
    /// first delivery loses its answer.
    fn nested_takeover(closing: Option<Closing>) -> Nested {
        let rig = rig();
        let world = Arc::clone(&rig.shared.world);
        let mut outer = rig.slot(A, 0);
        let (planned, task) = another(&rig, &mut outer, "t0r0", 0);
        let expected = ExpectedWork::new(vec![planned]);
        let plan = plan(expected.clone(), closing);
        let mut runs = Slot::all(&plan).into_iter().map(|slot| slot.run);
        let mut first = runs.next().expect("the first slot's run step");
        let second = runs.next().expect("the second slot's run step");
        assert_eq!(claim(&mut outer, &expected), Ok(Did::Acted));
        let expiry = outer.lease().expect("a lease").expires_at;
        let id = step_to(&rig, &mut outer, task, &expected.tasks[0].rows[0]);
        let nested = Arc::new(Mutex::new((rig.slot(B, 0), second, None)));
        let (inner, clock, work) = (Arc::clone(&nested), Arc::clone(&world), expected);
        let takeover = move |_: &Scripted, _| {
            let mut inner = hold(&inner, "the nested slot");
            let (slot, run, did) = &mut *inner;
            clock.move_store(past(expiry));
            assert_eq!(claim(slot, &work), Ok(Did::Acted));
            assert_eq!(slot.lease().map(|lease| lease.task), Some(task));
            *did = Some(run.dispatch(slot));
        };
        script(
            &rig,
            A,
            vec![
                lose(A, Method::Commit),
                (Method::Lookup, Box::new(takeover)),
            ],
        );
        script(&rig, B, vec![lose(B, Method::Deliver)]);
        assert_eq!(first.dispatch(&mut outer), Ok(Did::Acted));
        let marked = stored(&world, id);
        assert_eq!(marked.state, Dispatched, "{closing:?}: the mark applied");
        assert!(!world.holds_write(&marked), "{closing:?}: no send yet");
        assert_eq!(first.dispatch(&mut outer), Ok(Did::Acted));
        Nested {
            rig,
            plan,
            task,
            id,
            inner: nested,
        }
    }

    /// After the outer holder's second `dispatch`, `inner` holds the takeover slot, its `Run`, and its nested
    /// `dispatch` result.
    struct Nested {
        rig: Rig,
        plan: Arc<TaskPlan>,
        task: TaskId,
        id: OperationId,
        inner: Arc<Mutex<Taken>>,
    }

    type Taken = (SlotContext, Run, Option<Result<Did, Failure>>);

    #[test]
    fn a_nested_dispatch_leaves_a_planned_cancel_write_to_the_closing_verb() {
        for (closing, counter) in [
            (Closing::RecordReceipt, witness::ROW_4_RECORD_RECEIPT),
            (Closing::Reconcile, witness::ROW_4_RECONCILE),
        ] {
            let Nested {
                rig,
                plan,
                task,
                id,
                inner,
            } = nested_takeover(Some(closing));
            let world = Arc::clone(&rig.shared.world);
            let mut inner = hold(&inner, "the nested slot");
            let (slot, run, did) = &mut *inner;
            assert_ne!(
                stored(&world, id).state,
                Confirmed,
                "{closing:?}: the outer dispatch confirmed a nested slot's write ahead of the cancel"
            );
            assert_eq!(*did, Some(Ok(Did::Idle)), "{closing:?}: in flight");
            assert_eq!(run.dispatch(slot), Ok(Did::Acted), "{closing:?}");
            let mut host = Host::new(plan);
            assert_eq!(host.cancel(slot), Ok(Did::Acted), "{closing:?}");
            let state = world.task(task).map(|held| held.state);
            assert_eq!(state, Some(TaskState::Cancelled), "{closing:?}");
            let held = stored(&world, id);
            assert_eq!(held.state, OperationState::Unknown, "{closing:?}");
            assert!(world.holds_write(&held), "{closing:?}: a held write");
            assert_eq!(host.receipt(slot), Ok(Did::Acted), "{closing:?}");
            let closed = stored(&world, id);
            let receipt = receipt_of(&world.snapshot(), &closed);
            assert!(receipt.is_some(), "{closing:?}");
            assert_eq!((closed.state, &closed.receipt), (Confirmed, &receipt));
            assert_eq!(slot.counters().get(counter), Some(&1), "{closing:?}");
            rig.engine.release();
        }
    }

    /// For a task that the plan leaves running, the nested `dispatch` enters the verb and its delivery writes
    /// at the destination. Slot B's write precedes slot A's destination lookup.
    #[test]
    fn a_nested_dispatch_outside_the_cancel_set_enters_the_verb() {
        let Nested { rig, id, inner, .. } = nested_takeover(None);
        let world = Arc::clone(&rig.shared.world);
        let inner = hold(&inner, "the nested slot");
        assert_eq!(inner.2, Some(Ok(Did::Acted)), "the nested dispatch");
        let delivered = |seen: &Seen| match seen {
            Seen::Before(slot, call) => *slot == B && call.method == Method::Deliver,
            _ => false,
        };
        assert!(rig.engine.seen().iter().any(delivered), "a nested delivery");
        let held = stored(&world, id);
        assert!(world.holds_write(&held), "a held write");
        let receipt = receipt_of(&world.snapshot(), &held);
        assert!(receipt.is_some());
        assert_eq!((held.state, &held.receipt), (Confirmed, &receipt));
        rig.engine.release();
    }

    #[test]
    fn the_run_steps_of_one_scenario_share_one_sending_set() {
        let mut counts = BTreeSet::new();
        for seed in 0..64 {
            let plan = Arc::new(TaskPlan::new(&I2_SHAPE, I2, seed));
            let slots = Slot::all(&plan);
            assert_eq!(slots.len(), plan.slots, "seed {seed}");
            counts.insert(slots.len());
            let shared = &slots[0].run.sending;
            for slot in &slots {
                assert!(Arc::ptr_eq(&slot.run.sending, shared), "seed {seed}");
                assert!(Arc::ptr_eq(&slot.run.plan, &plan), "seed {seed}");
                assert!(Arc::ptr_eq(&slot.host.plan, &plan), "seed {seed}");
            }
            let other = Slot::all(&plan);
            let apart = !Arc::ptr_eq(&other[0].run.sending, shared);
            assert!(apart, "seed {seed}: one set for each scenario");
        }
        assert_eq!(counts, BTreeSet::from([2, 3]), "the slot counts drawn");
    }

    #[test]
    fn a_successor_is_another_worker_s_encoding_of_the_row() {
        let own = |id: u8, text: &str| [&[id; 16][..], text.as_bytes()].concat();
        let ours = [own(1, "t0r0"), own(1, "t0r0a")];
        for (payload, counted) in [
            (own(2, "t0r0"), true),
            (own(2, "t0r0a"), true),
            (own(1, "t0r0"), false),
            (own(1, "t0r0a"), false),
            (own(2, "t0r1"), false),
            (own(2, "t1r0a"), false),
            (own(2, "t0r0b"), false),
            (own(2, ""), false),
            (b"x".to_vec(), false),
            (Vec::new(), false),
        ] {
            assert_eq!(succeeds(&payload, &ours), counted, "{payload:?}");
        }
    }

    #[test]
    fn a_successor_s_credit_is_earned_by_its_own_request_and_by_no_step() {
        for step in [true, false] {
            let rig = rig();
            let world = Arc::clone(&rig.shared.world);
            let mut first = rig.slot(A, 0);
            let (planned, task) = another(&rig, &mut first, "t0r0", 0);
            let expected = ExpectedWork::new(vec![planned]);
            let plan = plan(expected.clone(), None);
            let mut runs = Slot::all(&plan).into_iter().map(|slot| slot.run);
            let mut ahead = runs.next().expect("the first slot's run step");
            let mut successor = runs.next().expect("the second slot's run step");
            assert_eq!(claim(&mut first, &expected), Ok(Did::Acted));
            assert_eq!(ask(&mut ahead, &mut first, None), Ok(Did::Acted));
            let built = payload(&first, &world.task_operations(task)[0]).expect("a payload");
            assert_eq!(built[..16], first.worker().to_bytes(), "step={step}");
            world.move_store(past(first.lease().expect("a lease").expires_at));
            let mut second = rig.slot(B, 0);
            assert_eq!(claim(&mut second, &expected), Ok(Did::Acted));
            assert_ne!(second.worker(), first.worker(), "step={step}");
            let event = row_event(&rig, task, &expected.tasks[0].rows[0]);
            let did = ask(&mut successor, &mut second, step.then_some(event));
            assert_eq!(did, Ok(Did::Acted), "step={step}");
            if step {
                let named = payload(&second, &world.task_operations(task)[0]).expect("a payload");
                assert_eq!(named[..16], second.worker().to_bytes(), "step={step}");
            }
            let count = |name| second.counters().get(name).copied().unwrap_or(0);
            let names = [
                witness::ROW_3_SUCCESSOR,
                witness::ROW_3_AGAIN,
                witness::NAMED_STORED,
            ];
            let earned = if step { [0, 0, 1] } else { [1, 1, 0] };
            assert_eq!(names.map(count), earned, "step={step}");
            assert!(first.counters().is_empty(), "step={step}");
            rig.engine.release();
        }
    }

    /// Puts `task` again through the host handle with `state`.
    fn store_state(world: &World, task: TaskId, state: TaskState) {
        let store = world.host().record_store();
        let row = store.get(&Key::Task(task)).unwrap().unwrap();
        let Record::Task(mut held) = row.record().clone() else {
            panic!("a task under its key");
        };
        held.state = state;
        let put = Transaction::new().put(Record::Task(held), Expect::Version(row.version()));
        store.commit(put).unwrap();
    }

    /// For each task state, whether `IllegalTransition` reads as a move under `reading`; then the same for a
    /// task that the store does not hold. Every reading that is no move is an unclassified error.
    fn moves<R: FnOnce(&Snapshot) -> bool>(reading: fn(TaskId) -> R) -> Vec<bool> {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let (_, task) = planned(&rig, &mut slot);
        let absent = TaskId::mint(START, 77).expect("an id");
        let mut moves = Vec::new();
        let stored = [
            TaskState::Pending,
            Running,
            TaskState::Waiting,
            TaskState::Done,
            TaskState::Cancelled,
        ];
        for state in stored.map(Some).into_iter().chain([None]) {
            let read = state.map_or(absent, |state| {
                store_state(&rig.shared.world, task, state);
                task
            });
            let class = class_after(&slot, &KernelError::IllegalTransition, reading(read));
            match &class {
                Ok(class) => assert_eq!(*class, Some(Class::Moved), "{state:?}"),
                Err(failure) => assert_eq!(failure.id, FailureId::UnclassifiedError, "{state:?}"),
            }
            moves.push(class.is_ok());
        }
        moves
    }

    #[test]
    fn a_request_or_a_step_reads_a_move_from_a_stored_task_that_is_not_running() {
        assert_eq!(moves(not_running), [true, false, true, true, true, false]);
    }

    #[test]
    fn a_cancel_reads_a_move_from_a_done_task_alone() {
        assert_eq!(moves(done), [false, false, false, true, false, false]);
    }

    #[test]
    fn an_error_other_than_illegal_transition_leaves_the_store_unread() {
        let rig = rig();
        let slot = rig.slot(A, 0);
        let read =
            |_: &Snapshot| -> bool { panic!("the reading runs for IllegalTransition alone") };
        let class = class_after(&slot, &KernelError::Unavailable, read);
        assert_eq!(class, Ok(Some(Class::Unavailable)));
    }

    /// The slot's lease value on the planned task, with the request `Run::request` makes for row 0.
    fn ask(run: &mut Run, slot: &mut SlotContext, step: Option<EventId>) -> Result<Did, Failure> {
        let held = run.held(slot).expect("a lease value on the planned task");
        run.request(slot, &held, 0, 0, step)
    }

    /// The bytes of a request follow the stored payload. A repeat sends this worker's encoding that differs
    /// from it, also behind a repeat whose commit applied and answered `Unavailable`; the step of the worker
    /// that built the stored payload restates it.
    #[test]
    fn a_request_s_bytes_follow_the_stored_payload() {
        let rig = rig();
        let world = Arc::clone(&rig.shared.world);
        let mut slot = rig.slot(A, 0);
        let (planned, task) = another(&rig, &mut slot, "t0r0", 0);
        let expected = ExpectedWork::new(vec![planned]);
        let mut run = Run::new(plan(expected.clone(), None), Sending::default());
        assert_eq!(claim(&mut slot, &expected), Ok(Did::Acted));
        let event = row_event(&rig, task, &expected.tasks[0].rows[0]);
        let id = slot.worker().to_bytes();
        let ours = ["t0r0", "t0r0a"].map(|text| [&id[..], text.as_bytes()].concat());
        let sent = |slot: &SlotContext| payload(slot, &world.task_operations(task)[0]);
        let count = |slot: &SlotContext, name| slot.counters().get(name).copied().unwrap_or(0);

        assert_eq!(ask(&mut run, &mut slot, None), Ok(Did::Acted));
        assert_eq!(sent(&slot).as_ref(), Some(&ours[0]), "the first request");

        script(&rig, A, vec![lose(A, Method::Commit)]);
        assert_eq!(ask(&mut run, &mut slot, None), Ok(Did::Acted));
        assert_eq!(sent(&slot).as_ref(), Some(&ours[1]), "the repeat applied");
        assert_eq!(
            count(&slot, witness::ROW_3_AGAIN),
            0,
            "and answered an error"
        );
        assert!(slot.take_changed().is_empty(), "so it reports no word");

        assert_eq!(ask(&mut run, &mut slot, Some(event)), Ok(Did::Acted));
        assert_eq!(sent(&slot).as_ref(), Some(&ours[1]), "the step restates");
        assert_eq!(count(&slot, witness::NAMED_STORED), 1);

        assert_eq!(ask(&mut run, &mut slot, None), Ok(Did::Acted));
        assert_eq!(
            sent(&slot).as_ref(),
            Some(&ours[0]),
            "the repeat made again"
        );
        assert_eq!(count(&slot, witness::ROW_3_AGAIN), 1);
        assert_eq!(slot.take_changed(), [Word::Duplicate].into());
        rig.engine.release();
    }

    /// A repeat for an operation past `Intended` replaces nothing. A receipt nested inside it confirms the
    /// same operation, and the repeat reports no word, since the operation's payload stands.
    #[test]
    fn a_repeat_that_replaces_no_payload_reports_no_word() {
        let rig = rig();
        let world = Arc::clone(&rig.shared.world);
        let mut slot = rig.slot(A, 0);
        let (planned, task) = another(&rig, &mut slot, "t0r0", 0);
        let expected = ExpectedWork::new(vec![planned]);
        let mut run = Run::new(plan(expected.clone(), None), Sending::default());
        assert_eq!(claim(&mut slot, &expected), Ok(Did::Acted));
        grant_delivery(&rig, Grant::ApplyAndFail);
        let row = &expected.tasks[0].rows[0];
        assert_eq!(
            step_and_dispatch(&rig, &mut slot, task, row),
            OperationState::Unknown
        );
        let held = world.task_operations(task).remove(0);
        let receipt = receipt_of(&world.snapshot(), &held).expect("a held write");
        let (id, host) = (held.id, Arc::clone(&world));
        rig.engine.nest(A, before_calls(&rig, A), move || {
            let worker = WorkerId::mint(START, 99).expect("an id");
            let kernel = Kernel::new(host.host().ports(), worker);
            assert_eq!(kernel.record_receipt(id, receipt), Ok(Confirmed));
        });
        assert_eq!(ask(&mut run, &mut slot, None), Ok(Did::Acted));
        assert!(rig.engine.unused().is_empty(), "the nested receipt ran");
        let after = stored(&world, id);
        assert_eq!(
            (after.state, after.payload_hash),
            (Confirmed, held.payload_hash)
        );
        let again = slot.counters().get(witness::ROW_3_AGAIN).copied();
        assert_eq!(again, Some(1), "the repeat answered Ok");
        assert!(slot.take_changed().is_empty(), "the payload stands");
        rig.engine.release();
    }

    #[test]
    fn row4_counts_only_confirmed_with_the_held_receipt() {
        for (closing, counter) in [
            (Closing::RecordReceipt, witness::ROW_4_RECORD_RECEIPT),
            (Closing::Reconcile, witness::ROW_4_RECONCILE),
        ] {
            for (state, exact) in [(Confirmed, true), (Confirmed, false), (Dispatched, true)] {
                let rig = rig();
                let mut slot = rig.slot(A, 0);
                let (expected, task) = planned(&rig, &mut slot);
                assert_eq!(claim(&mut slot, &expected), Ok(Did::Acted));
                grant_delivery(&rig, Grant::ApplyAndFail);
                assert_eq!(
                    step_and_dispatch(&rig, &mut slot, task, &expected.tasks[0].rows[0]),
                    OperationState::Unknown
                );
                slot.call(Verb::CancelTask(task), None, |kernel| {
                    kernel.cancel_task(task)
                })
                .expect("cancel the task with a held write");
                let world = Arc::clone(&rig.shared.world);
                let id = world.task_operations(task)[0].id;
                rig.engine.release();
                rig.engine.watch(move |_, call, outcome| {
                    if call.method == Method::Commit && *outcome == Outcome::Done {
                        let store = world.host().record_store();
                        let row = store.get(&Key::Operation(id)).unwrap().unwrap();
                        let Record::Operation(mut op) = row.record().clone() else {
                            panic!("expected the closing operation");
                        };
                        assert_eq!(op.state, Confirmed);
                        op.state = state;
                        if !exact {
                            op.receipt = Some(Receipt::new("other receipt").unwrap());
                        }
                        let put = Transaction::new()
                            .put(Record::Operation(op), Expect::Version(row.version()));
                        store.commit(put).unwrap();
                    }
                });
                let mut host = Host::new(plan(expected, Some(closing)));
                assert_eq!(host.receipt(&mut slot), Ok(Did::Acted));
                assert_eq!(
                    slot.counters().get(counter).copied().unwrap_or(0),
                    u64::from(state == Confirmed && exact),
                    "{closing:?}, {state:?}, exact={exact}"
                );
            }
        }
    }

    fn lost_answer(rig: &Rig, slot: &mut SlotContext) -> (ExpectedWork, TaskId, OperationId) {
        let (expected, task) = planned(rig, slot);
        assert_eq!(claim(slot, &expected), Ok(Did::Acted));
        grant_delivery(rig, Grant::ApplyAndFail);
        let state = step_and_dispatch(rig, slot, task, &expected.tasks[0].rows[0]);
        assert_eq!(state, OperationState::Unknown);
        let id = rig.shared.world.task_operations(task)[0].id;
        (expected, task, id)
    }

    #[test]
    fn a_worker_s_plan_keeps_the_host_s_cancel_and_its_receipts() {
        for closing in [None, Some(Closing::Reconcile)] {
            let rig = rig();
            let world = Arc::clone(&rig.shared.world);
            let mut slot = rig.slot(A, 0);
            let (expected, task, id) = lost_answer(&rig, &mut slot);
            let plan = plan(expected, closing);
            let plan = Arc::new(TaskPlan {
                worker: true,
                ..(*plan).clone()
            });
            let role = &mut Slot::all(&plan)[0];
            if closing.is_some() {
                assert_eq!(role.step(&mut slot), Ok(Did::Acted), "the cancel");
                let state = world.task(task).map(|held| held.state);
                assert_eq!(state, Some(TaskState::Cancelled));
                assert_eq!(stored(&world, id).state, OperationState::Unknown);
            }
            let receipt = receipt_of(&world.snapshot(), &stored(&world, id));
            assert!(receipt.is_some(), "{closing:?}: a held write");
            assert_eq!(role.step(&mut slot), Ok(Did::Acted), "{closing:?}");
            let held = stored(&world, id);
            assert_eq!((held.state, held.receipt), (Confirmed, receipt));
            rig.engine.release();
        }
    }

    #[test]
    fn a_planned_cancel_write_takes_its_receipt_behind_the_cancel() {
        for (closing, counter) in [
            (Closing::RecordReceipt, witness::ROW_4_RECORD_RECEIPT),
            (Closing::Reconcile, witness::ROW_4_RECONCILE),
        ] {
            let rig = rig();
            let world = Arc::clone(&rig.shared.world);
            let mut slot = rig.slot(A, 0);
            let (expected, task, id) = lost_answer(&rig, &mut slot);
            let mut host = Host::new(plan(expected, Some(closing)));
            let calls = before_calls(&rig, A);
            assert_eq!(host.receipt(&mut slot), Ok(Did::Idle), "{closing:?}");
            assert_eq!(before_calls(&rig, A), calls, "{closing:?}: a port call");
            assert_eq!(stored(&world, id).state, OperationState::Unknown);
            assert_eq!(host.cancel(&mut slot), Ok(Did::Acted), "{closing:?}");
            let state = world.task(task).map(|held| held.state);
            assert_eq!(state, Some(TaskState::Cancelled), "{closing:?}");
            assert_eq!(host.receipt(&mut slot), Ok(Did::Acted), "{closing:?}");
            assert_eq!(stored(&world, id).state, Confirmed, "{closing:?}");
            assert_eq!(slot.counters().get(counter), Some(&1), "{closing:?}");
            rig.engine.release();
        }
    }

    #[test]
    fn a_late_receipt_is_reconcile_or_record_receipt_by_the_slot_s_draw() {
        let mut verbs = BTreeSet::new();
        for stream in 0..8 {
            let rig = rig();
            let world = Arc::clone(&rig.shared.world);
            let mut slot = SlotContext::new(A, rig.shared.clone(), InMemoryEntropy::new(stream), 0);
            let (expected, _, id) = lost_answer(&rig, &mut slot);
            let receipt = receipt_of(&world.snapshot(), &stored(&world, id));
            assert!(receipt.is_some(), "stream {stream}: a held write");
            let mut host = Host::new(plan(expected, None));
            let first = before_calls(&rig, A);
            assert_eq!(host.receipt(&mut slot), Ok(Did::Acted), "stream {stream}");
            let looked = methods_since(&rig, A, first).any(|method| method == Method::Lookup);
            let drawn = (A, KIND_RECEIPT_VERB, u64::from(looked));
            assert!(
                rig.decisions().contains(&drawn),
                "stream {stream}: {drawn:?}"
            );
            let held = stored(&world, id);
            assert_eq!((held.state, &held.receipt), (Confirmed, &receipt));
            assert!(slot.counters().is_empty(), "stream {stream}");
            verbs.insert(looked);
            rig.engine.release();
        }
        assert_eq!(verbs, BTreeSet::from([false, true]), "the verbs drawn");
    }

    /// Each plan task spans `MAX_ROWS` ordinals, so ordinal 8 starts plan task 1.
    #[test]
    fn a_receipt_due_for_plan_task_1_row_0_is_picked_at_ordinal_8() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let (idle, _) = another(&rig, &mut slot, "t0r0", 0);
        let (late, _, _) = lost_answer(&rig, &mut slot);
        let mut tasks = vec![idle];
        tasks.extend(late.tasks);
        let one = plan(ExpectedWork::new(tasks), None);
        let two = TaskPlan {
            tasks: vec![one.tasks[0].clone(); 2],
            ..(*one).clone()
        };
        let mut host = Host::new(Arc::new(two));
        assert_eq!(host.receipt(&mut slot), Ok(Did::Acted));
        let picks: Vec<u64> = rig
            .decisions()
            .into_iter()
            .filter(|decision| decision.1 == KIND_RECEIPT)
            .map(|decision| decision.2)
            .collect();
        assert_eq!(picks, [(1 << 32) | 8], "one candidate, plan task 1 row 0");
        rig.engine.release();
    }

    #[test]
    fn a_dispatched_operation_with_a_held_write_is_the_closing_verb_s_in_the_cancel_set() {
        for closing in [None, Some(Closing::RecordReceipt), Some(Closing::Reconcile)] {
            let rig = rig();
            let world = Arc::clone(&rig.shared.world);
            let mut slot = rig.slot(A, 0);
            let (planned, task) = another(&rig, &mut slot, "t0r0", 0);
            let expected = ExpectedWork::new(vec![planned]);
            let plan = plan(expected.clone(), closing);
            let mut run = Run::new(Arc::clone(&plan), Sending::default());
            assert_eq!(claim(&mut slot, &expected), Ok(Did::Acted));
            let id = step_to(&rig, &mut slot, task, &expected.tasks[0].rows[0]);
            let mark: Ahead = (Method::Commit, Box::new(|_, _| ()));
            script(&rig, A, vec![mark, refuse(A, Method::Commit)]);
            assert_eq!(run.dispatch(&mut slot), Ok(Did::Acted), "{closing:?}");
            let held = stored(&world, id);
            assert_eq!(held.state, Dispatched, "{closing:?}: the outcome commit");
            assert!(world.holds_write(&held), "{closing:?}: a held write");
            let Some(closing) = closing else {
                assert_eq!(run.dispatch(&mut slot), Ok(Did::Acted));
                assert_eq!(stored(&world, id).state, Confirmed);
                rig.engine.release();
                continue;
            };
            assert_eq!(run.dispatch(&mut slot), Ok(Did::Idle), "{closing:?}");
            assert_eq!(stored(&world, id).state, Dispatched, "{closing:?}");
            let mut host = Host::new(plan);
            assert_eq!(host.cancel(&mut slot), Ok(Did::Acted), "{closing:?}");
            assert_eq!(host.receipt(&mut slot), Ok(Did::Acted), "{closing:?}");
            assert_eq!(stored(&world, id).state, Confirmed, "{closing:?}");
            let counter = match closing {
                Closing::RecordReceipt => witness::ROW_4_RECORD_RECEIPT,
                Closing::Reconcile => witness::ROW_4_RECONCILE,
            };
            assert_eq!(slot.counters().get(counter), Some(&1), "{closing:?}");
            rig.engine.release();
        }
    }

    #[test]
    fn a_row_s_operation_is_dispatched_behind_its_step_in_both_forms() {
        for ahead in [true, false] {
            let rig = rig();
            let world = Arc::clone(&rig.shared.world);
            let mut slot = rig.slot(A, 0);
            let (planned, task) = another(&rig, &mut slot, "t0r0", 0);
            let expected = ExpectedWork::new(vec![planned]);
            let mut run = Run::new(plan(expected.clone(), None), Sending::default());
            assert_eq!(claim(&mut slot, &expected), Ok(Did::Acted));
            let event = row_event(&rig, task, &expected.tasks[0].rows[0]);
            if ahead {
                assert_eq!(ask(&mut run, &mut slot, None), Ok(Did::Acted));
            }
            let states = |world: &World| -> Vec<OperationState> {
                let held = world.task_operations(task);
                held.iter().map(|held| held.state).collect()
            };
            let requested = if ahead { vec![Intended] } else { Vec::new() };
            assert_eq!(states(&world), requested, "ahead={ahead}");
            assert_eq!(run.dispatch(&mut slot), Ok(Did::Idle), "ahead={ahead}");
            assert_eq!(states(&world), requested, "ahead={ahead}: no dispatch");
            assert_eq!(ask(&mut run, &mut slot, Some(event)), Ok(Did::Acted));
            let named = slot.counters().get(witness::NAMED_STORED).copied();
            assert_eq!(named.unwrap_or(0), u64::from(ahead), "ahead={ahead}");
            assert_eq!(states(&world), [Intended], "ahead={ahead}: the step");
            assert_eq!(run.dispatch(&mut slot), Ok(Did::Acted), "ahead={ahead}");
            assert_eq!(states(&world), [Confirmed], "ahead={ahead}");
            rig.engine.release();
        }
    }

    #[test]
    fn the_host_binds_a_first_row_s_event_that_is_not_bound() {
        let rig = rig();
        let world = Arc::clone(&rig.shared.world);
        let mut slot = rig.slot(A, 0);
        let row = Row::new(delivery(0, 0), RowKind::Effect(destination(0)));
        let expected = ExpectedWork::new(vec![PlannedTask::new(vec![row], false)]);
        let mut host = Host::new(plan(expected, None));
        let binds = |rig: &Rig| starts(rig, A, |verb| matches!(verb, Verb::Bind(_)));
        assert_eq!(host.bind(&mut slot), Ok(Did::Idle), "no event stored");
        world.push(0, arrival("t0r0"));
        let taken = slot.call(Verb::Intake(source(0)), None, |kernel| {
            kernel.intake(&source(0), 1)
        });
        assert_eq!(taken.map(|taken| taken.stored.len()), Ok(1));
        let bound = |world: &World| {
            let snapshot = world.snapshot();
            event_at(&snapshot, &delivery(0, 0)).and_then(|event| event.task)
        };
        assert_eq!(bound(&world), None);
        assert_eq!(host.bind(&mut slot), Ok(Did::Acted));
        let task = bound(&world);
        assert!(task.is_some_and(|task| world.task(task).is_some()));
        assert_eq!(binds(&rig), 1);
        assert_eq!(host.bind(&mut slot), Ok(Did::Idle), "the event is bound");
        assert_eq!((binds(&rig), bound(&world)), (1, task));
        rig.engine.release();
    }

    fn move_scope(slot: &SlotContext, id: ScopeId, edit: impl FnOnce(&mut Scope)) {
        let key = Key::Scope(id);
        let held = slot.store().get(&key).expect("a read");
        let version = held.as_ref().map(Versioned::version);
        let expect = version.map_or(Expect::Absent, Expect::Version);
        let mut scope = match held.map(Versioned::into_record) {
            Some(Record::Scope(scope)) => scope,
            _ => Scope::store(slot.world().store_time()),
        };
        edit(&mut scope);
        let put = Transaction::new().put(Record::Scope(scope), expect);
        slot.store().commit(put).expect("the scope row's commit");
    }

    #[test]
    fn a_bind_held_by_a_paused_store_is_counted_and_a_bind_that_stores_a_task_is_not() {
        let rig = rig();
        let world = Arc::clone(&rig.shared.world);
        let mut slot = rig.slot(A, 0);
        let row = Row::new(delivery(0, 0), RowKind::Effect(destination(0)));
        let expected = ExpectedWork::new(vec![PlannedTask::new(vec![row], false)]);
        let mut host = Host::new(plan(expected, None));
        world.push(0, arrival("t0r0"));
        let taken = slot.call(Verb::Intake(source(0)), None, |kernel| {
            kernel.intake(&source(0), 1)
        });
        assert_eq!(taken.map(|taken| taken.stored.len()), Ok(1));
        let held = |slot: &SlotContext| slot.counters().get(witness::BIND_HELD).copied();
        let bound = |world: &World| {
            let snapshot = world.snapshot();
            event_at(&snapshot, &delivery(0, 0)).and_then(|event| event.task)
        };
        let at = world.store_time();
        move_scope(&slot, ScopeId::STORE, |store| store.paused_at = Some(at));
        assert_eq!(host.bind(&mut slot), Ok(Did::Acted));
        assert_eq!((held(&slot), bound(&world)), (Some(1), None));
        move_scope(&slot, ScopeId::STORE, |store| store.paused_at = None);
        assert_eq!(host.bind(&mut slot), Ok(Did::Acted));
        assert!(bound(&world).is_some());
        assert_eq!(held(&slot), Some(1), "the bind that stores the task");
        rig.engine.release();
    }

    #[test]
    fn a_bind_and_a_dispatch_class_a_size_refusal_by_the_size_window_of_their_slot() {
        let window = |passed, refused| Some(Window { passed, refused });
        let unclassified = Err((FailureId::UnclassifiedError, "TooLarge".to_owned()));
        let rows = [
            (Stage::Size, window(true, false), unclassified, 0),
            (Stage::Size, window(true, true), Ok(Did::Acted), 1),
            (Stage::Protected, window(true, false), Ok(Did::Acted), 1),
        ];
        for (stage, held, answer, counted) in rows {
            let label = format!("the window {held:?} of {stage:?}");
            let rig = windowed_rig(59, stage, held);
            let world = Arc::clone(&rig.shared.world);
            let mut slot = rig.slot(A, 0);
            let row = Row::new(delivery(0, 0), RowKind::Effect(destination(0)));
            let expected = ExpectedWork::new(vec![PlannedTask::new(vec![row], false)]);
            let mut host = Host::new(plan(expected, None));
            world.push(0, arrival("t0r0"));
            let taken = slot.call(Verb::Intake(source(0)), None, |kernel| {
                kernel.intake(&source(0), 1)
            });
            assert_eq!(taken.map(|taken| taken.stored.len()), Ok(1));
            let snapshot = world.snapshot();
            let scope = snapshot.events().next().expect("the stored event").scope;
            let top = world.ladders()[0][0];
            move_scope(&slot, scope, |row| row.parent = Some(top));
            let bound = host.bind(&mut slot);
            let bound = bound.map_err(|failure| (failure.id, failure.detail));
            let sized = slot.counters().get(BIND_TOO_LARGE).copied().unwrap_or(0);
            let read = (bound, sized);
            assert_eq!(read, (answer.clone(), counted), "a bind under {label}");
            let snapshot = world.snapshot();
            let event = snapshot.events().next().expect("the stored event");
            assert_eq!(event.task, None, "a bind under {label}");
            rig.engine.release();
            let rig = windowed_rig(59, stage, held);
            let world = Arc::clone(&rig.shared.world);
            let mut slot = rig.slot(A, 0);
            let (planned, task) = another(&rig, &mut slot, "t0r0", 0);
            let expected = ExpectedWork::new(vec![planned]);
            let mut run = Run::new(plan(expected.clone(), None), Sending::default());
            assert_eq!(claim(&mut slot, &expected), Ok(Did::Acted));
            let event = row_event(&rig, task, &expected.tasks[0].rows[0]);
            assert_eq!(ask(&mut run, &mut slot, Some(event)), Ok(Did::Acted));
            let scope = world.task(task).expect("the bound task").scope;
            let top = world.ladders()[0][0];
            move_scope(&slot, scope, |row| row.parent = Some(top));
            let sent = run.dispatch(&mut slot);
            let sent = sent.map_err(|failure| (failure.id, failure.detail));
            let sized = slot.counters().get(MARK_TOO_LARGE).copied().unwrap_or(0);
            let read = (sent, sized);
            assert_eq!(read, (answer, counted), "a dispatch under {label}");
            let held = world.task_operations(task);
            let states: Vec<OperationState> = held.iter().map(|held| held.state).collect();
            assert_eq!(states, vec![Intended], "a dispatch under {label}");
            rig.engine.release();
        }
    }

    #[test]
    fn a_step_over_the_bound_is_classed_by_the_cut_of_its_slot() {
        let window = |refused: bool| {
            let passed = !refused;
            Some(Window { passed, refused })
        };
        let unclassified = Err((FailureId::UnclassifiedError, "TooLarge".to_owned()));
        let rows = [
            (Stage::Cut, window(false), unclassified),
            (Stage::Cut, window(true), Ok(Did::Acted)),
            (Stage::Size, window(false), Ok(Did::Acted)),
        ];
        for (stage, held, answer) in rows {
            let label = format!("the window {held:?} of {stage:?}");
            let rig = windowed_rig(1, stage, held);
            let mut slot = rig.slot(A, 0);
            let (planned, task) = another(&rig, &mut slot, "t0r0", 0);
            let expected = ExpectedWork::new(vec![planned]);
            let mut bulk = (*plan(expected.clone(), None)).clone();
            bulk.bulk = true;
            let mut run = Run::new(Arc::new(bulk), Sending::default());
            assert_eq!(claim(&mut slot, &expected), Ok(Did::Acted));
            let stepped = run.step_row(&mut slot);
            let stepped = stepped.map_err(|failure| (failure.id, failure.detail));
            assert_eq!(stepped, answer, "{label}");
            let sized = slot.counters().get(witness::STEP_TOO_LARGE[1]).copied();
            assert_eq!(sized, Some(1), "{label}");
            assert_eq!(run.bulk, [true, false, true], "{label}");
            assert_eq!(slot.world().task_operations(task), [], "{label}");
            rig.engine.release();
        }
    }

    fn bulk_rig(wait: Option<WaitRow>) -> (Rig, SlotContext, Run, TaskId) {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let (mut planned, task) = another(&rig, &mut slot, "t0r0", 0);
        let mut rows = vec![RowPlan::Effect(0)];
        if let Some(wait) = wait {
            let row = Row::new(delivery(0, 0), RowKind::Wait(wait.correlation));
            planned = PlannedTask::new(vec![row], false);
            rows = vec![RowPlan::Wait(wait)];
        }
        let expected = ExpectedWork::new(vec![planned]);
        assert_eq!(claim(&mut slot, &expected), Ok(Did::Acted));
        let mut plan = (*plan(expected, None)).clone();
        plan.tasks[0].rows = rows;
        plan.bulk = true;
        (
            rig,
            slot,
            Run::new(Arc::new(plan), Sending::default()),
            task,
        )
    }

    fn late_wait() -> WaitRow {
        WaitRow {
            correlation: correlation(0, 0),
            class: crate::plan_waits::Class::Late,
            deadline_ms: 20_000,
            ahead: false,
        }
    }

    fn first_event(slot: &SlotContext) -> EventId {
        let view = slot.world().snapshot();
        event_at(&view, &delivery(0, 0))
            .expect("the row's event")
            .id
    }

    fn register_late(run: &Run, slot: &mut SlotContext) {
        let (held, event) = (run.held(slot).expect("a lease"), first_event(slot));
        let stored = waits::register(slot, &held, 0, late_wait(), Some(event), None);
        assert_eq!(stored, Ok(Did::Acted));
    }

    fn complete(rig: &Rig, slot: &mut SlotContext, task: TaskId) {
        let key = completion(0, 0).key().as_str().to_owned();
        let arrival = arrival(&key).with_correlation_id(correlation(0, 0));
        rig.shared.world.push(0, arrival.with_task(task));
        let taken = slot.call(Verb::Intake(source(0)), None, |k| k.intake(&source(0), 4));
        assert_eq!(taken.expect("an intake").stored.len(), 1);
    }

    fn started(rig: &Rig, from: usize) -> Vec<(Verb, Option<Lease>)> {
        let seen = rig.engine.seen().into_iter().skip(from);
        let starts = seen.filter_map(|entry| match entry {
            Seen::Start(A, verb, lease) => Some((verb, lease)),
            _ => None,
        });
        starts.collect()
    }

    #[test]
    fn each_step_over_the_bound_starts_the_verb_of_its_form_and_opens_one_ground_that_holds() {
        let (wait, id) = (late_wait(), late_wait().correlation);
        let rows = [
            (1, None, StepEnd::Continue, Vec::new()),
            (1, Some(wait), StepEnd::Continue, vec![id]),
            (2, Some(wait), StepEnd::Park, vec![id]),
            (0, Some(wait), StepEnd::Park, Vec::new()),
        ];
        for (form, row, then, waits) in rows {
            let label = format!("form {form} at {row:?}");
            let (rig, mut slot, mut run, task) = bulk_rig(row);
            let mut handled = vec![first_event(&slot)];
            if form == 0 {
                register_late(&run, &mut slot);
                handled.clear();
            }
            run.bulk[1] = form != 2;
            let mut spent = run.bulk;
            spent[form] = false;
            let (standing, inside) = (Arc::clone(&run.standing), Arc::new(AtomicUsize::new(0)));
            let sink = Arc::clone(&inside);
            rig.engine.nest(A, before_calls(&rig, A), move || {
                sink.store(standing.load(Ordering::Relaxed), Ordering::Relaxed);
            });
            let (before, from) = (slot.world().snapshot(), rig.engine.seen().len());
            *hold(&rig.engine.operation_reads, "operation reads") = Some(BTreeSet::new());
            assert_eq!(run.step_row(&mut slot), Ok(Did::Acted), "{label}");
            let ids = hold(&rig.engine.operation_reads, "operation reads")
                .take()
                .unwrap();
            assert_eq!(
                ids.len(),
                TRANSACTION_BOUND - 1,
                "{label}: distinct operations"
            );
            let wait = waits.first().copied();
            let destinations = vec![to(0); TRANSACTION_BOUND - 1];
            let verb = Verb::CommitStep {
                then,
                handled,
                waits,
                destinations,
            };
            let lease = slot.lease().cloned();
            assert_eq!(
                started(&rig, from),
                [(verb.clone(), lease.clone())],
                "{label}"
            );
            let park = then == StepEnd::Park;
            let found = grounds(&verb, lease.as_ref(), &before, false);
            assert_eq!(found, [Ground::Step { task, park, wait }], "{label}");
            assert!(found[0].holds(&before), "{label}");
            assert_eq!(run.bulk, spent, "{label}");
            let counters = slot.counters();
            let counted = witness::STEP_TOO_LARGE.map(|name| counters.contains_key(name));
            assert_eq!(counted, [0, 1, 2].map(|at| at == form), "{label}");
            let marks = [&inside, &run.standing].map(|mark| mark.load(Ordering::Relaxed));
            assert_eq!(marks, [1, 0], "{label}");
            let key = if form == 0 { MAX_ROWS } else { 0 };
            assert!(slot.tried(Attempt("bulk", 0, key)), "{label}");
            rig.engine.release();
        }
    }

    #[test]
    fn no_park_over_the_bound_starts_beside_no_open_wait_or_names_a_stored_wait() {
        for stored in [false, true] {
            let label = format!("the row's wait stored: {stored}");
            let (rig, mut slot, mut run, _) = bulk_rig(stored.then(late_wait));
            run.bulk[1] = false;
            if stored {
                let held = run.held(&slot).expect("a lease");
                let ahead = waits::register(&mut slot, &held, 0, late_wait(), None, None);
                assert_eq!(ahead, Ok(Did::Acted), "{label}");
            }
            let handled =
                |run: &Run, slot: &SlotContext| Run::handled(&run.held(slot).expect("a lease"), 0);
            for _ in 0..2 {
                if !stored && !handled(&run, &slot) {
                    assert_eq!(run.step_row(&mut slot), Ok(Did::Acted), "{label}");
                }
            }
            assert_eq!(handled(&run, &slot), !stored, "{label}");
            let from = rig.engine.seen().len();
            let stepped = run.step_row(&mut slot).map_err(|failure| failure.id);
            assert_eq!(stepped, Ok(Did::Acted), "{label}");
            let started = started(&rig, from);
            assert_eq!(started.len(), 1, "{label}: {started:?}");
            assert!(!opens(&started[0].0), "{label}: {started:?}");
            assert_eq!(run.bulk, [true, false, true], "{label}");
            rig.engine.release();
        }
    }

    #[test]
    fn no_step_over_the_bound_starts_in_the_liveness_phase_or_beside_two_others_in_flight() {
        for (phase, standing, starts) in [
            (Phase::Liveness, 0, false),
            (Phase::Fault, 2, false),
            (Phase::Fault, 1, true),
        ] {
            for form in [0, 1] {
                let label = format!("{phase:?}, standing {standing}, form {form}");
                let (rig, mut slot, mut run, _) = bulk_rig(Some(late_wait()));
                if form == 0 {
                    register_late(&run, &mut slot);
                }
                slot.set_phase(phase);
                run.standing.store(standing, Ordering::Relaxed);
                let from = rig.engine.seen().len();
                assert_eq!(run.step_row(&mut slot), Ok(Did::Acted), "{label}");
                let opened = started(&rig, from).iter().any(|(verb, _)| opens(verb));
                assert_eq!(opened, starts, "{label}");
                let flags = [0, 1, 2].map(|at| !(starts && at == form));
                assert_eq!(run.bulk, flags, "{label}");
                rig.engine.release();
            }
        }
        let plan = Arc::new(TaskPlan::new(&I2_SHAPE, I2, 0));
        let slots = Slot::all(&plan);
        let shared = |slot: &Slot| Arc::ptr_eq(&slot.run.standing, &slots[0].run.standing);
        assert!(slots.iter().all(shared), "one count for each scenario");
        assert!(!shared(&Slot::all(&plan)[0]), "one count for each scenario");
    }

    #[test]
    fn a_named_park_whose_key_is_held_is_spent_and_the_row_s_own_step_goes_on() {
        let (rig, mut slot, mut run, _) = bulk_rig(Some(late_wait()));
        let stamp = slot.stamp();
        assert_eq!(run.step_row(&mut slot), Ok(Did::Acted));
        assert_eq!((run.bulk, slot.stamp()), ([true, false, true], stamp));
        let from = rig.engine.seen().len();
        assert_eq!(run.step_row(&mut slot), Ok(Did::Acted));
        assert_eq!(run.bulk, [true, false, false]);
        let started = started(&rig, from);
        assert_eq!(started.len(), 1, "{started:?}");
        assert!(!opens(&started[0].0), "{started:?}");
        let stored = slot.world().read(&Key::Wait(correlation(0, 0)));
        assert!(stored.is_some(), "the row's own call stores its wait");
        rig.engine.release();
    }

    #[test]
    fn a_step_over_the_bound_reads_a_move_from_a_state_that_refuses_the_step() {
        let continuing = moves(|task| step_moved(task, false, None));
        assert_eq!(continuing, [true, false, true, true, true, false]);
        assert_eq!(moves(|task| step_moved(task, true, None)), [true; 6]);
        let naming = moves(|task| step_moved(task, true, Some(correlation(0, 0))));
        assert_eq!(naming, [true, false, true, true, true, true]);
        let named = Some(correlation(0, 0));
        let (open, done) = (WaitState::Open, WaitState::Completed);
        let rows = [
            (true, None, vec![(1, open, true)], false, false),
            (true, None, vec![(1, done, true)], false, true),
            (true, None, vec![(1, open, false)], false, true),
            (true, named, vec![], true, true),
            (true, named, vec![(0, open, true)], false, false),
            (
                true,
                named,
                vec![(0, done, true), (1, open, true)],
                false,
                true,
            ),
            (true, named, vec![(1, open, true)], false, false),
            (true, named, vec![(1, open, true)], true, true),
            (false, named, vec![], true, false),
        ];
        for (park, wait, stored, completed, moved) in rows {
            let label = format!("park {park} naming {wait:?} by {stored:?}, {completed}");
            let rig = rig();
            let mut slot = rig.slot(A, 0);
            let (_, task) = planned(&rig, &mut slot);
            store_state(&rig.shared.world, task, Running);
            let held = rig.shared.world.task(task).expect("the task");
            let mut puts = Transaction::new();
            for (row, state, own) in stored {
                let foreign = TaskId::mint(START, 77).expect("an id");
                let mut wait = Wait::new(
                    correlation(0, row),
                    if own { task } else { foreign },
                    Trigger::CompletionEvent,
                    START,
                    CancelRule::WithTask,
                    held.scope,
                    held.compartment,
                    START,
                );
                wait.state = state;
                puts = puts.put(Record::Wait(wait), Expect::Absent);
            }
            let store = rig.shared.world.host().record_store();
            store.commit(puts).expect("the waits");
            if completed {
                complete(&rig, &mut slot, task);
            }
            let illegal = KernelError::IllegalTransition;
            let class = class_after(&slot, &illegal, step_moved(task, park, wait));
            let class = class.map_err(|failure| failure.id);
            let expected = if moved {
                Ok(Some(Class::Moved))
            } else {
                Err(FailureId::UnclassifiedError)
            };
            assert_eq!(class, expected, "{label}");
            rig.engine.release();
        }
    }

    #[test]
    fn a_named_park_answered_illegal_transition_fails_with_no_pending_completion_behind_it() {
        let mut last = None;
        for expected in [
            Ok(Did::Acted),
            Err((FailureId::UnclassifiedError, "IllegalTransition".to_owned())),
        ] {
            let (rig, mut slot, mut run, task) = bulk_rig(Some(late_wait()));
            complete(&rig, &mut slot, task);
            run.bulk[1] = false;
            if let Some(last) = last {
                let world = Arc::clone(&rig.shared.world);
                rig.engine.nest(A, last, move || {
                    let view = world.snapshot();
                    let event = event_at(&view, &completion(0, 0)).expect("the completion");
                    let held = &view.records()[&Key::Event(event.id)];
                    let mut event = event.clone();
                    event.status = EventStatus::Handled;
                    let expect = Expect::Version(held.version());
                    let put = Transaction::new().put(Record::Event(event), expect);
                    let store = world.host().record_store();
                    store.commit(put).expect("the completion's put");
                });
            }
            let stepped = run.step_row(&mut slot);
            let stepped = stepped.map_err(|failure| (failure.id, failure.detail));
            assert_eq!(stepped, expected);
            let other = slot.counters().get(witness::STEP_OTHER).copied();
            assert_eq!(other, Some(1));
            last = before_calls(&rig, A).checked_sub(1);
            rig.engine.release();
        }
    }

    #[test]
    fn a_send_denied_by_a_pause_or_a_missing_grant_is_counted_and_a_send_that_commits_is_not() {
        let rig = rig();
        let world = Arc::clone(&rig.shared.world);
        let mut slot = rig.slot(A, 0);
        let (planned, task) = another(&rig, &mut slot, "t0r0", 0);
        let expected = ExpectedWork::new(vec![planned]);
        let mut run = Run::new(plan(expected.clone(), None), Sending::default());
        assert_eq!(claim(&mut slot, &expected), Ok(Did::Acted));
        let event = row_event(&rig, task, &expected.tasks[0].rows[0]);
        assert_eq!(ask(&mut run, &mut slot, Some(event)), Ok(Did::Acted));
        let denied = |slot: &SlotContext| slot.counters().get(witness::SEND_DENIED).copied();
        let states = |world: &World| -> Vec<OperationState> {
            let held = world.task_operations(task);
            held.iter().map(|held| held.state).collect()
        };
        let scope = world.task(task).expect("the bound task").scope;
        let Some(Record::Scope(granted)) = world.read(&Key::Scope(scope)) else {
            panic!("the scope row of the task");
        };
        let at = world.store_time();
        let pause = move |row: &mut Scope| row.paused_at = Some(at);
        let narrow = |row: &mut Scope| row.authority = Authority::empty().with_publish(to(1));
        type Edit = Box<dyn FnOnce(&mut Scope)>;
        let edits: [(u64, Edit); 2] = [(1, Box::new(pause)), (2, Box::new(narrow))];
        for (count, edit) in edits {
            move_scope(&slot, scope, edit);
            assert_eq!(run.dispatch(&mut slot), Ok(Did::Acted), "denial {count}");
            let read = (denied(&slot), states(&world));
            assert_eq!(read, (Some(count), vec![Intended]), "denial {count}");
            let back = granted.clone();
            move_scope(&slot, scope, move |row| *row = back);
        }
        assert_eq!(run.dispatch(&mut slot), Ok(Did::Acted));
        let read = (denied(&slot), states(&world));
        assert_eq!(read, (Some(2), vec![Confirmed]), "the send that commits");
        rig.engine.release();
    }

    /// The slot calls `record_receipt` for a repeated receipt. When the nested put reopens the operation as
    /// `Unknown`, `record_receipt` ends `Contended` and preserves the row and version from the put. On the next
    /// receipt step, the slot retries `record_receipt` on the `Unknown` row and again gets `Contended`.
    #[test]
    fn a_receipt_recorded_again_reports_duplicate_where_the_operation_moved() {
        for nested in [None, Some(Confirmed), Some(OperationState::Unknown)] {
            let moved = nested.is_some();
            let mut rig = rig();
            rig.shared.words.insert(Word::Duplicate);
            let world = Arc::clone(&rig.shared.world);
            let mut slot = rig.slot(A, 0);
            let (expected, task) = planned(&rig, &mut slot);
            assert_eq!(claim(&mut slot, &expected), Ok(Did::Acted));
            let row = &expected.tasks[0].rows[0];
            assert_eq!(step_and_dispatch(&rig, &mut slot, task, row), Confirmed);
            let id = world.task_operations(task)[0].id;
            if let Some(state) = nested {
                let host = Arc::clone(&world);
                rig.engine.nest(A, before_calls(&rig, A), move || {
                    let store = host.host().record_store();
                    let row = store.get(&Key::Operation(id)).unwrap().unwrap();
                    let Record::Operation(mut held) = row.record().clone() else {
                        panic!("an operation under its key");
                    };
                    held.state = state;
                    if state == OperationState::Unknown {
                        held.receipt = None;
                    }
                    let put = Transaction::new()
                        .put(Record::Operation(held), Expect::Version(row.version()));
                    store.commit(put).unwrap();
                });
            }
            let before = stored(&world, id);
            let held = version(&slot, &Key::Operation(id));
            let mut host = Host::new(plan(expected, None));
            let first = before_calls(&rig, A);
            let started = |rig: &Rig| {
                let receipts = starts(rig, A, |verb| matches!(verb, Verb::RecordReceipt(_)));
                let reconciles = starts(rig, A, |verb| matches!(verb, Verb::Reconcile(_)));
                (receipts, reconciles)
            };
            assert_eq!(started(&rig), (0, 0), "nested={nested:?}");
            assert_eq!(host.receipt(&mut slot), Ok(Did::Acted), "moved={moved}");
            assert_eq!(started(&rig), (1, 0), "nested={nested:?}: the verb");
            let drawn = (A, KIND_RECEIPT_VERB, 0);
            assert!(rig.decisions().contains(&drawn), "nested={nested:?}");
            let looked = methods_since(&rig, A, first).any(|method| method == Method::Lookup);
            assert!(!looked, "nested={nested:?}: a destination lookup");
            assert!(
                rig.engine.unused().is_empty(),
                "moved={moved}: the nested put"
            );
            if nested == Some(OperationState::Unknown) {
                let reopened = Operation {
                    state: OperationState::Unknown,
                    receipt: None,
                    ..before.clone()
                };
                assert!(
                    before.receipt.is_some(),
                    "reopened: the nested put cleared a receipt"
                );
                let put = held.map(|held| held + 1);
                let contended = [Attempt("receipt", 0, 0)];
                let rule = "reopened: Contended (W8), as in p4::failed_operation_is_terminal";
                assert_eq!(slot.held_contended(), contended, "{rule}");
                let rule = "reopened: the row stands as the nested put left it";
                assert_eq!(stored(&world, id), reopened, "{rule}");
                assert_eq!(version(&slot, &Key::Operation(id)), put, "{rule}");
                let again = slot.counters().get(witness::RECEIPT_AGAIN).copied();
                assert_eq!(again, None, "reopened");
                assert!(slot.take_changed().is_empty(), "reopened");
                world.push(0, arrival("k2"));
                let taken = slot.call(Verb::Intake(source(0)), None, |kernel| {
                    kernel.intake(&source(0), 1)
                });
                assert_eq!(taken.map(|taken| taken.stored.len()), Ok(1));
                let rule = "reopened: the next receipt step calls record_receipt over the row";
                assert_eq!(host.receipt(&mut slot), Ok(Did::Acted), "{rule}");
                assert_eq!(started(&rig), (2, 0), "{rule}");
                let rule = "reopened: the second call ends Contended and stores nothing";
                assert_eq!(slot.held_contended(), contended, "{rule}");
                assert_eq!(stored(&world, id), reopened, "{rule}");
                assert_eq!(version(&slot, &Key::Operation(id)), put, "{rule}");
                let again = slot.counters().get(witness::RECEIPT_AGAIN).copied();
                assert_eq!(again, None, "reopened: no call confirmed the operation");
                assert!(slot.take_changed().is_empty(), "reopened");
                rig.engine.release();
                continue;
            }
            assert_eq!(stored(&world, id), before, "moved={moved}");
            let again = slot.counters().get(witness::RECEIPT_AGAIN).copied();
            assert_eq!(again, Some(1), "moved={moved}");
            let words = if moved {
                vec![Word::Duplicate]
            } else {
                Vec::new()
            };
            assert_eq!(
                slot.take_changed(),
                words.into_iter().collect(),
                "moved={moved}"
            );
            world.push(0, arrival("k2"));
            let taken = slot.call(Verb::Intake(source(0)), None, |kernel| {
                kernel.intake(&source(0), 1)
            });
            assert_eq!(taken.map(|taken| taken.stored.len()), Ok(1));
            assert_eq!(host.receipt(&mut slot), Ok(Did::Idle), "moved={moved}");
            let again = slot.counters().get(witness::RECEIPT_AGAIN).copied();
            assert_eq!(again, Some(1), "moved={moved}: once for each operation");
            rig.engine.release();
        }
    }

    #[test]
    fn a_request_is_made_again_once_for_a_row_that_has_an_operation() {
        for enabled in [true, false] {
            let mut rig = rig();
            if enabled {
                rig.shared.words.insert(Word::Duplicate);
            }
            let world = Arc::clone(&rig.shared.world);
            let mut slot = rig.slot(A, 0);
            let (planned, task) = another(&rig, &mut slot, "t0r0", 0);
            let expected = ExpectedWork::new(vec![planned]);
            let mut run = Run::new(plan(expected.clone(), None), Sending::default());
            assert_eq!(claim(&mut slot, &expected), Ok(Did::Acted));
            let repeats = |slot: &SlotContext| {
                let counted = slot.counters().get(witness::ROW_3_AGAIN).copied();
                counted.unwrap_or(0)
            };
            assert_eq!(run.again(&mut slot), Ok(Did::Idle), "enabled={enabled}");
            assert!(world.task_operations(task).is_empty(), "enabled={enabled}");
            assert_eq!(ask(&mut run, &mut slot, None), Ok(Did::Acted));
            let payload = |world: &World| world.task_operations(task)[0].payload_hash;
            let first = payload(&world);
            let did = run.again(&mut slot);
            if !enabled {
                assert_eq!(
                    (did, repeats(&slot), payload(&world)),
                    (Ok(Did::Idle), 0, first)
                );
                rig.engine.release();
                continue;
            }
            assert_eq!((did, repeats(&slot)), (Ok(Did::Acted), 1));
            let second = payload(&world);
            assert_ne!(second, first, "new bytes");
            assert_eq!(slot.take_changed(), [Word::Duplicate].into());
            assert_eq!(run.again(&mut slot), Ok(Did::Idle), "once for each row");
            assert_eq!((repeats(&slot), payload(&world)), (1, second));
            rig.engine.release();
        }
    }

    #[test]
    fn the_goal_pair_counts_where_both_tasks_are_done_in_one_compartment() {
        for (other, counted) in [(0, 1), (1, 0)] {
            let rig = rig();
            let world = Arc::clone(&rig.shared.world);
            let mut slot = rig.slot(A, 0);
            let (first, one) = another(&rig, &mut slot, "t0r0", 0);
            world.push(other, arrival("t1r0"));
            let taken = slot.call(Verb::Intake(source(other)), None, |kernel| {
                kernel.intake(&source(other), 1)
            });
            let event = taken.expect("an intake").stored[0];
            let bound = slot.call(Verb::Bind(event), None, |kernel| kernel.bind(event));
            let two = bound.expect("a bind").expect("a new task");
            let key = DeliveryKey::new("t1r0").expect("a valid key");
            let row = Row::new(
                DeliveryId::new(source(other), key),
                RowKind::Effect(destination(0)),
            );
            let expected = ExpectedWork::new(vec![first, PlannedTask::new(vec![row], false)]);
            let goal = || PlanTask {
                finding: None,
                rows: vec![RowPlan::Effect(0)],
                cancelled: false,
            };
            let plan = Arc::new(TaskPlan {
                tasks: vec![goal(), goal()],
                closing: Closing::Reconcile,
                expected: expected.clone(),
                slots: 2,
                findings: 0,
                ahead: false,
                bulk: false,
                worker: false,
                calls: None,
            });
            let mut run = Run::new(plan, Sending::default());
            for (at, task) in [one, two].into_iter().enumerate() {
                let lease = slot.call(Verb::Claim(task), None, |kernel| kernel.claim(task));
                slot.keep_lease(lease.expect("a claim"));
                let row = &expected.tasks[at].rows[0];
                assert_eq!(step_and_dispatch(&rig, &mut slot, task, row), Confirmed);
                assert_eq!(run.finish(&mut slot), Ok(Did::Acted), "source {other}");
                let state = world.task(task).map(|held| held.state);
                assert_eq!(state, Some(TaskState::Done), "source {other}, task {at}");
                let pairs = slot.counters().get(witness::GOAL_PAIR).copied();
                let both = if at == 1 { counted } else { 0 };
                assert_eq!(pairs.unwrap_or(0), both, "source {other}, task {at}");
            }
            rig.engine.release();
        }
    }

    #[test]
    fn a_stored_wait_is_registered_again_once_where_duplicate_is_on() {
        use tod_core::predicates::{PlannedTask, Row, RowKind};

        use crate::plan_waits::{Class, WaitRow, correlation};
        use crate::roles::fixture::starts;
        use crate::slot::Phase;

        let wait = WaitRow {
            correlation: correlation(0, 0),
            class: Class::Late,
            deadline_ms: 20_000,
            ahead: true,
        };
        for duplicate in [true, false] {
            let mut rig = rig();
            if duplicate {
                rig.shared.words = [Word::Duplicate].into();
            }
            let mut slot = rig.slot(A, 0);
            let _ = another(&rig, &mut slot, "t0r0", 0);
            let row = Row::new(delivery(0, 0), RowKind::Wait(wait.correlation));
            let expected = ExpectedWork::new(vec![PlannedTask::new(vec![row], false)]);
            let plan = Arc::new(TaskPlan {
                slots: 2,
                tasks: vec![PlanTask {
                    finding: None,
                    rows: vec![RowPlan::Wait(wait)],
                    cancelled: false,
                }],
                closing: Closing::Reconcile,
                findings: 0,
                expected: expected.clone(),
                ahead: true,
                bulk: false,
                worker: false,
                calls: None,
            });
            let mut run = Run::new(plan, Sending::default());
            assert_eq!(claim(&mut slot, &expected), Ok(Did::Acted));
            assert_eq!(run.again(&mut slot), Ok(Did::Idle), "no wait is stored");
            let held = run.held(&slot).expect("a lease value on the planned task");
            let first = waits::register(&mut slot, &held, 0, wait, None, None);
            assert_eq!(first, Ok(Did::Acted));
            let key = Key::Wait(wait.correlation);
            let stored = (version(&slot, &key), slot.world().read(&key));
            let registering = |verb: &Verb| matches!(verb, Verb::RegisterWait(_));
            let before = starts(&rig, A, registering);
            slot.set_phase(Phase::Liveness);
            assert_eq!(run.again(&mut slot), Ok(Did::Idle), "the liveness phase");
            slot.set_phase(Phase::Fault);
            let repeated = if duplicate { Did::Acted } else { Did::Idle };
            assert_eq!(run.again(&mut slot), Ok(repeated), "duplicate {duplicate}");
            let calls = starts(&rig, A, registering) - before;
            assert_eq!(calls, usize::from(duplicate), "duplicate {duplicate}");
            assert_eq!((version(&slot, &key), slot.world().read(&key)), stored);
            assert_eq!(run.again(&mut slot), Ok(Did::Idle), "once a row");
            let marked: BTreeSet<(usize, usize)> = if duplicate {
                [(0, 0)].into()
            } else {
                BTreeSet::new()
            };
            assert_eq!(run.again, marked);
            rig.engine.release();
        }
    }

    #[test]
    fn an_ahead_plan_requests_an_effect_row_s_intent_before_its_step() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let (planned, task) = another(&rig, &mut slot, "t0r0", 0);
        let expected = ExpectedWork::new(vec![planned]);
        let plan = Arc::new(TaskPlan {
            ahead: true,
            ..(*plan(expected.clone(), None)).clone()
        });
        let mut run = Run::new(plan, Sending::default());
        assert_eq!(claim(&mut slot, &expected), Ok(Did::Acted));
        let row = &expected.tasks[0].rows[0];
        let status = |slot: &SlotContext| {
            let view = slot.world().snapshot();
            let event = view.events().find(|e| e.delivery_id == row.delivery);
            event.map(|e| e.status)
        };
        assert_eq!(run.step_row(&mut slot), Ok(Did::Acted));
        assert_eq!(slot.world().task_operations(task).len(), 1, "the intent");
        assert_eq!(status(&slot), Some(EventStatus::Pending), "no step yet");
        assert_eq!(run.step_row(&mut slot), Ok(Did::Acted));
        assert_eq!(status(&slot), Some(EventStatus::Handled));
        assert_eq!(slot.world().task_operations(task).len(), 1);
        let named = slot.counters().get(witness::NAMED_STORED).copied();
        assert_eq!(named, Some(1));
        let forms: Vec<u64> = rig
            .decisions()
            .into_iter()
            .filter(|decision| decision.1 == KIND_AHEAD)
            .map(|decision| decision.2)
            .collect();
        assert_eq!(
            forms,
            [(1 << 32) | 1, 1 << 32],
            "one form stands at each pick"
        );
        rig.engine.release();
    }

    /// `step_to` handles row 0, so `step_row` reaches row 1, whose event the intake stores `Pending` with no task.
    #[test]
    fn a_later_row_s_pending_event_bound_to_no_task_takes_no_intent() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let (planned, task) = another(&rig, &mut slot, "t0r0", 0);
        let second = Row::new(delivery(0, 1), RowKind::Effect(destination(1)));
        let rows = vec![planned.rows[0].clone(), second];
        let expected = ExpectedWork::new(vec![PlannedTask::new(rows, false)]);
        assert_eq!(claim(&mut slot, &expected), Ok(Did::Acted));
        step_to(&rig, &mut slot, task, &expected.tasks[0].rows[0]);
        let one = plan(expected, None);
        let rows = vec![RowPlan::Effect(0), RowPlan::Effect(1)];
        let two = TaskPlan {
            tasks: vec![PlanTask {
                rows,
                ..one.tasks[0].clone()
            }],
            ahead: true,
            ..(*one).clone()
        };
        let mut run = Run::new(Arc::new(two), Sending::default());
        rig.shared.world.push(0, arrival("t0r1"));
        let taken = slot.call(Verb::Intake(source(0)), None, |kernel| {
            kernel.intake(&source(0), 1)
        });
        let unbound = taken.expect("an intake").stored[0];
        let view = slot.world().snapshot();
        let event = event_at(&view, &delivery(0, 1));
        let held = event.map(|event| (event.id, event.status, event.task));
        let pending = Some((unbound, EventStatus::Pending, None));
        assert_eq!(held, pending, "the second row");
        assert_eq!(run.step_row(&mut slot), Ok(Did::Idle), "an unbound row");
        assert_eq!(slot.world().task_operations(task).len(), 1, "no intent");
        rig.engine.release();
    }
}
