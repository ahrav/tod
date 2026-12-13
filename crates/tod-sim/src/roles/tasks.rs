//! The host and run role steps of the `tasks` scenario, with their task and effect-row actions; the wait-row
//! actions of both stand in `roles::waits`. Each step draws the order in which it tries its actions from the
//! slot's workload stream and does the first enabled one, so neither the pump nor the host starves the run
//! step under some plans.

use std::collections::BTreeSet;
use std::sync::Arc;

use OperationState::{Confirmed, Dispatched, Intended};
use TaskState::Running;
use tod_core::predicates::Snapshot;
use tod_core::records::{
    DeliveryId, Event, EventId, EventStatus, Operation, OperationId, OperationState, Receipt,
    TaskId, TaskState,
};
use tod_core::verbs::{LEASE_TERM_MS, Lease, Step, StepEnd};
use tod_kernel::KernelError;

use crate::plan_tasks::{Closing, MAX_ROWS, RowPlan, TaskPlan, delivery, destination, request};
use crate::ports::Verb;
use crate::report::{Failure, Word};
use crate::roles::waits::{self, Registration};
use crate::roles::{
    Class, Did, Role, attempt, claim, classify, fenced, finish, step_verb, task_of,
};
use crate::slot::{Attempt, SlotContext, Stamp};

pub const KIND_HOST_ORDER: u16 = 0x0500;
pub const KIND_RUN_ORDER: u16 = 0x0501;
pub const KIND_BIND: u16 = 0x0502;
pub const KIND_RECEIPT: u16 = 0x0503;
pub const KIND_RECEIPT_VERB: u16 = 0x0504;
pub const KIND_CANCEL: u16 = 0x0506;
pub const KIND_AHEAD: u16 = 0x0508;
pub const KIND_DISPATCH: u16 = 0x0509;
pub const KIND_AGAIN: u16 = 0x050a;

/// The role side's witness counters, counted at the outcome through the slot context.
pub mod witness {
    pub const ROW_3_AGAIN: &str = "row3.again";
    pub const ROW_3_SUCCESSOR: &str = "row3.successor";
    pub const ROW_4_RECORD_RECEIPT: &str = "row4.record_receipt";
    pub const ROW_4_RECONCILE: &str = "row4.reconcile";
    pub const GOAL_PAIR: &str = "goal_pair";
    pub const RECEIPT_AGAIN: &str = "fault.receipt_again";
    /// A step answered `Ok` that names an intent or a wait stored ahead of it.
    pub const NAMED_STORED: &str = "step.named_stored";
}

/// The order of `count` actions: one draw below `count!`, recorded under `kind`, read as a Lehmer code.
fn order(ctx: &mut SlotContext, kind: u16, count: usize) -> Vec<usize> {
    let total = (1..=u64::try_from(count).expect("a small count")).product();
    let mut code = ctx.draw(total);
    ctx.decide(kind, code);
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

/// `stored` was created before the lease was granted, and its payload, whose first 16 bytes name the worker
/// that built it, names another worker than the slot's: the lease's holder succeeds the one that requested it.
fn succeeds(ctx: &SlotContext, stored: Option<&Operation>, lease: &Lease) -> bool {
    let granted = lease.expires_at.as_millis().saturating_sub(LEASE_TERM_MS);
    let Some(held) = stored.filter(|held| held.created_at.as_millis() < granted) else {
        return false;
    };
    let blobs = ctx.world().host().ports().blob_store;
    let payload = blobs.get(held.compartment, &held.payload_hash);
    payload
        .ok()
        .flatten()
        .is_some_and(|bytes| !bytes.starts_with(&ctx.worker().to_bytes()))
}

/// Reports `duplicate` where an action made again answered `Ok` and the state moved inside it.
pub(crate) fn changed_again(ctx: &mut SlotContext, again: bool, before: Stamp) {
    if again && ctx.stamp() != before {
        ctx.changed(Word::Duplicate);
    }
}

/// Classifies a verb's error, with `moved` read from the store after the call for `IllegalTransition` alone.
pub(crate) fn class_after(
    ctx: &SlotContext,
    error: &KernelError,
    moved: impl FnOnce(&Snapshot) -> bool,
) -> Result<Option<Class>, Failure> {
    let illegal = matches!(error, KernelError::IllegalTransition);
    classify(error, illegal && moved(&ctx.world().snapshot())).map(Some)
}

pub(crate) fn not_running(task: TaskId) -> impl FnOnce(&Snapshot) -> bool {
    move |snapshot| snapshot.task(task).is_none_or(|held| held.state != Running)
}

/// The host step: `bind`; `settle_wait` with a completion or a timeout; `reconcile` or `record_receipt` for a
/// held write, and `record_receipt` once more after
/// `Confirmed`; the planned `cancel_task`, and the plan's closing verb for each operation of the cancelled task
/// with a held write.
pub struct Host {
    pub plan: Arc<TaskPlan>,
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
    pub const fn new(plan: Arc<TaskPlan>) -> Self {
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
        let Some((key, form, operation, receipt)) = ctx.pick(KIND_RECEIPT, candidates) else {
            return Ok(Did::Idle);
        };
        let drawn = ctx.draw(2);
        let verb = match form {
            Form::Late if drawn == 1 => Closing::Reconcile,
            Form::Late | Form::Again => Closing::RecordReceipt,
            Form::Close => self.plan.closing,
        };
        ctx.decide(KIND_RECEIPT_VERB, u64::from(verb == Closing::Reconcile));
        if form == Form::Again {
            self.again.insert(operation);
        }
        attempt(ctx, key, |ctx| {
            let before = ctx.stamp();
            let (state, class) = close(ctx, verb, operation, receipt)?;
            changed_again(ctx, form == Form::Again && state.is_some(), before);
            let counter = match (form, verb) {
                (Form::Again, _) => Some(witness::RECEIPT_AGAIN),
                (Form::Close, Closing::RecordReceipt) => Some(witness::ROW_4_RECORD_RECEIPT),
                (Form::Close, Closing::Reconcile) => Some(witness::ROW_4_RECONCILE),
                (Form::Late, _) => None,
            };
            if let Some(counter) = counter.filter(|_| state == Some(Confirmed)) {
                ctx.count(counter);
            }
            Ok(class)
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
            class_after(ctx, &error, |snapshot| {
                let state = snapshot.task(task).map(|held| held.state);
                matches!(state, Some(TaskState::Done | TaskState::Cancelled))
            })
        })
    }
}

/// Calls `verb` on `operation`, with `receipt` for `record_receipt`, and returns the state it answered or the
/// class of its error. An `IllegalTransition` is a move where the operation stands `Confirmed` after the call.
fn close(
    ctx: &mut SlotContext,
    verb: Closing,
    operation: OperationId,
    receipt: Receipt,
) -> Result<(Option<OperationState>, Option<Class>), Failure> {
    let answered = match verb {
        Closing::RecordReceipt => ctx.call(Verb::RecordReceipt(operation), None, |kernel| {
            kernel.record_receipt(operation, receipt)
        }),
        Closing::Reconcile => ctx.call(Verb::Reconcile(operation), None, |kernel| {
            kernel.reconcile(operation)
        }),
    };
    match answered {
        Ok(state) => Ok((Some(state), None)),
        Err(error) => {
            let confirmed = |snapshot: &Snapshot| {
                let held = snapshot.operation(operation);
                held.is_some_and(|held| held.state == Confirmed)
            };
            Ok((None, class_after(ctx, &error, confirmed)?))
        }
    }
}

impl Role for Host {
    fn step(&mut self, ctx: &mut SlotContext) -> Result<Did, Failure> {
        let actions: [Action<Self>; 5] = [
            Self::bind,
            |host, ctx| waits::settle_completion(ctx, &host.plan),
            |host, ctx| waits::settle_timeout(ctx, &host.plan),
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
    /// The count of intents this slot built, which gives each its own bytes.
    sent: u64,
    /// The rows, by plan ordinal and row, that this slot requested or registered again.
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
            sent: 0,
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

    /// The bytes of an intent: the building worker's id, then the row and this slot's count of intents.
    fn bytes(&mut self, ctx: &SlotContext, at: usize, row: usize) -> Vec<u8> {
        self.sent = self.sent.wrapping_add(1);
        let mut bytes = ctx.worker().to_bytes().to_vec();
        bytes.extend(format!("t{at}r{row}n{}", self.sent).into_bytes());
        bytes
    }

    /// Whether the row's continuation goes ahead of its step: always where the plan says so, else by a draw.
    fn ahead(&self, ctx: &mut SlotContext) -> bool {
        let drawn = ctx.draw(2) == 0;
        let ahead = self.plan.ahead || drawn;
        ctx.decide(KIND_AHEAD, u64::from(ahead));
        ahead
    }

    /// The step for the first row whose event is not handled, once that event reads as bound to the lease's
    /// task. Its wait or intent is named in the step also where it was stored ahead of it.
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
        let event = event.id;
        let to = match rows[row] {
            RowPlan::Effect(to) => to,
            RowPlan::Wait(wait) if waits::held_back(&held.view, (held.at, row), &wait) => {
                return Ok(Did::Idle);
            }
            RowPlan::Wait(wait) => {
                let ahead = held.view.wait(wait.correlation).is_none() && self.ahead(ctx);
                let form = if ahead {
                    Registration::Ahead
                } else {
                    Registration::Step(event)
                };
                let (view, lease) = (&held.view, &held.lease);
                return waits::register(ctx, view, lease, (held.at, row), wait, form);
            }
        };
        let ahead = operation_at(&held.view, held.lease.task, to).is_none() && self.ahead(ctx);
        let step = (!ahead).then_some(event);
        self.request(ctx, &held, row, to, step)
    }

    /// `request_effect` for the row, or with `step` the step that handles that event and carries the intent.
    /// A request made again counts `row3.again` where the row had an operation, and a request by a lease
    /// granted after the row's operation was created counts `row3.successor`.
    fn request(
        &mut self,
        ctx: &mut SlotContext,
        held: &Held,
        row: usize,
        to: usize,
        step: Option<EventId>,
    ) -> Result<Did, Failure> {
        let stored = operation_at(&held.view, held.lease.task, to);
        let successor = succeeds(ctx, stored, &held.lease);
        let (again, named) = (
            stored.is_some() && step.is_none(),
            stored.is_some() && step.is_some(),
        );
        let effect = request(to, self.bytes(ctx, held.at, row));
        let task = held.lease.task;
        let was = step.is_none() && not_running(task)(&held.view);
        let name = if step.is_some() { "step" } else { "request" };
        attempt(ctx, Attempt(name, held.at, row), |ctx| {
            let before = ctx.stamp();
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
                    changed_again(ctx, again, before);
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
                Some(Err(error)) => class_after(ctx, &error, |view| was || not_running(task)(view)),
                None => Ok(None),
            }
        })
    }

    /// `dispatch` of the first stepped effect row whose operation is `Intended` or `Dispatched`. An operation of
    /// a task that the plan cancels goes to `dispatch` only while its write is not held, so the host's closing
    /// verb settles a held write.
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
        let task = held.lease.task;
        attempt(ctx, key, |ctx| {
            let sent = fenced(ctx, Verb::Dispatch(operation), |kernel, lease| {
                kernel.dispatch(lease, operation)
            });
            let Some(Err(error)) = sent else {
                return Ok(None);
            };
            class_after(ctx, &error, |snapshot| {
                let state = snapshot.operation(operation).map(|held| held.state);
                let open = matches!(state, Some(Intended | Dispatched));
                not_running(task)(snapshot) || !open
            })
        })
    }

    /// A request or a registration made again, once for each row, where the run enables `duplicate`.
    fn again(&mut self, ctx: &mut SlotContext) -> Result<Did, Failure> {
        let held = ctx
            .enabled(Word::Duplicate)
            .then(|| self.held(ctx))
            .flatten();
        let Some(held) = held else {
            return Ok(Did::Idle);
        };
        let mut candidates = Vec::new();
        for (row, kind) in self.plan.tasks[held.at].rows.iter().enumerate() {
            let stored = match kind {
                RowPlan::Effect(to) => operation_at(&held.view, held.lease.task, *to).is_some(),
                RowPlan::Wait(wait) => held
                    .view
                    .wait(wait.correlation)
                    .is_some_and(|stored| stored.task == held.lease.task),
            };
            if stored && !self.again.contains(&(held.at, row)) {
                candidates.push((row, (row, *kind)));
            }
        }
        let Some((row, kind)) = ctx.pick(KIND_AGAIN, candidates) else {
            return Ok(Did::Idle);
        };
        self.again.insert((held.at, row));
        match kind {
            RowPlan::Effect(to) => self.request(ctx, &held, row, to, None),
            RowPlan::Wait(wait) => waits::register(
                ctx,
                &held.view,
                &held.lease,
                (held.at, row),
                wait,
                Registration::Again,
            ),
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
        let snapshot = ctx.world().snapshot();
        let goal = |at: usize| {
            let held = task_of(&snapshot, &self.plan.expected.tasks[at]);
            let done = held.filter(|held| held.state == TaskState::Done)?;
            operation_at(&snapshot, done.id, 0).map(|operation| operation.id)
        };
        let goals = (0..self.plan.tasks.len()).filter(|&at| self.plan.tasks[at].finding.is_none());
        let goals: Vec<usize> = goals.collect();
        let ids: Option<BTreeSet<OperationId>> = goals.iter().map(|&at| goal(at)).collect();
        if did == Did::Acted && goals.len() == 2 && ids.is_some_and(|ids| ids.len() == 2) {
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
