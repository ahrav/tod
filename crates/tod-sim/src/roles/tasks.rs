//! The host and run role steps of the `tasks` scenario; the wait-row actions of both stand in `roles::waits`.
//! Each step draws the order of its own actions from the slot's workload stream.

use std::collections::BTreeSet;
use std::sync::Arc;

use OperationState::{Confirmed, Dispatched, Intended};
use TaskState::Running;
use tod_core::ports::record_store::Record;
use tod_core::predicates::Snapshot;
use tod_core::records::{
    DeliveryId, Event, EventId, EventStatus, Key, Operation, OperationId, OperationState, Receipt,
    Serves, Task, TaskId, TaskState,
};
use tod_core::verbs::{Lease, Step, StepEnd};
use tod_kernel::KernelError;

use crate::plan_tasks::{Closing, MAX_ROWS, RowPlan, TaskPlan, delivery, destination, request};
use crate::ports::Verb;
use crate::report::{Failure, Word};
use crate::roles::waits::{self, Registration};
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
    pub const LATE_RECORD_RECEIPT: &str = "receipt.late_record";
    pub const LATE_RECONCILE: &str = "receipt.late_reconcile";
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

fn stored_with(ctx: &SlotContext, key: &Key, receipt: &Receipt) -> bool {
    let held = ctx.world().read(key);
    matches!(held, Some(Record::Operation(op)) if op.state == Confirmed && op.receipt.as_ref() == Some(receipt))
}

/// The host step: `bind`; `reconcile` or `record_receipt` for a held write, and `record_receipt` once more after
/// `Confirmed`; the planned `cancel_task`, and the plan's closing verb for each operation of the cancelled task
/// with a held write.
pub struct Host {
    pub plan: Arc<TaskPlan>,
    /// The operations whose receipt this slot recorded once more after `Confirmed`.
    again: BTreeSet<OperationId>,
    /// The wait rows, by plan ordinal and row, whose `Completed` wait this slot offered a due timeout.
    timeouts: BTreeSet<(usize, usize)>,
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
    pub const fn new(plan: Arc<TaskPlan>) -> Self {
        Self {
            plan,
            again: BTreeSet::new(),
            timeouts: BTreeSet::new(),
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
    /// A closing verb that returns `Confirmed` counts its `row4` witness where the store holds the operation's
    /// task `Cancelled` after the call, and a keyed read of the store holds the operation `Confirmed` with the
    /// receipt of its held write.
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
                    candidates.push((at * MAX_ROWS + row, (key, form, held.id, receipt, task)));
                }
            }
        }
        let Some((key, form, id, receipt, task)) = ctx.pick(KIND_RECEIPT, candidates) else {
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
            let cancelled = ctx.world().snapshot().task(task).map(|held| held.state)
                == Some(TaskState::Cancelled);
            let counter = match (form, verb) {
                (Form::Again, _) => Some(witness::RECEIPT_AGAIN),
                (Form::Close, _) if !cancelled => None,
                (Form::Close, Closing::RecordReceipt) => Some(witness::ROW_4_RECORD_RECEIPT),
                (Form::Close, Closing::Reconcile) => Some(witness::ROW_4_RECONCILE),
                (Form::Late, Closing::RecordReceipt) => Some(witness::LATE_RECORD_RECEIPT),
                (Form::Late, Closing::Reconcile) => Some(witness::LATE_RECONCILE),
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
            let done = |held: &Task| held.state == TaskState::Done;
            class_after(ctx, &error, |snapshot| {
                snapshot.task(task).is_some_and(done)
            })
        })
    }
}

impl Role for Host {
    fn step(&mut self, ctx: &mut SlotContext) -> Result<Did, Failure> {
        let actions: [Action<Self>; 5] = [
            Self::bind,
            |host, ctx| waits::settle_completion(ctx, &host.plan),
            |host, ctx| waits::settle_timeout(ctx, &host.plan, &mut host.timeouts),
            Self::receipt,
            Self::cancel,
        ];
        first_enabled(self, ctx, KIND_HOST_ORDER, &actions)
    }
}

/// The run step: `claim`; the step for the next open row, with the row's wait or intent carried inside it or
/// registered or requested ahead of it; `dispatch`; park; finish; and, where the run enables `duplicate`, a
/// request made again with new bytes for a row that already has an operation, or a registration made again.
pub struct Run {
    pub plan: Arc<TaskPlan>,
    /// The rows, by plan ordinal and row, that this slot requested again.
    again: BTreeSet<(usize, usize)>,
}

/// The lease's task with its plan ordinal, where the slot holds a lease value on a planned task.
struct Held {
    lease: Lease,
    at: usize,
    view: Snapshot,
}

impl Run {
    #[must_use]
    pub const fn new(plan: Arc<TaskPlan>) -> Self {
        Self {
            plan,
            again: BTreeSet::new(),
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
            return Ok(Did::Idle);
        };
        let event = event_at(&held.view, &delivery(held.at, row));
        let Some(event) = event.filter(|event| {
            event.task == Some(held.lease.task) && event.status == EventStatus::Pending
        }) else {
            return Ok(Did::Idle);
        };
        let to = match rows[row] {
            RowPlan::Effect(to) => to,
            RowPlan::Wait(wait) if waits::held_back(&held.view, (held.at, row), &wait) => {
                return Ok(Did::Idle);
            }
            RowPlan::Wait(wait) => {
                let stored = held.view.wait(wait.correlation).is_some();
                let step =
                    !(self.plan.ahead && !stored) && !ctx.tried(Attempt("step", held.at, row));
                let step = step.then_some((0, Registration::Step(event.id)));
                let open = !stored && !ctx.tried(Attempt("register", held.at, row));
                let ahead = open.then_some((1, Registration::Ahead));
                let Some(form) = ctx.pick(KIND_AHEAD, step.into_iter().chain(ahead).collect())
                else {
                    return Ok(Did::Idle);
                };
                return waits::register(ctx, &held.view, &held.lease, (held.at, row), wait, form);
            }
        };
        let stored = operation_at(&held.view, held.lease.task, to).is_some();
        let step = !(self.plan.ahead && !stored) && !ctx.tried(Attempt("step", held.at, row));
        let step = step.then_some((0, Some(event.id)));
        let ahead = (!stored && !ctx.tried(Attempt("request", held.at, row))).then_some((1, None));
        let Some(step) = ctx.pick(KIND_AHEAD, step.into_iter().chain(ahead).collect()) else {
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

    /// While the write is held, `dispatch` skips the operation if the plan cancels its task.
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
            let key = Attempt("dispatch", held.at, row);
            if open
                && Self::handled(&held, row)
                && !(planned.cancelled && written)
                && !ctx.tried(key)
            {
                candidates.push((row, (key, operation.id)));
            }
        }
        let Some((key, operation)) = ctx.pick(KIND_DISPATCH, candidates) else {
            return Ok(Did::Idle);
        };
        attempt(ctx, key, |ctx| {
            let sent = fenced(ctx, Verb::Dispatch(operation), |kernel, lease| {
                kernel.dispatch(lease, operation)
            });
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
            let (stored, key) = match kind {
                RowPlan::Effect(to) => (
                    operation_at(&held.view, held.lease.task, *to).is_some(),
                    "request",
                ),
                RowPlan::Wait(wait) => {
                    let mine = held
                        .view
                        .wait(wait.correlation)
                        .filter(|stored| stored.task == held.lease.task);
                    (mine.is_some(), "again")
                }
            };
            let open = !ctx.tried(Attempt(key, held.at, row));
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
                self.again.insert((held.at, row));
                waits::register(
                    ctx,
                    &held.view,
                    &held.lease,
                    (held.at, row),
                    wait,
                    Registration::Again,
                )
            }
        }
    }

    /// Park, once every row's event is handled and a wait of the lease's task is `Open`.
    fn park(&mut self, ctx: &mut SlotContext) -> Result<Did, Failure> {
        let held = self.held(ctx);
        let rows = |held: &Held| 0..self.plan.tasks[held.at].rows.len();
        let Some(held) = held.filter(|held| rows(held).all(|row| Self::handled(held, row))) else {
            return Ok(Did::Idle);
        };
        waits::park(ctx, &held.view, held.lease.task, held.at)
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
        let actions: [Action<Self>; 6] = [
            |run, ctx| claim(ctx, &run.plan.expected),
            Self::step_row,
            Self::dispatch,
            Self::park,
            Self::finish,
            Self::again,
        ];
        first_enabled(self, ctx, KIND_RUN_ORDER, &actions)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan_tasks::PlanTask;
    use crate::ports::{Grant, Method, Outcome};
    use crate::roles::faults::grant_delivery;
    use crate::roles::fixture::{planned, step_and_dispatch};
    use crate::world::testing::{A, rig};
    use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};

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
                let mut host = Host::new(Arc::new(TaskPlan {
                    tasks: vec![PlanTask {
                        finding: None,
                        rows: vec![RowPlan::Effect(0)],
                        cancelled: true,
                    }],
                    closing,
                    ahead: false,
                    expected,
                    slots: 2,
                    findings: 0,
                }));
                assert_eq!(host.receipt(&mut slot), Ok(Did::Acted));
                assert_eq!(
                    slot.counters().get(counter).copied().unwrap_or(0),
                    u64::from(state == Confirmed && exact),
                    "{closing:?}, {state:?}, exact={exact}"
                );
            }
        }
    }
}
