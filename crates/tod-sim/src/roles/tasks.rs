//! The role steps of the `tasks` scenario. A slot's step draws the order in which it tries the pump, the host
//! step and the run step, and the host and the run step each draw the order of their own actions, all from the
//! slot's workload stream.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use OperationState::{Confirmed, Dispatched, Intended};
use TaskState::Running;
use tod_core::ports::record_store::Record;
use tod_core::predicates::Snapshot;
use tod_core::records::{
    DeliveryId, Event, EventId, EventStatus, Key, Operation, OperationId, OperationState, Receipt,
    Serves, TaskId, TaskState,
};
use tod_core::verbs::{Lease, Step, StepEnd};
use tod_kernel::KernelError;

use crate::plan_tasks::{Closing, MAX_ROWS, RowPlan, TaskPlan, delivery, destination, request};
use crate::ports::{Verb, hold};
use crate::report::{Failure, Word};
use crate::roles::intake::Pump;
use crate::roles::waits;
use crate::roles::{
    Class, Did, Role, attempt, claim, classify, fenced, finish, step_verb, task_of,
};
use crate::slot::{Attempt, SlotContext};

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

/// The plan ordinal of the planned task whose stored task is `task`.
pub(crate) fn ordinal(snapshot: &Snapshot, plan: &TaskPlan, task: TaskId) -> Option<usize> {
    let planned = &plan.expected.tasks;
    let mut tasks = planned.iter().map(|planned| task_of(snapshot, planned));
    tasks.position(|held| held.is_some_and(|held| held.id == task))
}

/// The one operation of `task` at the destination of fixture ordinal `to`.
fn operation_at(snapshot: &Snapshot, task: TaskId, to: usize) -> Option<&Operation> {
    let to = destination(to);
    let ours = snapshot.operations();
    let mut ours = ours.filter(|op| op.task == task && op.destination == to);
    let first = ours.next()?;
    ours.next().is_none().then_some(first)
}

fn receipt_of(snapshot: &Snapshot, operation: &Operation) -> Option<Receipt> {
    let log = snapshot.destinations().get(&operation.destination)?;
    let mut writes = log.writes.iter();
    let write = writes.find(|write| write.operation == operation.id);
    write.map(|write| write.receipt.clone())
}

fn payload(ctx: &SlotContext, held: &Operation) -> Option<Vec<u8>> {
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
pub struct Slot {
    pump: Pump,
    host: Host,
    run: Run,
}

impl Slot {
    #[must_use]
    pub(crate) const fn new(pump: Pump, host: Host, run: Run) -> Self {
        Self { pump, host, run }
    }
}

impl Role for Slot {
    fn step(&mut self, ctx: &mut SlotContext) -> Result<Did, Failure> {
        for at in order(ctx, KIND_ROLE_ORDER, 3) {
            let did = match at {
                0 => self.pump.step(ctx)?,
                1 => self.host.step(ctx)?,
                _ => self.run.step(ctx)?,
            };
            if did == Did::Acted || ctx.is_dead() {
                return Ok(did);
            }
        }
        Ok(Did::Idle)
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
            bound.err().map(|error| classify(&error, false)).transpose()
        })
    }

    /// A receipt call for a held write: for an operation that is not `Confirmed` and whose task the plan does not
    /// cancel, `reconcile` or `record_receipt` by a draw; for one of a task that the plan cancels, once the task
    /// reads `Cancelled`, the plan's closing verb; and where the run enables `duplicate`, `record_receipt` once
    /// more for a `Confirmed` operation, once for each operation.
    ///
    /// A closing verb that returns `Confirmed` counts its `row4` witness where a keyed read of the store after
    /// the call holds the operation `Confirmed` with the receipt of its held write.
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
                (Form::Again, _) => Some(witness::RECEIPT_AGAIN),
                (Form::Close, Closing::RecordReceipt) => Some(witness::ROW_4_RECORD_RECEIPT),
                (Form::Close, Closing::Reconcile) => Some(witness::ROW_4_RECONCILE),
                (Form::Late, _) => None,
            };
            let counter = counter.filter(|_| state == Confirmed);
            let counter =
                counter.filter(|_| form != Form::Close || stored_with(ctx, &target, &receipt));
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
}

/// The operations of planned-cancel tasks whose `dispatch` a slot holds in flight. The run roles of one
/// scenario share one set.
pub(crate) type Sending = Arc<Mutex<BTreeSet<OperationId>>>;

const SENDING: &str = "the dispatches in flight";

/// The lease's task with its plan ordinal, where the slot holds a lease value on a planned task.
pub(crate) struct Held {
    pub(crate) lease: Lease,
    pub(crate) at: usize,
    pub(crate) view: Snapshot,
}

impl Run {
    #[must_use]
    pub(crate) const fn new(plan: Arc<TaskPlan>, sending: Sending) -> Self {
        Self {
            plan,
            again: BTreeSet::new(),
            sending,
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
        event.is_some_and(|event| {
            event.status == EventStatus::Handled && event.task == Some(held.lease.task)
        })
    }

    /// The step for the first row whose event is not handled, once that event reads as bound to the lease's
    /// task. Its intent is named in the step also where it was stored ahead of it.
    fn step_row(&mut self, ctx: &mut SlotContext) -> Result<Did, Failure> {
        let Some(held) = self.held(ctx) else {
            return Ok(Did::Idle);
        };
        let rows = &self.plan.tasks[held.at].rows;
        let Some(row) = (0..rows.len()).find(|&row| !Self::handled(&held, row)) else {
            return waits::park(ctx, &held, rows);
        };
        let event = event_at(&held.view, &delivery(held.at, row));
        let Some(event) = event.filter(|event| {
            event.task == Some(held.lease.task) && event.status == EventStatus::Pending
        }) else {
            return Ok(Did::Idle);
        };
        let to = match rows[row] {
            RowPlan::Effect(to) => to,
            RowPlan::Wait(wait) => return waits::step_row(ctx, &held, row, wait, event.id),
        };
        let stored = operation_at(&held.view, held.lease.task, to).is_some();
        let ahead = ("request", self.plan.ahead);
        let Some(step) = step_form(ctx, (held.at, row), event.id, ahead, stored) else {
            return Ok(Did::Idle);
        };
        self.request(ctx, &held, row, to, step)
    }

    /// `request_effect` for the row, or with `step` the step that handles that event and carries the intent.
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
        let successor = payload.as_ref().is_some_and(|bytes| succeeds(bytes, &ours));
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
            let error = sent.and_then(Result::err);
            error.map(|error| classify(&error, false)).transpose()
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
    use crate::ports::scripted::{Scripted, Seen};
    use crate::ports::{Grant, Method, Outcome, SlotId};
    use crate::report::FailureId;
    use crate::roles::faults::grant_delivery;
    use crate::roles::fixture::{
        another, before_calls, past, planned, row_event, step_and_dispatch, step_to,
    };
    use crate::world::World;
    use crate::world::testing::{A, B, Rig, START, rig};
    use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
    use tod_core::predicates::ExpectedWork;
    use tod_core::records::WorkerId;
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
    #[test]
    fn a_nested_dispatch_leaves_a_planned_cancel_write_to_the_closing_verb() {
        for (closing, counter) in [
            (Closing::RecordReceipt, witness::ROW_4_RECORD_RECEIPT),
            (Closing::Reconcile, witness::ROW_4_RECONCILE),
        ] {
            let rig = rig();
            let world = Arc::clone(&rig.shared.world);
            let mut outer = rig.slot(A, 0);
            let (planned, task) = another(&rig, &mut outer, "t0r0", 0);
            let expected = ExpectedWork::new(vec![planned]);
            let plan = plan(expected.clone(), Some(closing));
            let sending = Sending::default();
            let mut first = Run::new(Arc::clone(&plan), Arc::clone(&sending));
            let second = Run::new(Arc::clone(&plan), sending);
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
            let mut inner = hold(&nested, "the nested slot");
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
}
