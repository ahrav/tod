//! Episode 2 uses `defines` to evaluate a proposed commit against pre-commit store state. The claim watch, the
//! first-claim entry and the rows use `Ahead` and `Applied` to evaluate the records the store holds after an
//! applied commit against the engine's reads before that commit. The row 13 watch and row 10 use `refusal` to
//! read a refusal from a call and its outcome alone. The engine runs store reads for `defines`, `Ahead`, and
//! `Applied` outside its lock, with
//! the oracle on and off alike, and keeps the counts. The engine counts the fault words and row 11 from its
//! grants and marks.

use tod_core::ports::record_store::{
    CommitError, IndexEntry, PageLimit, Record, RecordKind, RecordStore, Versioned,
};
use tod_core::records::{
    CorrelationId, DestinationId, EventStatus, FencingToken, Key, OperationState, Serves, SourceId,
    Task, TaskId, TaskState, Timestamp, WaitState, WorkerId,
};
use tod_core::verbs::{Lease, StepEnd};

use crate::faults::FencedVerb;
use crate::ports::{Call, Completion, Keys, Method, OperationPut, Outcome, TaskPut, Verb, WaitPut};
use crate::slot::Mark;
use crate::world::World;

/// An applied commit advances a source's stored cursor to or before its last push, so the advance covers a
/// delivery.
pub const ROW_1_STORED: &str = "row1.stored";
pub const ROW_1_ACKED: &str = "row1.acked";
pub const ROW_2: &str = "row2";
pub const PUSH_DURING_REGISTRATION: &str = "wait.push_during_registration";
pub const ROW_7: &str = "row7";
pub const ROW_9: &str = "row9";
pub const FACT_AFTER_TAKEOVER: &str = "fact.after_takeover";
pub const WAIT_RESUMED_ELSEWHERE: &str = "wait.resumed_elsewhere";
pub const ROW_10: &str = "row10";
pub const ROW_11: &str = "row11";
pub const ROW_13_REGISTER_WAIT: &str = "row13.register_wait";
pub const ROW_13_REQUEST_EFFECT: &str = "row13.request_effect";
pub const ROW_13_DISPATCH: &str = "row13.dispatch";
pub const ROW_14: &str = "row14";
pub const MARK_REFUSED: &str = "authority.mark_refused";
pub const BIND_REFUSED: &str = "authority.bind_refused";
pub const STEP_REFUSED: &str = "authority.step_refused";
pub const FINISH_REFUSED: &str = "finish.result_refused";
pub const FINISH_COUNTED: &str = "finish.counted";
pub const FINISH_FULL: &str = "finish.full";
/// A bind, a mark of a send or a step read the first rung of the fixture's last ladder. No one state of the
/// store holds that rung in a chain, so the verb's walk read two rows that the operator moved in turn.
pub const WALK_BIND: &str = "ladder.walk_bind";
pub const WALK_MARK: &str = "ladder.walk_mark";
pub const WALK_STEP: &str = "ladder.walk_step";
pub const EPISODE_3: &str = "episode3";
/// When `deliver` completes on the slot marked `lost_answer`, Episode 4 checks for the operation's write at the
/// destination.
pub const EPISODE_4: &str = "episode4";
pub const NESTED_COMMIT: &str = "fault.nested_commit";
pub const APPLIED_UNAVAILABLE: &str = "fault.applied_unavailable";
pub const CRASH_AFTER_COMMIT: &str = "fault.crash_after_commit";
/// The slot crashes after its `intake` commit applies and before it acknowledges the source.
pub const CRASH_BEFORE_ACK: &str = "fault.crash_before_ack";
pub const FAILED_STORE_READ: &str = "fault.failed_store_read";
pub const FAILED_INTAKE_STORE_READ: &str = "fault.failed_store_read.intake";
pub const FAILED_SOURCE_READ: &str = "fault.failed_source_read";
pub const FAILED_ACK: &str = "fault.failed_ack";
pub const ACK_AGAIN: &str = "fault.ack_again";
pub const REFUSED_SEND: &str = "refusal.sent";
pub const REFUSAL_FAILED: &str = "refusal.failed";
pub const REFUSAL_NOT_FINAL: &str = "refusal.not_final";
pub const REFUSAL_STOOD: &str = "refusal.stood";
pub const REFUSAL_OVERTAKEN: &str = "refusal.overtaken";
pub const REFUSAL_SENT_AGAIN: &str = "refusal.sent_again";
/// An `intake` commit that moved its cursor after an earlier commit of the same verb took exactly
/// `COMMIT_BOUND` deliveries out of a backlog of more than `COMMIT_BOUND` at its read; counted once a verb.
pub const SPLIT_READ: &str = "workload.split_read";
/// An applied `intake` commit whose consumed deliveries repeat a key among themselves, one count a commit.
pub const REPEAT_INSIDE: &str = "workload.repeat_read.inside";
/// An applied `intake` commit that consumed a delivery whose key a push ahead of its read holds, one count a
/// commit.
pub const REPEAT_ACROSS: &str = "workload.repeat_read.across";
pub const STEP_REPLACED: &str = "step.replaced";
pub const STEP_UNLISTED: &str = "step.unlisted";
pub const STEP_WOKEN: &str = "step.woken";
pub const FENCED_CONTENDED: &str = "fenced.contended";
pub const FENCED_OUT_OF_RANGE: &str = "fenced.out_of_range";
pub const FENCED_TOO_LARGE: &str = "fenced.too_large";

macro_rules! same_names {
    ($($verb:literal),* $(,)?) => {
        [$([
            concat!("put.same.", $verb, ".scope"),
            concat!("put.same.", $verb, ".event"),
            concat!("put.same.", $verb, ".task"),
            concat!("put.same.", $verb, ".wait"),
            concat!("put.same.", $verb, ".operation"),
            concat!("put.same.", $verb, ".trace_entry"),
            concat!("put.same.", $verb, ".subject"),
            concat!("put.same.", $verb, ".link"),
            concat!("put.same.", $verb, ".claim"),
            concat!("put.same.", $verb, ".source_cursor"),
            concat!("put.same.", $verb, ".note"),
            concat!("put.same.", $verb, ".spend"),
            concat!("put.same.", $verb, ".connection"),
        ]),*]
    };
}

/// Each `Verb` variant has one row, in variant order. `None` selects the final `host` row.
const SAME: [[&str; 13]; 13] = same_names!(
    "intake",
    "intake_health",
    "bind",
    "claim",
    "commit_step",
    "register_wait",
    "request_effect",
    "dispatch",
    "settle_wait",
    "record_receipt",
    "reconcile",
    "cancel_task",
    "host",
);

/// `same` returns the counter name for puts that preserve the stored record.
#[must_use]
pub fn same(verb: Option<&Verb>, kind: RecordKind) -> &'static str {
    let row = match verb {
        Some(Verb::Intake(_)) => 0,
        Some(Verb::IntakeHealth(_)) => 1,
        Some(Verb::Bind(_)) => 2,
        Some(Verb::Claim(_)) => 3,
        Some(Verb::CommitStep { .. }) => 4,
        Some(Verb::RegisterWait(_)) => 5,
        Some(Verb::RequestEffect(_)) => 6,
        Some(Verb::Dispatch(_)) => 7,
        Some(Verb::SettleWait(..)) => 8,
        Some(Verb::RecordReceipt(_)) => 9,
        Some(Verb::Reconcile(_)) => 10,
        Some(Verb::CancelTask(_)) => 11,
        None => 12,
    };
    let column = RecordKind::ALL.iter().position(|held| *held == kind);
    SAME[row][column.unwrap_or_default()]
}

macro_rules! slept_names {
    ($($verb:literal),* $(,)?) => {
        [$([
            concat!("settle.", $verb, ".absent"),
            concat!("settle.", $verb, ".pending"),
            concat!("settle.", $verb, ".running"),
            concat!("settle.", $verb, ".woken"),
            concat!("settle.", $verb, ".waiting"),
            concat!("settle.", $verb, ".done"),
            concat!("settle.", $verb, ".cancelled"),
        ]),*]
    };
}

const SLEPT: [[&str; 7]; 4] = slept_names!("settle_wait", "register_wait", "commit_step", "other");

/// `slept` returns the counter name of a settlement's commit: the verb of its mark and the state the wait's
/// task held ahead of the commit. For a `Running` task, `task.woken` selects the counter suffix: `true`
/// selects `woken`; `false` selects `running`.
#[must_use]
pub fn slept(verb: Option<&Verb>, ahead: Option<&Task>) -> &'static str {
    let row = match verb {
        Some(Verb::SettleWait(..)) => 0,
        Some(Verb::RegisterWait(_)) => 1,
        Some(Verb::CommitStep { .. }) => 2,
        _ => 3,
    };
    let column = match ahead.map(|task| (task.state, task.woken)) {
        None => 0,
        Some((TaskState::Pending, _)) => 1,
        Some((TaskState::Running, false)) => 2,
        Some((TaskState::Running, true)) => 3,
        Some((TaskState::Waiting, _)) => 4,
        Some((TaskState::Done, _)) => 5,
        Some((TaskState::Cancelled, _)) => 6,
    };
    SLEPT[row][column]
}

pub(crate) type Stored<'a> = &'a dyn Fn(&Key) -> Option<Versioned>;

pub(crate) fn stores_an_outcome(put: &OperationPut) -> bool {
    use OperationState::{Confirmed, Failed, Unknown};
    matches!(put.state, Unknown | Failed) || put.state == Confirmed && put.receipt
}

/// `pending_completion` tests whether the store holds a matching completion for `wait`: the wait is absent,
/// and a `Pending` event with correlation ID `wait` matches the lease's task row's compartment whenever that
/// row exists. The event is unbound or bound to the lease's task.
pub(crate) fn pending_completion(world: &World, wait: CorrelationId, lease: &Lease) -> bool {
    if world.stored(&Key::Wait(wait)).is_some() {
        return false;
    }
    let home = world.task(lease.task).map(|task| task.compartment);
    let entry = IndexEntry::PendingCorrelation(wait);
    let store = world.host().record_store();
    let matches = |row: &Versioned| match row.record() {
        Record::Event(event) => {
            home.is_none_or(|home| event.compartment == home)
                && event.task.is_none_or(|task| task == lease.task)
        }
        _ => false,
    };
    let mut after = None;
    loop {
        let page = store.records_with(&entry, after.as_ref(), PageLimit::MAX);
        let page = page.expect("the in-memory store answers every read");
        if page.iter().any(matches) {
            return true;
        }
        if page.len() < PageLimit::MAX.get() {
            return false;
        }
        after = page.last().map(|row| row.record().key());
    }
}

pub(crate) fn defines(
    verb: &Verb,
    lease: &Lease,
    call: &Call,
    stored: Stored<'_>,
    completion_pending: bool,
) -> Option<FencedVerb> {
    use OperationState::{Dispatched, Intended};
    if call.method != Method::Commit {
        return None;
    }
    let version = |key: &Key| stored(key).map(|row| row.version());
    let owner = |task: TaskId| match stored(&Key::Task(task)).map(Versioned::into_record) {
        Some(Record::Task(held)) => Some((held.serves, held.compartment)),
        _ => None,
    };
    let (serves, home) = owner(lease.task)?;
    let kept =
        |put: &TaskPut| put.id != lease.task || (put.serves, put.compartment) == (serves, home);
    if !call.tasks.iter().all(kept) {
        return None;
    }
    let operation = |put: &OperationPut| {
        let row = stored(&Key::Operation(put.id));
        let expected = put.expect.holds(row.as_ref().map(Versioned::version));
        let held = match row.as_ref().map(Versioned::record) {
            Some(Record::Operation(held))
                if held.compartment != home || held.destination != put.destination =>
            {
                return None;
            }
            Some(Record::Operation(held)) => Some((held.state, held.task)),
            _ => None,
        };
        (put.task == lease.task && put.compartment == home && expected).then_some(held)
    };
    let defining = match verb {
        Verb::RegisterWait(id) => {
            let consumes = |put: &Completion| {
                let row = stored(&Key::Event(put.event));
                let expected = put.expect.holds(row.as_ref().map(Versioned::version));
                let pending = match row.as_ref().map(Versioned::record) {
                    Some(Record::Event(held)) => {
                        held.status == EventStatus::Pending
                            && held.compartment == home
                            && held.correlation_id == Some(*id)
                            && held.task.is_none_or(|bound| bound == lease.task)
                    }
                    _ => false,
                };
                let named = put.wait == *id && put.task == lease.task && put.compartment == home;
                named && expected && pending
            };
            let creates = |put: &WaitPut| {
                let state = match put.state {
                    WaitState::Open => !completion_pending && !call.handled.contains(id),
                    WaitState::Completed => call.completions.iter().any(consumes),
                    WaitState::TimedOut | WaitState::Cancelled => false,
                };
                let named = put.id == *id && put.task == lease.task && put.compartment == home;
                named && state && put.expect.holds(None)
            };
            let absent = stored(&Key::Wait(*id)).is_none();
            (call.waits.iter().any(creates) && absent).then_some(FencedVerb::RegisterWait)
        }
        Verb::RequestEffect(to) => {
            let intends = |put: &OperationPut| {
                let open = |held: Option<(OperationState, TaskId)>| {
                    held.is_none_or(|(state, from)| {
                        let handed_over = matches!(serves, Serves::Finding(_))
                            && owner(from) == Some((serves, home));
                        state == Intended && (from == lease.task || handed_over)
                    })
                };
                put.state == Intended && put.destination == *to && operation(put).is_some_and(open)
            };
            let intended = call.operations.iter().any(intends);
            intended.then_some(FencedVerb::RequestEffect)
        }
        Verb::Dispatch(id) => {
            let sends = |put: &OperationPut| {
                let marked = put.id == *id && put.state == Dispatched;
                marked && operation(put) == Some(Some((Intended, lease.task)))
            };
            let sent = call.operations.iter().any(sends);
            sent.then_some(FencedVerb::Dispatch)
        }
        _ => None,
    }?;
    let token = |task: &TaskId| match stored(&Key::Task(*task)).map(Versioned::into_record) {
        Some(Record::Task(held)) => Some(held.fencing_token),
        _ => None,
    };
    let own = (lease.task, lease.token);
    let mut others = call.fences.iter().filter(|fence| **fence != own);
    let holds = call
        .checks
        .iter()
        .all(|(key, expect)| expect.holds(version(key)))
        && others.all(|(task, presented)| presented.passes(token(task)));
    holds.then_some(defining)
}

pub(crate) fn grants(held: &Task, worker: WorkerId, prior: FencingToken, now: Timestamp) -> bool {
    held.lease_holder == Some(worker)
        && held.fencing_token > prior
        && held.state == TaskState::Running
        && held.lease_expires_at.is_some_and(|expiry| now <= expiry)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refusal {
    Fenced,
    Conflict,
}

pub(crate) fn refusal(
    call: &Call,
    outcome: &Outcome,
    task: TaskId,
    token: FencingToken,
) -> Option<Refusal> {
    let mut fences = call.fences.iter().filter(|(fenced, _)| *fenced == task);
    let own = fences.next() == Some(&(task, token)) && fences.all(|fence| *fence == (task, token));
    match outcome {
        Outcome::Refused(CommitError::Fenced(fenced)) if own && *fenced == task => {
            Some(Refusal::Fenced)
        }
        Outcome::Refused(CommitError::Conflict(Key::Task(conflict)))
            if own && *conflict == task =>
        {
            Some(Refusal::Conflict)
        }
        _ => None,
    }
}

#[derive(Debug, Default)]
pub(crate) struct Ahead {
    holder: Option<(Option<WorkerId>, FencingToken)>,
    pending: bool,
    entered: Option<Timestamp>,
    live: bool,
    free: Vec<DestinationId>,
    positions: Vec<(SourceId, u64)>,
    rows: Vec<(Key, Record)>,
    /// The first `Open` wait among the commit's puts, with its task as the store holds it.
    slept: Option<(CorrelationId, TaskId, Option<Task>)>,
    /// `task` captures the leased task before the step commits.
    task: Option<Task>,
    /// `intents` holds the key and the destination of each `Intended` operation that is the task's one
    /// operation at a destination the step names.
    intents: Vec<(Key, DestinationId)>,
}

impl Ahead {
    pub(crate) fn read(
        world: &World,
        mark: Option<&Mark>,
        call: &Call,
        entered: Timestamp,
    ) -> Self {
        let mut ahead = Self {
            entered: Some(entered),
            ..Self::default()
        };
        let source = |source: &SourceId| (source.clone(), position(world, source, call.method));
        let puts = match &call.keys {
            Keys::Puts(puts) if call.method == Method::Commit => puts,
            Keys::Source(acked) if call.method == Method::Ack => {
                ahead.positions.push(source(acked));
                return ahead;
            }
            _ => return ahead,
        };
        ahead.positions = puts
            .iter()
            .filter_map(|key| match key {
                Key::SourceCursor(stored) => Some(source(stored)),
                _ => None,
            })
            .collect();
        let held = |key: &Key| world.read(key).map(|record| (key.clone(), record));
        ahead.rows = puts.iter().filter_map(held).collect();
        ahead.slept = ahead.rows.iter().find_map(|(_, record)| match record {
            Record::Wait(wait) if wait.state == WaitState::Open => {
                Some((wait.correlation_id, wait.task, world.task(wait.task)))
            }
            _ => None,
        });
        let Some(mark) = mark else {
            return ahead;
        };
        match (&mark.verb, &mark.lease) {
            (Verb::Claim(task), _) if puts.contains(&Key::Task(*task)) => {
                let held = world.task(*task);
                ahead.pending = held
                    .as_ref()
                    .is_some_and(|held| held.state == TaskState::Pending);
                ahead.holder = held.map(|held| (held.lease_holder, held.fencing_token));
            }
            (Verb::CancelTask(task), _) if puts.contains(&Key::Task(*task)) => {
                let held = world.task(*task);
                ahead.live = held.is_some_and(|held| held.state != TaskState::Cancelled);
            }
            (Verb::CommitStep { destinations, .. }, Some(lease)) => {
                ahead.task = world.task(lease.task);
                if destinations.is_empty() {
                    return ahead;
                }
                let held = world.task_operations(lease.task);
                let free = |to: &&DestinationId| held.iter().all(|op| op.destination != **to);
                ahead.free = destinations.iter().filter(free).cloned().collect();
                let intended = |to: &DestinationId| {
                    let mut at = held.iter().filter(|op| op.destination == *to);
                    let lone = at.next().filter(|_| at.next().is_none())?;
                    let intended = lone.state == OperationState::Intended;
                    intended.then(|| (Key::Operation(lone.id), to.clone()))
                };
                ahead.intents = destinations.iter().filter_map(intended).collect();
            }
            _ => {}
        }
        ahead
    }

    /// The source positions the call may move, as `read` found them: stored for a commit, acknowledged for an
    /// `ack`.
    pub(crate) fn positions(&self) -> &[(SourceId, u64)] {
        &self.positions
    }
}

pub(crate) fn position(world: &World, source: &SourceId, method: Method) -> u64 {
    if method == Method::Ack {
        return world.host().intake().acked(source).get();
    }
    match world.read(&Key::SourceCursor(source.clone())) {
        Some(Record::SourceCursor(cursor)) => cursor.position.get(),
        _ => 0,
    }
}

#[derive(Debug, Default)]
pub(crate) struct Applied {
    pub(crate) grant: Option<(Task, WorkerId, Option<WorkerId>)>,
    /// The claimed task was `Pending` before the claim's commit.
    pub(crate) pending: bool,
    pub(crate) cancels: bool,
    pub(crate) done: Option<TaskId>,
    pub(crate) lone: bool,
    pub(crate) step_work: bool,
    pub(crate) advanced: Vec<SourceId>,
    /// When `acked` is true, `same` is empty. Otherwise, `same` holds the put keys whose records exist before
    /// and after the commit and compare equal.
    pub(crate) same: Vec<Key>,
    /// The commit moved a wait from `Open` to `Completed` or `TimedOut`.
    pub(crate) settled: Option<Settled>,
    /// A `CommitStep` call's first applied commit sets `stepped` only if the commit puts the leased task.
    pub(crate) stepped: Option<Stepped>,
    /// `rebound.0` counts events in `ahead.rows` that had a task before the commit. `rebound.1` holds the keys
    /// where the post-commit `world.read` returns `None`, a non-event record, or an event with a different
    /// `task` value.
    pub(crate) rebound: (usize, Vec<Key>),
}

/// `unput` lists the keys from `ahead.intents` at whose destination the commit put no operation, and `replaced`
/// counts the keys from `ahead.intents` present in `puts`. `unstated` lists the keys of `puts` that `states`
/// rejects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Stepped {
    pub(crate) task: TaskId,
    pub(crate) then: StepEnd,
    pub(crate) ahead: Option<Task>,
    pub(crate) behind: Option<Task>,
    pub(crate) unlisted: bool,
    pub(crate) unput: Vec<Key>,
    pub(crate) replaced: usize,
    pub(crate) unstated: Vec<Key>,
}

/// `held` is the record under `key` before the commit.
fn states(world: &World, mark: &Mark, key: &Key, held: Option<&Record>) -> bool {
    let (
        Verb::CommitStep {
            then,
            handled,
            waits,
            destinations,
        },
        Some(lease),
    ) = (&mark.verb, &mark.lease)
    else {
        return false;
    };
    let named = |to: &DestinationId| *then != StepEnd::Finish && destinations.contains(to);
    match (key, held) {
        (Key::Task(task), _) => *task == lease.task,
        (Key::Wait(id), None) => waits.contains(id),
        (Key::Event(id), Some(Record::Event(event))) => {
            let completes = event.correlation_id.is_some_and(|id| waits.contains(&id));
            handled.contains(id) || (event.status == EventStatus::Pending && completes)
        }
        (Key::Operation(_), Some(Record::Operation(stored))) => {
            stored.state == OperationState::Intended && named(&stored.destination)
        }
        (Key::Operation(_), None) => match world.read(key) {
            Some(Record::Operation(new)) => new.task == lease.task && named(&new.destination),
            _ => false,
        },
        _ => false,
    }
}

/// `ahead` and `behind` capture the wait's task before and after the settlement commit. `puts` holds the tasks
/// the commit put.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Settled {
    pub(crate) task: TaskId,
    pub(crate) ahead: Option<Task>,
    pub(crate) behind: Option<Task>,
    pub(crate) puts: Vec<TaskId>,
}

impl Applied {
    pub(crate) fn read(
        world: &World,
        ahead: Ahead,
        mark: Option<&Mark>,
        call: &Call,
        worker: Option<WorkerId>,
        first: bool,
    ) -> Self {
        let acked = call.method == Method::Ack;
        let advanced = |(source, then): (SourceId, u64)| {
            let now = position(world, &source, call.method);
            let covered =
                acked || usize::try_from(now).is_ok_and(|n| n <= world.pushed_on(&source));
            (then < now && covered).then_some(source)
        };
        let same = |(key, record): (Key, Record)| {
            let stands = !acked && world.read(&key).is_some_and(|held| held == record);
            stands.then_some(key)
        };
        let closed = |id: CorrelationId| match world.read(&Key::Wait(id)) {
            Some(Record::Wait(wait)) => {
                matches!(wait.state, WaitState::Completed | WaitState::TimedOut)
            }
            _ => false,
        };
        let put = |key: &Key| match key {
            Key::Task(task) => Some(*task),
            _ => None,
        };
        let tasks = |keys: &Keys| match keys {
            Keys::Puts(puts) => puts.iter().filter_map(put).collect(),
            _ => Vec::new(),
        };
        let settled = ahead.slept.filter(|(id, ..)| closed(*id));
        let unstated = match (mark, &call.keys) {
            (Some(mark), Keys::Puts(puts)) if first => {
                let held = |key: &Key| ahead.rows.iter().find(|(at, _)| at == key);
                let stray =
                    |key: &&Key| !states(world, mark, key, held(key).map(|(_, record)| record));
                puts.iter().filter(stray).cloned().collect()
            }
            _ => Vec::new(),
        };
        let bound = |(key, record): &(Key, Record)| match record {
            Record::Event(held) => held.task.map(|task| (key.clone(), task)),
            _ => None,
        };
        let bound: Vec<(Key, TaskId)> = ahead.rows.iter().filter_map(bound).collect();
        let moved = |(key, task): &&(Key, TaskId)| match world.read(key) {
            Some(Record::Event(stored)) => stored.task != Some(*task),
            _ => true,
        };
        let moved = bound.iter().filter(moved).map(|(key, _)| key.clone());
        let rebound = (bound.len(), moved.collect());
        let mut shown = Self {
            rebound,
            advanced: ahead.positions.into_iter().filter_map(advanced).collect(),
            same: ahead.rows.into_iter().filter_map(same).collect(),
            settled: settled.map(|(_, task, held)| Settled {
                task,
                ahead: held,
                behind: world.task(task),
                puts: tasks(&call.keys),
            }),
            ..Self::default()
        };
        let (Some(mark), Keys::Puts(puts)) = (mark, &call.keys) else {
            return shown;
        };
        let leased = mark.lease.as_ref().map(|lease| lease.task);
        let done = |task: &Task| task.state == TaskState::Done;
        shown.done = leased.filter(|task| world.task(*task).is_some_and(|task| done(&task)));
        match &mark.verb {
            Verb::Claim(task) => {
                shown.pending = ahead.pending;
                let held = world.task(*task).zip(worker).zip(ahead.holder);
                let read = held.zip(ahead.entered);
                shown.grant = read.and_then(|(((held, worker), (predecessor, token)), entered)| {
                    let granted = grants(&held, worker, token, entered);
                    granted.then_some((held, worker, predecessor))
                });
            }
            Verb::CancelTask(task) if ahead.live => {
                let held = world.task(*task);
                shown.cancels = held.is_some_and(|held| held.state == TaskState::Cancelled);
            }
            Verb::Intake(_) => {
                let tasks = || world.host().record_store().scan(RecordKind::Task);
                let none = || tasks().is_ok_and(|tasks| tasks.is_empty());
                shown.lone = puts.iter().any(|key| matches!(key, Key::Event(_))) && none();
            }
            Verb::CommitStep {
                then,
                handled,
                waits,
                ..
            } if first => {
                let stored = |key: &Key| match world.read(key) {
                    Some(Record::Wait(wait)) => Some(wait.task) == leased,
                    Some(Record::Operation(held)) => {
                        Some(held.task) == leased && ahead.free.contains(&held.destination)
                    }
                    _ => false,
                };
                shown.step_work = puts.iter().any(|key| match key {
                    Key::Wait(id) => waits.contains(id) && stored(key),
                    Key::Operation(_) => stored(key),
                    _ => false,
                });
                let unlisted = |key: &Key| matches!(key, Key::Event(id) if !handled.contains(id));
                let sent = |to: &DestinationId| {
                    let at = |key: &Key| match world.read(key) {
                        Some(Record::Operation(held)) => held.destination == *to,
                        _ => false,
                    };
                    puts.iter()
                        .any(|key| matches!(key, Key::Operation(_)) && at(key))
                };
                let put = |(key, _): &&(Key, DestinationId)| puts.contains(key);
                let replaced = ahead.intents.iter().filter(put).count();
                let unsent = ahead.intents.into_iter().filter(|(_, to)| !sent(to));
                let stepping = leased.filter(|task| puts.contains(&Key::Task(*task)));
                shown.stepped = stepping.map(|task| Stepped {
                    task,
                    then: *then,
                    ahead: ahead.task,
                    behind: world.task(task),
                    unlisted: puts.iter().any(unlisted),
                    unput: unsent.map(|(key, _)| key).collect(),
                    replaced,
                    unstated,
                });
            }
            _ => {}
        }
        shown
    }
}
